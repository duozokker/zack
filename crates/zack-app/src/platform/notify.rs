//! "Needs you", outside the window: one notification per new question and the count on the Dock icon
//! or taskbar button. Nothing else ever posts. Agents starting, finishing or commenting stay quiet.
//!
//! The decision is [`Notes::next`], a pure function of what was known and what is open now. Delivery
//! is rune-notify: Notification Center, Windows toasts, the desktop's notification service.
use super::links::{self, Link};
use crate::model::Ask;
use crate::state::State;
use rune::{AppHandle, Taskbar, Tx};
use rune_notify::{Click, Identity, Notification, PermissionOptions, Urgency};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// Key of the link a notification carries.
const LINK: &str = "zack-link";
/// More new questions than this at once become one notification.
const MANY: usize = 3;
const SUMMARY: &str = "needs-you";

/// The workspace this process shows. Two windows with two of them share one list of notifications in
/// the system, and each takes back only its own.
static OWN: OnceLock<String> = OnceLock::new();
pub(super) fn own(workspace: String) {
    let _ = OWN.set(workspace);
}
fn scope() -> &'static str {
    OWN.get().map_or("sample", String::as_str)
}
/// The system's name for one of ours, a question or [`SUMMARY`].
fn outside(scope: &str, id: &str) -> String {
    format!("{scope}/{id}")
}

#[derive(Debug, Default)]
pub struct Notes {
    /// Questions already known. `None` until the workspace has arrived once.
    known: Option<BTreeSet<String>>,
    /// The one that stands for many is in the system's list.
    summary: bool,
    count: Option<usize>,
    /// Whether the questions come from a server.
    live: bool,
    /// What an earlier run of Zack left in the system's list was compared with the inbox.
    settled: bool,
    /// Nothing of a workspace is outside the window: no count, no notification.
    blank: bool,
    /// The number the notification for many should say. The system answers later whether it is still
    /// there, and by then another number may be right, or none.
    wanted: Arc<Mutex<Option<usize>>>,
}

/// What changed since the last look.
#[derive(Debug, Default, PartialEq)]
pub struct Next {
    /// Ids of questions to announce one by one.
    pub post: Vec<String>,
    /// Or their number, announced together.
    pub summary: Option<usize>,
    /// The number in that notification is no longer right. It changes without a sound.
    pub recount: Option<usize>,
    /// Notifications to take back, their questions are answered.
    pub remove: Vec<String>,
    /// The new count, if it changed.
    pub count: Option<usize>,
}

impl Notes {
    /// After a sign-in, or on the way into the sample, another workspace is on screen. What it
    /// already asks is no news. True if the last one's notifications have to go.
    fn workspace(&mut self, live: bool) -> bool {
        let had = self.known.is_some();
        std::mem::replace(&mut self.live, live) != live && self.wipe() && had
    }
    /// The workspace is closed. Whoever sits here now must not read its questions. True the first
    /// time, also right after a start: an earlier run may have left some.
    fn wipe(&mut self) -> bool {
        let done = self.blank;
        self.want(None);
        *self = Self {
            live: self.live,
            wanted: self.wanted.clone(),
            blank: true,
            ..Self::default()
        };
        !done
    }
    fn want(&self, n: Option<usize>) {
        *self.wanted.lock().unwrap_or_else(|e| e.into_inner()) = n;
    }
    /// `looking`: the person has the window in front. The inbox and its count tell them there.
    pub fn next(&mut self, open: &[Ask], looking: bool) -> Next {
        let ids: BTreeSet<_> = open.iter().map(|a| a.id.clone()).collect();
        let mut out = Next::default();
        self.blank = false;
        if self.count != Some(ids.len()) {
            self.count = Some(ids.len());
            out.count = self.count;
        }
        // What was open before the app started is no news. The count says it.
        if let Some(known) = &self.known
            && !looking
        {
            // In the order of the inbox.
            let new = open.iter().map(|a| &a.id).filter(|id| !known.contains(*id));
            out.post = new.cloned().collect();
            if out.post.len() > MANY {
                out.summary = Some(ids.len());
                out.post.clear();
            }
        }
        // An answered question takes its notification along, wherever it was answered.
        let known = self.known.iter().flatten();
        out.remove = known.filter(|id| !ids.contains(*id)).cloned().collect();
        if out.summary.is_some() {
            self.summary = true;
        } else if self.summary && ids.is_empty() {
            self.summary = false;
            out.remove.push(SUMMARY.into());
        } else if self.summary {
            out.recount = out.count;
        }
        self.known = Some(ids);
        out
    }
}

/// Gives the process its name in the system's list of notifications. Before any window opens.
///
/// On Windows this writes nothing. The installer put the name into the registry, and a copy that was
/// only unpacked, or a sample, must not leave anything there. Such a copy has no notifications of its
/// own. A click comes back as a `zack:` link, unless another program answers those.
pub(super) fn register() {
    let mut id = Identity::new(super::APP_ID, super::NAME);
    if super::update::answers_links() {
        id = id.activation(super::SCHEME);
    }
    if cfg!(target_os = "linux") {
        id = id.icon_name("zack-app");
    }
    let done = if cfg!(windows) {
        rune_notify::adopt(&id)
    } else {
        rune_notify::register(&id)
    };
    if let Err(e) = done {
        tracing::warn!("notifications not registered: {e}");
    }
    rune_notify::prepare();
}

/// On macOS this must run before the app does, or the click that started it is lost.
pub(super) fn on_click(app: AppHandle<State>) {
    rune_notify::on_click(move |click| {
        app.update(move |s: &mut State, tx: &mut Tx| {
            rune_notify::bring_to_front();
            let link = target(&click).unwrap_or(Link::Front);
            links::follow(s, link, click.activation_token(), tx);
        });
    });
}
pub(super) fn target(click: &Click) -> Option<Link> {
    click.get(LINK).and_then(Link::parse)
}

/// Title and body: who asks, what, and about which issue.
fn words(s: &State, a: &Ask) -> (String, String) {
    let from = s.db.who.iter().find(|w| w.id == a.from);
    let title = match from {
        Some(w) => format!("{} needs you", w.name),
        None => "Zack needs you".into(),
    };
    let body = match s.db.issue(&a.issue) {
        Some(i) => format!("{}\n{}", a.q, i.title),
        None => a.q.clone(),
    };
    (title, body)
}
/// Where a click on the notification of a question leads.
fn link(id: &str) -> String {
    format!("{}://ask/{id}", super::SCHEME)
}
fn note(id: &str, title: String, body: String, link: String) -> Notification {
    Notification::new(outside(scope(), id), title)
        .body(body)
        .info(LINK, link)
        .group(outside(scope(), SUMMARY))
        .sound(true)
}
fn count(n: usize) -> String {
    match n {
        0 => String::new(),
        1 => "1 question needs you".into(),
        n => format!("{n} questions need you"),
    }
}

/// The one notification that stands for many.
fn summary(n: usize) -> Notification {
    let body = "Open the inbox to answer them.".into();
    let inbox = format!("{}://inbox", super::SCHEME);
    note(SUMMARY, count(n), body, inbox)
}
fn post(n: &Notification) {
    if !rune_notify::post(n) {
        tracing::warn!("the system refused a notification");
    }
}
/// Which of the notifications an earlier run left for this workspace are about nothing that is open
/// now. The ones of another workspace are none of its business.
fn stale(
    delivered: impl Iterator<Item = String>,
    scope: &str,
    open: &BTreeSet<String>,
) -> Vec<String> {
    let mine = delivered.filter_map(|id| {
        let id = id.strip_prefix(scope)?.strip_prefix('/')?;
        Some(id.to_string())
    });
    mine.filter(|id| !open.contains(id)).collect()
}
fn take_back(ids: &[String]) {
    let ids: Vec<_> = ids.iter().map(|id| outside(scope(), id)).collect();
    let ids: Vec<_> = ids.iter().map(String::as_str).collect();
    if !ids.is_empty() {
        rune_notify::remove(&ids);
    }
}
fn take_back_all() {
    rune_notify::remove_group(&outside(scope(), SUMMARY));
    rune_notify::delivered(|all| {
        take_back(&stale(
            all.into_iter().map(|n| n.id),
            scope(),
            &BTreeSet::new(),
        ));
    });
}

pub(super) fn poll(s: &mut State) {
    // Without a window nobody is told anything: tests, pictures, the first moments of a start.
    let Some(window) = s.shell.window.clone() else {
        return;
    };
    if s.locked.is_some() {
        if s.shell.notes.wipe() {
            window.set_taskbar(Taskbar::new().badge(0, String::new()));
            take_back_all();
        }
        return;
    }
    if s.live.is_some() && s.db.who.is_empty() {
        return;
    }
    let looking = s.shell.focused && s.welcome.is_none();
    if s.shell.notes.workspace(s.live.is_some()) {
        take_back_all();
    }
    let first = s.shell.notes.known.is_none();
    let next = s.shell.notes.next(&s.db.inbox, looking);
    if first && (s.live.is_some() || s.shell.rehearsal.due.is_some()) {
        // Asked once there is a workspace whose agents may need an answer, not at the first start.
        rune_notify::request_permission_with_options(PermissionOptions::new().sound(true), |p| {
            tracing::info!("notifications: {p:?}");
        });
    }
    // What this device remembers may be old. The server's first answer decides.
    if s.current && !std::mem::replace(&mut s.shell.notes.settled, true) {
        let open: BTreeSet<_> = s.db.inbox.iter().map(|a| a.id.clone()).collect();
        let summary = s.shell.notes.summary;
        rune_notify::delivered(move |all| {
            let mut old = stale(all.into_iter().map(|n| n.id), scope(), &open);
            old.retain(|id| !summary || id != SUMMARY);
            take_back(&old);
        });
    }
    if let Some(n) = next.count {
        window.set_taskbar(Taskbar::new().badge(n as u32, count(n)));
    }
    take_back(&next.remove);
    for id in &next.post {
        if let Some(a) = s.db.inbox.iter().find(|a| a.id == *id) {
            let (title, body) = words(s, a);
            post(&note(&a.id, title, body, link(&a.id)));
        }
    }
    if let Some(n) = next.summary {
        post(&summary(n));
    }
    if next.count.is_some() {
        s.shell.notes.want(next.recount);
    }
    if let Some(n) = next.recount {
        // Only where it still is. Somebody may have put it away.
        let wanted = s.shell.notes.wanted.clone();
        rune_notify::delivered(move |all| {
            // Held while posting: whoever changes it afterwards takes this one back.
            let wanted = wanted.lock().unwrap_or_else(|e| e.into_inner());
            let id = outside(scope(), SUMMARY);
            if *wanted == Some(n) && all.iter().any(|d| d.id == id) {
                post(&summary(n).sound(false).urgency(Urgency::Low));
            }
        });
    }
}

/// `ZACK_DEMO_ASK=<seconds>` with `--mock`: an agent asks something after that time, so a person or a
/// test on a real desktop sees the badge and the notification without a server.
#[derive(Debug, Default)]
pub struct Rehearsal {
    after: Option<f64>,
    due: Option<f64>,
    /// When to ask the system what it shows.
    look: Option<f64>,
}
impl Rehearsal {
    pub fn from_env() -> Self {
        let after = std::env::var("ZACK_DEMO_ASK").ok();
        Self {
            after: after.and_then(|s| s.parse().ok()),
            ..Self::default()
        }
    }
}
pub(super) fn rehearse(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let r = &mut s.shell.rehearsal;
    if let Some(after) = r.after.take() {
        r.due = Some(now + after);
        tx.wake_after(Duration::from_secs_f64(after));
    }
    if r.look.is_some_and(|at| at <= now) {
        r.look = None;
        rune_notify::permission(|p| println!("notifications: {p:?}"));
        rune_notify::delivered(|all| {
            for n in all {
                println!("delivered: {} {:?}", n.id, n.title);
            }
        });
    }
    if r.due.is_none_or(|at| at > now) {
        return false;
    }
    r.due = None;
    println!("asking: focused {}", s.shell.focused);
    let r = &mut s.shell.rehearsal;
    r.look = Some(now + 5.0);
    tx.wake_after(Duration::from_secs(5));
    let Some(first) = s.db.inbox.first().cloned() else {
        return false;
    };
    s.db.inbox.push(Ask {
        id: "rehearsal".into(),
        q: "Ship the importer today?".into(),
        ..first
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(n: usize) -> Vec<Ask> {
        let one = State::mock().db.inbox.remove(0);
        (0..n)
            .map(|i| Ask {
                id: format!("q{i}"),
                ..one.clone()
            })
            .collect()
    }

    #[test]
    fn only_a_new_question_speaks() {
        let mut n = Notes::default();
        let open = asks(3);
        // Two were open when the app started: the count, no notification.
        let first = n.next(&open[..2], false);
        assert_eq!((first.count, first.post.len()), (Some(2), 0));
        // Nothing happened, whatever else the workspace did.
        assert_eq!(n.next(&open[..2], false), Next::default());
        let new = n.next(&open, false);
        assert_eq!((new.post, new.count), (vec!["q2".to_string()], Some(3)));
        // Once is enough.
        assert_eq!(n.next(&open, false), Next::default());
    }
    #[test]
    fn an_answered_question_takes_its_notification_along() {
        let mut n = Notes::default();
        let open = asks(2);
        n.next(&open[..1], false);
        n.next(&open, false);
        let done = n.next(&open[..1], false);
        assert_eq!((done.remove, done.count), (vec!["q1".to_string()], Some(1)));
        // Asked again, it is news again.
        assert_eq!(n.next(&open, false).post, ["q1"]);
    }
    #[test]
    fn a_person_in_front_of_the_window_is_not_told_twice() {
        let mut n = Notes::default();
        n.next(&[], true);
        let open = asks(1);
        let seen = n.next(&open, true);
        assert_eq!((seen.post.len(), seen.count), (0, Some(1)));
        // Leaving the window does not bring it up later.
        assert_eq!(n.next(&open, false), Next::default());
    }
    #[test]
    fn a_sign_in_does_not_announce_what_was_already_open() {
        let mut n = Notes::default();
        n.workspace(false);
        n.next(&[], false);
        n.workspace(true);
        let open = asks(3);
        let first = n.next(&open[..2], false);
        assert_eq!((first.post.len(), first.count), (0, Some(2)));
        n.workspace(true);
        assert_eq!(n.next(&open, false).post, ["q2"]);
    }
    #[test]
    fn a_pile_is_one_notification() {
        let mut n = Notes::default();
        n.next(&[], false);
        let all = n.next(&asks(9), false);
        assert_eq!((all.post.len(), all.summary), (0, Some(9)));
        // Answered one by one, here or elsewhere, its number stays right and it says nothing new.
        let some = n.next(&asks(4), false);
        assert_eq!((some.summary, some.recount), (None, Some(4)));
        assert_eq!(some.remove, ["q4", "q5", "q6", "q7", "q8"]);
        assert_eq!(n.next(&asks(4), false), Next::default());
        assert!(n.next(&[], false).remove.contains(&SUMMARY.to_string()));
        // A single question afterwards has nothing to do with it.
        let one = n.next(&asks(1), false);
        assert_eq!((one.post.len(), one.recount), (1, None));
    }
    #[test]
    fn a_closed_workspace_leaves_nothing_outside_the_window() {
        let mut n = Notes::default();
        // Also what an earlier run left, before this one knew any question.
        assert!(n.wipe() && !n.wipe());
        n.next(&[], false);
        n.next(&asks(9), false);
        assert!(n.wipe() && !n.wipe());
        // Back in, nothing is news and the count is set again.
        let again = n.next(&asks(2), false);
        assert_eq!(
            (again.post.len(), again.count, again.recount),
            (0, Some(2), None)
        );
        // Another workspace on screen is the same.
        assert!(n.workspace(true) && !n.workspace(true));
    }
    #[test]
    fn a_start_takes_back_what_was_answered_meanwhile() {
        let open = BTreeSet::from(["q1".to_string()]);
        // Two workspaces on one desktop. "a" and "ab" are two of them as well.
        let left = ["a", "b", "ab"]
            .into_iter()
            .flat_map(|scope| ["q0", "q1", SUMMARY].map(|id| outside(scope, id)));
        let left: Vec<_> = left.chain(["q0".to_string()]).collect();
        assert_eq!(stale(left.clone().into_iter(), "a", &open), ["q0", SUMMARY]);
        // A lock takes all of its own.
        assert_eq!(stale(left.into_iter(), "b", &BTreeSet::new()).len(), 3);
    }
    #[test]
    fn a_number_that_is_no_longer_right_is_not_said_later() {
        let mut n = Notes::default();
        n.next(&[], false);
        n.want(Some(4));
        let late = n.wanted.clone();
        n.wipe();
        assert_eq!(*late.lock().unwrap(), None);
        n.want(Some(2));
        assert_eq!(*late.lock().unwrap(), Some(2));
    }
    #[test]
    fn a_notification_says_who_and_what_and_leads_there() {
        let s = State::mock();
        let a = &s.db.inbox[0];
        let (title, body) = words(&s, a);
        assert!(title.ends_with(" needs you") && body.starts_with(&a.q));
        assert_eq!(Link::parse(&link(&a.id)), Some(Link::Ask(a.id.clone())));
    }
}
