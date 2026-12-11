//! Meetings, as the web shows them (`routes/_app/meetings.index.tsx`, `meetings.$id.tsx`,
//! `meetings/ProposalReview.tsx`, docs/meetings.md): what is connected and the rules, the
//! person's meetings with their state, one meeting with what was decided and proposed, sharing
//! it with the team (said before it is done, and final), filing it, deleting it.
//!
//! A meeting belongs to the one person who gets its card; until they share it nobody else gets
//! its content, and accepting is the only way anything leaves it. The server decides who may
//! read what. The desktop keeps a meeting's content only while a view shows it: leaving the
//! page or closing a meeting drops it, typed wording goes once its proposals are decided, and
//! the content types print only their ids (`api::meetings`).
//!
//! [`review`] is the one place proposals are reviewed, on the Inbox card and on the meeting
//! page alike: the wording the team will read, editable, the quote it rests on underneath, and
//! "Annehmen" / "Alle annehmen" sending exactly the proposals shown with the wording as shown.
use crate::i18n::messages;
use super::*;
use crate::{
    Submitted,
    api::{
        Edit, Loaded, Outcome, Page, Result,
        meetings::{self, PlatformHealth, meeting_reason, Meeting, MeetingEdit, MeetingTask, MeetingsData, MeetingsPage, Platform, Proposal, Row, Status, Wording},
    },
    requests::Secret,
};
use chrono::{DateTime, Datelike, Local};
use std::collections::HashMap;

/// The person's wording of one proposal while it is shown.
#[derive(Default)]
pub struct Draft {
    baseline: [String; 2],
    pub title: TextEdit,
    pub body: TextEdit,
}

/// The Google form: the admin's email and the key, in a secure field that is wiped on close.
pub struct Connect {
    pub admin: TextEdit,
    pub key: TextEdit,
    pub error: Option<String>,
}

impl Default for Connect {
    fn default() -> Self {
        Self { admin: TextEdit::default(), key: TextEdit::default().secure(), error: None }
    }
}

#[derive(Clone, Copy)]
enum MeetingControl {
    Share,
    Project,
}

#[derive(Default)]
pub struct Meetings {
    pub status: Option<Result<Status>>,
    pub list: Option<Result<Vec<Row>>>,
    /// The meeting shown on the page.
    pub open: Option<String>,
    pub one: Option<Result<Meeting>>,
    /// Typed wording by proposal id, for the page and the opened Inbox card.
    pub drafts: HashMap<String, Draft>,
    /// "Mit dem Team teilen" asked; the next press shares for good.
    pub sharing: bool,
    /// A list row whose "Löschen" was pressed once.
    pub deleting: Option<String>,
    pub connect: Option<Connect>,
    pub filing: bool,
    control: Option<MeetingControl>,
    pub error: Option<String>,
}

/// What a finished meeting write means for the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// These proposals are decided: their wording is forgotten.
    Decided(Vec<String>),
    /// From an Inbox card: the refresh that comes with the write redraws it.
    Card,
    Added,
    Connected,
    Deleted(String),
    Write,
}

impl Meetings {
    fn meeting(&self) -> Option<&Meeting> {
        self.one.as_ref().and_then(|one| one.as_ref().ok())
    }
}

/// The wording to send for `shown`: only what the person changed. A cleared title or note is
/// sent cleared, so the server says why it cannot take it instead of using Zack's text.
pub fn wording(shown: &[&Proposal], drafts: &HashMap<String, Draft>) -> Vec<Wording> {
    shown
        .iter()
        .filter_map(|proposal| {
            let own = drafts.get(&proposal.id)?;
            let mut entry = Wording { id: proposal.id.clone(), ..Wording::default() };
            if proposal.kind != "update" && own.title.text != proposal.proposed.title {
                entry.title = Some(own.title.text.trim().to_string());
            }
            if proposal.kind != "decision" && own.body.text != proposal.shown_body() {
                let body = own.body.text.trim();
                entry.body = Some(if body.is_empty() && proposal.kind == "task" { None } else { Some(body.to_string()) });
            }
            (entry.title.is_some() || entry.body.is_some()).then_some(entry)
        })
        .collect()
}

/// Person-facing setup steps for the same flow as the agent guide.
pub fn setup_steps(platform: &str) -> Vec<String> {
    let steps: &[fn() -> &'static str] = match platform {
        "Google Workspace" => &[ // i18n-ignore: setup guide section identifier
            messages::desktop_meetings_google_setup_project,
            messages::desktop_meetings_google_setup_apis,
            messages::desktop_meetings_google_setup_account,
            messages::desktop_meetings_google_setup_scopes,
            messages::desktop_meetings_google_setup_capture,
            messages::desktop_meetings_google_setup_zack,
        ],
        "Slack huddles" => &[ // i18n-ignore: setup guide section identifier
            messages::desktop_meetings_slack_setup_manifest,
            messages::desktop_meetings_slack_setup_reinstall,
            messages::desktop_meetings_slack_setup_enable,
            messages::desktop_meetings_slack_setup_invite,
        ],
        _ => &[],
    };
    steps.iter().map(|message| message().to_owned()).collect()
}

fn local(at: &str) -> Option<DateTime<Local>> {
    crate::api::parse_time(at).map(|t| t.with_timezone(&Local))
}

/// A short local date and time, as the web's `when`.
pub fn when(at: &str) -> String {
    local(at).map_or_else(String::new, |time| {
        let weekday = crate::i18n::short_weekday(time.weekday().num_days_from_monday() as usize);
        let month = if time.month() == 9 { messages::desktop_asse_september_short() } else { crate::i18n::short_month(time.month()) };
        messages::desktop_meetings_date_time(time.format("%H:%M"), time.day(), month, weekday)
    })
}

pub fn weekday_day(at: &str) -> String {
    local(at).map_or_else(String::new, |time| {
        let date = super::formatted_due_date(time.date_naive());
        format!("{}, {date}", crate::i18n::full_weekday(time.weekday()))
    })
}

fn day(date: &str) -> String {
    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").map_or_else(
        |_| date.to_string(),
        |date| {
            let pattern = match crate::i18n::lang() {
                crate::i18n::Lang::En => "%-d/%-m/%Y",
                crate::i18n::Lang::De => "%-d.%-m.%Y",
            };
            date.format(pattern).to_string()
        },
    )
}

pub fn provider_name(provider: &str) -> &'static str {
    match provider {
        "google" => messages::desktop_meetings_google_meet(),
        "slack" => messages::desktop_meetings_slack_huddle(),
        _ => messages::desktop_meetings_added(),
    }
}

fn state_label(state: &str) -> &str {
    match state {
        "waiting" => messages::desktop_meetings_pending_transcript(),
        "asking" => messages::desktop_meetings_question(),
        "processing" => messages::desktop_meetings_reading(),
        "agent" => messages::desktop_meetings_pending_analysis(),
        "ready" => messages::desktop_meetings_ready(),
        "skipped" => messages::desktop_meetings_skipped(),
        "empty" => messages::desktop_meetings_no_text(),
        other => other,
    }
}

fn status_label(status: &str) -> &str {
    match status {
        "draft" => messages::desktop_meetings_suggestion(),
        "backlog" => messages::labels_status_backlog(),
        "todo" => messages::desktop_meetings_open(),
        "doing" => messages::labels_status_doing(),
        "review" => messages::desktop_meetings_review(),
        "blocked" => messages::desktop_meetings_blocked(),
        "done" => messages::labels_status_done(),
        "trash" => messages::desktop_meetings_discarded(),
        other => other,
    }
}

impl State {
    fn owner(&self) -> bool {
        self.model.data.as_ref().is_some_and(|d| d.me.role == "owner")
    }

    pub fn load_meetings(&mut self) {
        match self.meetings.open.clone() {
            Some(id) => self.load(Page::Meetings(MeetingsPage::One(id))),
            None => {
                self.load(Page::Meetings(MeetingsPage::Status));
                self.load(Page::Meetings(MeetingsPage::List));
            }
        }
    }

    pub fn meetings_loaded(&mut self, page: MeetingsPage, result: Result<Loaded>) {
        let result = result.and_then(|loaded| match loaded {
            Loaded::Meetings(data) => Ok(data),
            _ => Err(crate::api::ApiError::local(messages::desktop_meetings_unexpected_response())),
        });
        match (page, result) {
            (MeetingsPage::Status, Ok(MeetingsData::Status(status))) => self.meetings.status = Some(Ok(*status)),
            (MeetingsPage::Status, Err(error)) => self.meetings.status = Some(Err(error)),
            (MeetingsPage::List, Ok(MeetingsData::List(rows))) => self.meetings.list = Some(Ok(rows)),
            (MeetingsPage::List, Err(error)) => self.meetings.list = Some(Err(error)),
            // Only the meeting still open on the page; a late answer for another is dropped.
            (MeetingsPage::One(id), result) if self.meetings.open.as_deref() == Some(id.as_str()) => match result {
                Ok(MeetingsData::One(meeting)) => {
                    self.keep_drafts(&meeting);
                    self.meetings.one = Some(Ok(*meeting));
                }
                Err(error) => self.meetings.one = Some(Err(error)),
                Ok(_) => {}
            },
            _ => {}
        }
    }

    /// A field for every open proposal the person decides, starting from Zack's text; drafts of
    /// proposals that are no longer open go.
    pub fn keep_drafts(&mut self, meeting: &Meeting) {
        for proposal in meeting.mine() {
            self.meetings.drafts.entry(proposal.id.clone()).or_insert_with(|| {
                let mut draft = Draft::default();
                draft.title.replace_text(&proposal.proposed.title);
                draft.body.replace_text(proposal.shown_body());
                draft.baseline = [draft.title.text.clone(), draft.body.text.clone()];
                draft
            });
        }
    }

    /// The meeting with this id as the open view has it: the page's, or an Inbox card's.
    fn meeting_shown(&self, id: &str) -> Option<&Meeting> {
        self.meetings.meeting().filter(|m| m.id == id).or_else(|| {
            self.model.data.as_ref()?.inbox.iter().filter_map(|item| item.meeting.as_ref()).find(|card| card.id == id)?.data.as_deref()
        })
    }

    pub fn open_meeting(&mut self, id: &str, tx: &mut Tx) {
        if self.model.screen != Screen::Meetings {
            self.show(Screen::Meetings, tx);
        }
        if self.model.screen != Screen::Meetings {
            return;
        }
        self.close_meeting();
        self.meetings.open = Some(id.to_string());
        self.load_meetings();
        tx.focus("meeting-back", false);
    }

    fn show_meeting_control(&mut self, id: &str, control: MeetingControl, tx: &mut Tx) {
        if self.meetings.open.as_deref() != Some(id) {
            self.open_meeting(id, tx);
        }
        self.meetings.control = Some(control);
        self.apply_meeting_control(tx);
    }

    pub fn apply_meeting_control(&mut self, tx: &mut Tx) -> bool {
        let Some(control) = self.meetings.control else {
            return false;
        };
        let Some(result) = &self.meetings.one else {
            return false;
        };
        self.meetings.control = None;
        let Ok(m) = result else { return false };
        if !m.yours || self.pending.is_some() {
            return false;
        }
        let target = match control {
            MeetingControl::Share if !m.shared => {
                self.meetings.sharing = true;
                "meeting-share-cancel"
            }
            MeetingControl::Share => return false,
            MeetingControl::Project => {
                self.meetings.filing = !self.meetings.filing;
                "meeting-file"
            }
        };
        tx.focus_when_shown(target, true);
        tx.scroll_into_view(target);
        true
    }

    /// Back to the list; the meeting's content and the typed wording go with it.
    pub fn close_meeting(&mut self) {
        self.meetings.control = None;
        self.meetings.open = None;
        self.meetings.one = None;
        self.meetings.drafts.clear();
        self.meetings.sharing = false;
        self.meetings.filing = false;
        self.meetings.error = None;
    }

    /// Leaving the page keeps nothing of any meeting.
    pub fn leave_meetings(&mut self) {
        self.close_meeting();
        self.meetings.list = None;
        self.meetings.deleting = None;
        self.meetings.connect = None;
    }

    /// Back and Escape both dismiss the active part of the current Meetings page.
    pub fn meetings_back(&mut self, tx: &mut Tx) -> bool {
        if self.meetings.open.is_some() {
            if self.meetings.deleting.take().is_some()
                || std::mem::take(&mut self.meetings.sharing)
                || std::mem::take(&mut self.meetings.filing)
            {
                return true;
            }
            if self.meetings.meeting().is_some_and(|meeting| meeting.mine().iter().any(|proposal| {
                self.meetings.drafts.get(&proposal.id).is_some_and(|draft| {
                    let [title, body] = draft.baseline.each_ref().map(String::as_str);
                    crate::draft_changed((proposal.kind != "update").then_some(draft.title.text.as_str()), title)
                        || crate::draft_changed((proposal.kind != "decision").then_some(draft.body.text.as_str()), body)
                })
            })) {
                tx.blur();
            } else {
                self.close_meeting();
                self.load_meetings();
                tx.focus("meetings-list", false);
            }
        } else if self.meetings.deleting.take().is_some() {
            return true;
        } else if self.meetings.connect.is_some() {
            self.meetings.connect.take_if(|form| form.admin.text.is_empty() && form.key.text.is_empty());
            tx.blur();
        } else {
            return false;
        }
        true
    }

    pub fn meeting_submit(&mut self, edit: MeetingEdit, action: Action, tx: &mut Tx) {
        self.meetings.error = None;
        self.submit(Edit::Meetings(edit), Submitted::Meetings(action), tx);
    }

    /// "Annehmen" or "Verwerfen" for exactly the proposals shown (`ids`), with the wording as
    /// shown. From a card the write is `Card`, so the Inbox redraws from the refresh.
    pub fn decide_meeting(&mut self, id: &str, accept: bool, ids: &[String], tx: &mut Tx) {
        let Some(meeting) = self.meeting_shown(id) else { return };
        let shown: Vec<&Proposal> = meeting.mine().into_iter().filter(|p| ids.contains(&p.id)).collect();
        if shown.is_empty() {
            return;
        }
        let proposals: Vec<String> = shown.iter().map(|p| p.id.clone()).collect();
        let edit = if accept {
            MeetingEdit::Accept { id: id.into(), proposals: proposals.clone(), wording: wording(&shown, &self.meetings.drafts) }
        } else {
            MeetingEdit::Discard { id: id.into(), proposals: proposals.clone() }
        };
        self.meeting_submit(edit, Action::Decided(proposals), tx);
    }

    pub fn meetings_edited(&mut self, action: Action, outcome: Outcome, tx: &mut Tx) {
        match action {
            Action::Decided(ids) => {
                for id in ids {
                    self.meetings.drafts.remove(&id);
                }
            }
            Action::Added => {
                self.capture.form = None;
                self.capture.visible = false;
                if let Some(id) = outcome.meeting {
                    self.open_meeting(&id, tx);
                    return;
                }
            }
            Action::Connected => self.meetings.connect = None,
            Action::Deleted(id) => {
                self.meetings.deleting = None;
                if self.meetings.open.as_deref() == Some(id.as_str()) {
                    self.close_meeting();
                }
            }
            Action::Card | Action::Write => {}
        }
        self.meetings.sharing = false;
        self.meetings.filing = false;
        if self.model.screen == Screen::Meetings {
            self.load_meetings();
        }
    }

    /// A failed meeting write, shown where it was made; `false` when that place is gone.
    pub fn meetings_failed(&mut self, action: &Action, message: String) -> bool {
        match action {
            Action::Connected => match &mut self.meetings.connect {
                Some(form) => form.error = Some(message),
                None => return false,
            },
            _ if self.model.screen == Screen::Meetings => self.meetings.error = Some(message),
            _ => return false,
        }
        true
    }

    fn connect_google(&mut self, tx: &mut Tx) {
        let Some(form) = &mut self.meetings.connect else { return };
        let admin = form.admin.text.trim().to_string();
        if admin.is_empty() || form.key.text.trim().is_empty() {
            return;
        }
        // The key moves into a Secret for the one write; the field is wiped now.
        let key = Secret::new(std::mem::take(&mut form.key.text));
        form.key = TextEdit::default().secure();
        form.error = None;
        self.meeting_submit(
            MeetingEdit::Connect { provider: "google".into(), admin: Some(admin), key: Some(key) },
            Action::Connected,
            tx,
        );
    }

    fn open_setup_guide(&mut self, tx: &mut Tx) {
        match self.origin() {
            Some(origin) => self.open_url(&format!("{origin}/meetings-setup.md"), tx),
            None => self.error = Some(messages::desktop_meetings_no_server().into()),
        }
    }
}

// ---------------------------------------------------------------------------
// The one proposal review
// ---------------------------------------------------------------------------

/// Where a review is shown: how much of it is seen at once, how wide its text runs, and how much
/// of that height is taken above it (a card's title).
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    pub height: f32,
    pub width: f32,
    pub above: f32,
}

/// What a proposal is and what goes with it: "Aufgabe · @mara · lichtpunkt · bis …", a note's
/// task, a decision's day (the Verlauf dates it to that day).
fn eyebrow(proposal: &Proposal) -> String {
    let p = &proposal.proposed;
    let kind = match proposal.kind.as_str() {
        "task" => messages::desktop_meetings_task(),
        "update" => messages::desktop_meetings_task_note(),
        "decision" => messages::desktop_meetings_decision(),
        _ => messages::desktop_meetings_suggestion(),
    };
    let details: Vec<String> = [
        p.task.filter(|_| proposal.kind == "update").map(|n| format!("Z-{n}")),
        p.assignee.as_ref().map(|a| format!("@{a}")),
        p.project.clone(),
        p.due_on.as_ref().map(|d| messages::desktop_meetings_due_on(d)),
        p.decided_on.as_ref().map(|d| messages::desktop_meetings_decided_on(day(d))),
    ]
    .into_iter()
    .flatten()
    .collect();
    if details.is_empty() { kind.to_string() } else { format!("{kind} · {}", details.join(" · ")) }
}

/// How tall a proposal's entry is, a little more than it will be: its padding, the eyebrow, the
/// title (a one-line field of 44 points, or its lines), the text (a field of at least 64 points,
/// or its lines), the quote, the buttons and the gaps (the inbox's estimate: 8 points a
/// character, 22 a line of BODY, 20 of META, 18 of EYEBROW).
fn proposal_height(proposal: &Proposal, width: f32, decides: bool) -> f32 {
    let lines = |text: &str, width: f32| super::inbox_cards::lines(text, width);
    let p = &proposal.proposed;
    let mut height = 24.0 + lines(&eyebrow(proposal), width) * 18.0;
    let title = (lines(&p.title, width) * 22.0).max(22.0);
    let body = proposal.shown_body();
    if decides {
        if proposal.kind != "update" {
            height += 8.0 + 44.0;
        }
        if proposal.kind != "decision" {
            height += 8.0 + (lines(body, width - 24.0) * 22.0 + 24.0).max(64.0);
        }
        height += 8.0 + 32.0;
    } else {
        height += 8.0 + title;
        if !body.trim().is_empty() {
            height += 8.0 + lines(body, width) * 20.0;
        }
    }
    height + 8.0 + lines(&messages::common_quoted(&proposal.evidence.quote), width) * 20.0 + 1.0
}

/// Whether the whole list, with the row of buttons under it, fits in what `seen` shows at once.
fn seen_whole(proposals: &[&Proposal], seen: Seen) -> bool {
    seen.above + proposals.iter().map(|p| proposal_height(p, seen.width, true)).sum::<f32>() + 42.0 <= seen.height
}

/// The proposals of meeting `id`, each with the wording the team will read (editable when the
/// person decides them), the quote it rests on and its own "Verwerfen" / "Annehmen" under it;
/// under a list of several, "Alle verwerfen" and, only where the whole list is seen at once
/// (`seen`, from its first word to its last without scrolling), "Alle annehmen" for exactly the
/// ones listed. An accept never sits where the text it accepts is not all in view.
pub fn review(state: &State, id: &str, proposals: &[&Proposal], decides: bool, seen: Option<Seen>) -> El {
    let busy = state.pending.is_some();
    let mut list = col().key(format!("proposals-{id}")).w_full();
    for (index, proposal) in proposals.iter().enumerate() {
        let p = &proposal.proposed;
        let mut entry = col().key(format!("proposal-{}", proposal.id)).w_full().gap(8.0).py(12.0)
            .child(label(eyebrow(proposal), EYEBROW, text_3()).wrap());
        if index > 0 {
            entry = entry.border_sides([1.0, 0.0, 0.0, 0.0], line());
        }
        let draft = state.meetings.drafts.get(&proposal.id).filter(|_| decides);
        match draft {
            Some(draft) => {
                if proposal.kind != "update" {
                    let pid = proposal.id.clone();
                    let caption = if proposal.kind == "task" { messages::desktop_meetings_team_title() } else { messages::desktop_meetings_decision_for_team() };
                    entry = entry.child(
                        input(&draft.title, &format!("proposal-title-{}", proposal.id), caption, caption)
                            .on_edit(move |s: &mut State| &mut s.meetings.drafts.entry(pid.clone()).or_default().title)
                            .disabled(busy),
                    );
                }
                if proposal.kind != "decision" {
                    let pid = proposal.id.clone();
                    let caption = if proposal.kind == "task" { messages::desktop_meetings_team_text() } else { messages::desktop_meetings_team_note() };
                    entry = entry.child(
                        well(
                            text_input(&draft.body, BODY)
                                .key(format!("proposal-body-{}", proposal.id))
                                .label(caption)
                                .w_full()
                                .min_h(64.0)
                                .padding(12.0)
                                .radius(12.0)
                                .color(text_1())
                                .return_inserts_newline(true)
                                .on_edit(move |s: &mut State| &mut s.meetings.drafts.entry(pid.clone()).or_default().body)
                                .disabled(busy),
                        )
                        .placeholder(caption, text_3()),
                    );
                }
            }
            // Read-only (someone else decides, or no field yet): still the whole text.
            None => {
                entry = entry.child(label(&p.title, BODY, text_1()).wrap());
                let body = proposal.shown_body();
                if !body.trim().is_empty() {
                    entry = entry.child(label(body, META, text_2()).wrap());
                }
            }
        }
        entry = entry.child(label(messages::common_quoted(&proposal.evidence.quote), META, text_2()).wrap());
        if decides {
            let (meeting, proposal_id) = (id.to_owned(), proposal.id.clone());
            let actions = super::context::Actions::new(move |s| {
                if s.pending.is_some() || !s.meeting_shown(&meeting).is_some_and(|m| m.mine().iter().any(|p| p.id == proposal_id)) { return vec![] }
                [true, false].into_iter().map(|accept| {
                    let (mid, pid) = (meeting.clone(), proposal_id.clone());
                    let item = super::context::Item::new(if accept { messages::desktop_meetings_accept() } else { messages::desktop_meetings_discard() }, move |s,tx| {
                        s.decide_meeting(&mid, accept, std::slice::from_ref(&pid), tx)
                    });
                    if accept { item } else { item.danger() }
                }).collect()
            });
            entry = entry.child(row().w_full().gap(8.0).justify_end()
                .child(actions.button(state, &format!("proposal-discard-{}", proposal.id), messages::desktop_meetings_discard(), None))
                .child(actions.button(state, &format!("proposal-accept-{}", proposal.id), messages::desktop_meetings_accept(), Some(&icons::CHECK))));
            entry = actions.menu(entry.focusable(true));
        }
        list = list.child(entry);
    }
    let mut out = col().w_full().gap(6.0).child(list);
    if decides && proposals.len() > 1
        && let Some(seen) = seen
    {
        let whole = seen_whole(proposals, seen);
        let ids: Vec<String> = proposals.iter().map(|p| p.id.clone()).collect();
        let (mid, mid2, ids2) = (id.to_string(), id.to_string(), ids.clone());
        let mut buttons = row().w_full().gap(8.0).justify_end().pt(4.0)
            .child(ghost("proposals-discard-all", messages::desktop_meetings_discard_all(), None, move |s, tx| s.decide_meeting(&mid, false, &ids, tx)).disabled(busy));
        if whole {
            buttons = buttons.child(ghost("proposals-accept-all", messages::desktop_meetings_accept_all(), Some(&icons::CHECK), move |s, tx| s.decide_meeting(&mid2, true, &ids2, tx)).disabled(busy));
        }
        out = out.child(buttons);
    }
    out
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

fn section(key: &str, title: &str, hint: Option<&str>, content: El) -> El {
    col().key(key).w_full().gap(10.0)
        .child(col().w_full().gap(2.0).px(4.0)
            .child(label(title, TITLE, text_1()))
            .children(hint.map(|h| label(h, META, text_2()).wrap())))
        .child(content)
}

fn card(content: El) -> El {
    tile(content.w_full().padding(14.0).radius(18.0))
}

fn error_line(error: &str) -> El {
    label(error, META, glut()).wrap().role("status")
}

fn points(items: &[String], empty: Option<&str>) -> El {
    let mut list = col().w_full().gap(6.0);
    if items.is_empty()
        && let Some(empty) = empty
    {
        return list.child(label(empty, BODY, text_3()));
    }
    for item in items {
        list = list.child(row().w_full().gap(10.0)
            .child(el().size(6.0, 6.0).mt(8.0).radius(3.0).fill(text_3()))
            .child(label(item, BODY, text_1()).grow(1.0).min_w(0.0).wrap()));
    }
    list
}

fn task_row(task: &MeetingTask, assignee: bool) -> El {
    let num = task.num;
    let status = task.status.clone().unwrap_or_else(|| if task.done { "done".into() } else { "todo".into() });
    let mut meta = Vec::new();
    if assignee {
        meta.push(task.assignee.as_ref().map_or(messages::desktop_meetings_unassigned().to_string(), |a| format!("@{a}")));
    }
    if let Some(due) = &task.due_on {
        meta.push(messages::desktop_meetings_due(due));
    }
    meta.push(format!("Z-{num}"));
    row()
        .key(format!("meeting-task-{num}"))
        .role("button")
        .label(&task.title)
        .focusable(true)
        .press_on_return()
        .w_full()
        .min_h(46.0)
        .px(8.0)
        .gap(10.0)
        .center_y()
        .radius(12.0)
        .hover_fill(fill_1())
        .open_reference(move |s, tx| s.open_task(num, tx))
        .child(el().size(16.0, 16.0).radius(8.0)
            .fill(if status == "done" { minze().alpha(0.8) } else { shade(0.0) })
            .border(1.5, if status == "done" { minze() } else { line_strong() }))
        .child(col().grow(1.0).min_w(0.0)
            .child(label(&task.title, BODY, if status == "done" { text_2() } else { text_1() }).wrap())
            .child(label(meta.join(" · "), META, text_2())))
        .child(chip(label(status_label(&status), META, text_2())))
}

pub fn view(state: &State, _look: Look, window: (f32, f32)) -> El {
    let body = match &state.meetings.open {
        Some(_) => meeting_page(state, window),
        None => list_page(state),
    };
    col().key("meetings").w_full().grow(1.0).min_h(0.0).px(28.0).items_center()
        .child(col().w_full().max_w(COLUMN).grow(1.0).min_h(0.0).child(body))
}

fn list_page(state: &State) -> El {
    let owner = state.owner();
    let mut body = col().key("meetings-list").w_full().grow(1.0).min_h(0.0).gap(32.0).pb(24.0)
        .scroll(rune::ScrollSpec { stick_bottom: false });
    if let Some(error) = &state.meetings.error {
        body = body.child(error_line(error));
    }
    match &state.meetings.status {
        None => body = body.child(label(messages::desktop_meetings_meetings_loading(), META, text_2()).key("meetings-loading").px(4.0)),
        Some(Err(_)) => body = body.child(label(messages::desktop_meetings_meetings_failed(), BODY, text_2()).key("meetings-error").role("alert").wrap()),
        Some(Ok(status)) => {
            let mut sources = col().w_full().gap(10.0);
            for platform in &status.platforms {
                sources = sources.child(if platform.provider == "google" { google_tile(state, platform, owner) } else { slack_tile(state, platform, owner) });
            }
            body = body.child(section("meetings-sources", messages::desktop_meetings_connected(), None, sources));
            body = body.child(rules(state, status, owner));
            body = body.child(model(status));
        }
    }
    let mut recent = col().w_full();
    match &state.meetings.list {
        Some(Ok(rows)) if rows.is_empty() => recent = recent.child(label(messages::desktop_meetings_no_meetings(), BODY, text_3()).px(8.0).py(6.0)),
        Some(Ok(rows)) => {
            for row in rows {
                recent = recent.child(recent_row(state, row));
            }
        }
        Some(Err(_)) => recent = recent.child(label(messages::desktop_meetings_list_failed(), BODY, text_2()).role("alert")),
        None => {}
    }
    body = body.child(section(
        "meetings-recent",
        messages::desktop_meetings_recent_meetings(),
        Some(messages::desktop_meetings_one_to_one_visibility()),
        tile(recent.w_full().px(6.0).py(6.0).radius(18.0)),
    ));
    let right = row().gap(8.0).center_y()
        .child(ghost("meetings-add", messages::desktop_meetings_add_transcript(), Some(&icons::PLUS), |s, tx| s.open_transcripts(tx)))
        .child(browser_button());
    col().w_full().grow(1.0).min_h(0.0)
        .child(header(messages::settings_meetings(), Some(messages::desktop_meetings_automatic_imports().into()), Some(right)))
        // The promise in full, never cut off: the header's line is a single one.
        .child(label(messages::desktop_meetings_privacy_explanation(), BODY, text_2())
            .key("meetings-promise").wrap().px(4.0).pb(12.0))
        .child(body)
}

fn sentence(platform: &Platform) -> String {
    if let Some(health) = platform.health.as_ref().and_then(PlatformHealth::text) {
        return health;
    }
    if let Some(problem) = &platform.problem {
        return meeting_reason(problem, crate::i18n::lang(), messages::web_meetings_connection_problem());
    }
    if !platform.connected {
        return messages::desktop_meetings_disconnected().into();
    }
    match &platform.last_meeting_at {
        None => messages::desktop_meetings_connected_no_meetings().into(),
        Some(at) => messages::desktop_meetings_connected_last_meeting(i64::from(platform.meetings), when(at)),
    }
}

fn platform_head(platform: &Platform) -> El {
    let warning = platform.health.is_some() || platform.problem.is_some();
    let dot = if warning { bernstein() } else if platform.connected { minze() } else { fill_2() };
    row().w_full().gap(12.0)
        .child(el().size(10.0, 10.0).mt(6.0).radius(5.0).fill(dot))
        .child(col().grow(1.0).min_w(0.0).gap(2.0)
            .child(label(provider_name(&platform.provider), STRONG, text_1()))
            .child(label(sentence(platform), META, if warning { bernstein() } else { text_2() }).wrap())
            .children(platform.account.as_ref().map(|a| label(messages::desktop_meetings_admin_account(a), META, text_3()))))
}

fn google_tile(state: &State, platform: &Platform, owner: bool) -> El {
    let busy = state.pending.is_some();
    let mut tile_body = col().key("meetings-google").gap(12.0).child(platform_head(platform));
    match (&state.meetings.connect, owner) {
        (Some(form), true) => {
            let mut steps = col().w_full().gap(4.0);
            for (index, step) in setup_steps("Google Workspace").iter().enumerate() { // i18n-ignore: setup guide section identifier
                steps = steps.child(label(format!("{}. {step}", index + 1), META, text_2()).wrap());
            }
            let ready = !form.admin.text.trim().is_empty() && !form.key.text.trim().is_empty();
            tile_body = tile_body
                .child(steps)
                .child(row().w_full().gap(8.0).center_y().flex_wrap()
                    .child(label(messages::desktop_meetings_agent_guide(), META, text_2()))
                    .child(ghost("meetings-guide", messages::desktop_meetings_setup(), Some(&icons::EXTERNAL), |s, tx| s.open_setup_guide(tx))))
                .child(input(&form.admin, "meetings-admin", messages::desktop_meetings_admin_email(), messages::desktop_meetings_admin_email())
                    .on_edit(|s: &mut State| &mut s.meetings.connect.get_or_insert_with(Connect::default).admin))
                .child(col().w_full().gap(4.0)
                    .child(well(text_input(&form.key, MONO).key("meetings-key").label(messages::desktop_meetings_key_file())
                        .single_line().secure().w_full().h(40.0).px(12.0).py(9.0).radius(12.0).color(text_1())
                        .max_len(crate::text_limits::CREDENTIAL)
                        .on_edit(|s: &mut State| &mut s.meetings.connect.get_or_insert_with(Connect::default).key)
                        .on_submit(|s: &mut State, tx| s.connect_google(tx)))
                        .placeholder(messages::desktop_meetings_json_placeholder(), text_3()))
                    .child(label(messages::desktop_meetings_key_privacy(), META, text_3())))
                .children(form.error.as_deref().map(error_line))
                .child(row().w_full().gap(8.0).justify_end()
                    .child(ghost("meetings-connect-cancel", messages::desktop_meetings_cancel(), None, |s, _| s.meetings.connect = None))
                    .child(ghost("meetings-connect-save", if busy { messages::desktop_meetings_reviewing() } else { messages::desktop_meetings_connect() }, None, |s, tx| s.connect_google(tx))
                        .disabled(busy || !ready)));
        }
        (None, true) => {
            let mut buttons = row().w_full().gap(8.0).flex_wrap()
                .child(ghost("meetings-google-connect", if platform.connected { messages::desktop_meetings_replace_key() } else { messages::desktop_meetings_connect() }, None, |s, tx| {
                    s.meetings.connect = Some(Connect::default());
                    tx.focus("meetings-admin", true);
                }));
            if platform.connected {
                buttons = buttons
                    .child(ghost("meetings-sync", messages::desktop_meetings_sync_now(), None, |s, tx| s.meeting_submit(MeetingEdit::Sync, Action::Write, tx)).disabled(busy))
                    .child(ghost("meetings-google-disconnect", messages::desktop_meetings_disconnect(), None, |s, tx| {
                        s.meeting_submit(MeetingEdit::Disconnect { provider: "google".into() }, Action::Write, tx)
                    }).disabled(busy));
            }
            tile_body = tile_body.child(buttons);
        }
        _ => {}
    }
    card(tile_body)
}

fn slack_tile(state: &State, platform: &Platform, owner: bool) -> El {
    let connected = platform.connected;
    let mut tile_body = col().key("meetings-slack").gap(12.0).child(platform_head(platform));
    if !connected {
        tile_body = tile_body.child(label(messages::desktop_meetings_slack_import_hint(), META, text_2()).wrap());
    }
    if owner {
        tile_body = tile_body.child(row().child(ghost("meetings-slack-toggle", if connected { messages::settings_turn_off() } else { messages::desktop_meetings_enable() }, None, move |s, tx| {
            let edit = if connected {
                MeetingEdit::Disconnect { provider: "slack".into() }
            } else {
                MeetingEdit::Connect { provider: "slack".into(), admin: None, key: None }
            };
            s.meeting_submit(edit, Action::Write, tx)
        }).disabled(state.pending.is_some())));
    }
    card(tile_body)
}

fn rules(state: &State, status: &Status, owner: bool) -> El {
    let settings = &status.settings;
    let busy = state.pending.is_some() || !owner;
    let choice_row = |key: &str, caption: &str, hint: &str, current: &str, choices: Vec<(String, String)>, save: fn(String) -> MeetingEdit| {
        let mut chips = row().gap(6.0).flex_wrap();
        for (value, text) in choices {
            let on = value == current;
            let edit_value = value.clone();
            let mut chip = ghost(&format!("{key}-{value}"), &text, on.then_some(&icons::CHECK), move |s, tx| {
                if !on {
                    s.meeting_submit(save(edit_value.clone()), Action::Write, tx);
                }
            })
            .checked(on)
            .disabled(busy && !on);
            if on {
                chip = chip.fill(fill_2()).border(1.0, line_strong());
            }
            chips = chips.child(chip);
        }
        row().key(key).w_full().gap(16.0).py(12.0).center_y().flex_wrap()
            .child(col().grow(1.0).min_w(200.0)
                .child(label(caption, STRONG, text_1()))
                .child(label(hint, META, text_2()).wrap()))
            .child(chips)
    };
    let rule_choices = || meetings::rules().iter().map(|(v, t)| (v.to_string(), t.to_string())).collect::<Vec<_>>();
    let rows = col().w_full()
        .child(choice_row("meetings-external", messages::desktop_meetings_with_guests(), messages::desktop_meetings_external_guests(), &settings.external_rule, rule_choices(),
            |rule| MeetingEdit::Settings { external_rule: Some(rule), private_rule: None, transcript_days: None }))
        .child(choice_row("meetings-private", messages::desktop_meetings_marked_private(), messages::desktop_meetings_private_on_calendar(), &settings.private_rule, rule_choices(),
            |rule| MeetingEdit::Settings { external_rule: None, private_rule: Some(rule), transcript_days: None }))
        .child(choice_row("meetings-retention", messages::desktop_meetings_retention(), messages::desktop_meetings_retention_hint(),
            &settings.transcript_days.to_string(),
            meetings::RETENTION.iter().map(|d| (d.to_string(), messages::desktop_meetings_retention_days(i64::from(*d)))).collect(),
            |days| MeetingEdit::Settings { external_rule: None, private_rule: None, transcript_days: days.parse().ok() }));
    section(
        "meetings-rules",
        messages::desktop_meetings_rules_title(),
        Some(if owner { messages::desktop_meetings_owner_rules_only() } else { messages::desktop_meetings_owner_settings_only() }),
        card(rows.px(2.0)),
    )
}

fn model(status: &Status) -> El {
    let model = &status.model;
    let jobs: Vec<&str> = model.jobs.iter().map(|job| if job == "meeting.extract" { messages::desktop_meetings_analyse_job() } else { job.as_str() }).collect();
    let waiting = if model.waiting_for_agent > 0 { messages::desktop_meetings_meetings_pending(model.waiting_for_agent) } else { String::new() };
    section(
        "meetings-model",
        messages::desktop_meetings_ai(),
        Some(messages::desktop_meetings_ai_hint()),
        card(col().gap(6.0)
            .child(label(model.problem.as_deref().map_or_else(|| messages::desktop_meetings_analysis_ready().into(), |reason| meeting_reason(reason, crate::i18n::lang(), messages::web_meetings_die_ki_ist_gerade())), BODY,
                if model.problem.is_some() { bernstein() } else { text_1() }).wrap())
            .child(label(messages::desktop_meetings_jobs(jobs.join(", "), waiting), META, text_2()).wrap())),
    )
}

fn recent_row(state: &State, meeting: &Row) -> El {
    let id = meeting.id.clone();
    let actions = meeting_actions(&id);
    // A departed person's meeting: listed for the workspace owner to delete, never to read.
    let meta = match (&meeting.started_at, &meeting.provider) {
        (Some(at), Some(provider)) => Some(format!(
            "{} · {}{}{}",
            when(at),
            provider_name(provider),
            meeting.project.as_ref().map(|p| format!(" · {p}")).unwrap_or_default(),
            if meeting.shared { messages::desktop_meetings_shared_suffix() } else { "" }
        )),
        _ => None,
    };
    let mut line = row().key(format!("meeting-row-{}", meeting.id)).w_full().min_h(48.0).px(8.0).gap(10.0).center_y().radius(12.0);
    let text = col().grow(1.0).min_w(0.0)
        .child(if meeting.orphan {
            label(messages::desktop_meetings_former_member_private(), BODY, text_2()).wrap()
        } else {
            label(meeting.title.as_deref().unwrap_or(messages::desktop_meetings_meeting()), BODY, text_1()).wrap()
        })
        .children(meta.map(|m| label(m, META, text_2()).wrap()));
    if meeting.orphan {
        line = line.child(text);
    } else {
        line = line.role("button").label(meeting.title.as_deref().unwrap_or(messages::desktop_meetings_meeting())).focusable(true).press_on_return()
            .hover_fill(fill_1())
            .on_press_tx(actions.handler(messages::capture_open()))
            .child(text);
    }
    if let Some(state_name) = &meeting.state {
        let tone = match state_name.as_str() {
            "asking" => bernstein(),
            "ready" => text_2(),
            _ => text_3(),
        };
        line = line.child(chip(label(state_label(state_name), META, tone)));
    }
    if meeting.yours || meeting.orphan {
        let armed = state.meetings.deleting.as_deref() == Some(meeting.id.as_str());
        let title = if armed { messages::desktop_meetings_confirm_delete() } else { messages::desktop_meetings_delete() };
        let mut button = actions.button(state, &format!("meeting-delete-{id}"), title, armed.then_some(&icons::TRASH));
        if armed {
            button = button.border(1.0, glut()).fill(glut().alpha(0.16));
        }
        line = line.child(button);
    }
    actions.menu(line.focusable(true))
}

fn meeting_actions(id: &str) -> super::context::Actions {
    let id = id.to_owned();
    super::context::Actions::new(move |state| {
        let (orphan, yours, shared, asking) = if let Some(m) = state.meetings.meeting().filter(|m| m.id == id)
        {
            (false, m.yours, m.shared, m.state == "asking")
        } else if let Some(r) = state
            .meetings
            .list
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|rows| rows.iter().find(|r| r.id == id))
        {
            (r.orphan, r.yours, r.shared, r.state.as_deref() == Some("asking"))
        } else {
            return vec![];
        };
        let mut items = Vec::new();
        if !orphan {
            let id = id.clone();
            items.push(super::context::Item::new(
                messages::capture_open(),
                move |s, tx| s.open_meeting(&id, tx),
            ));
        }
        if yours && !orphan && state.pending.is_none() {
            if asking {
                for (title, read) in [
                    (messages::desktop_meetings_analyse(), true),
                    (messages::desktop_meetings_do_not_analyse(), false),
                ] {
                    let id = id.clone();
                    items.push(super::context::Item::new(title, move |s, tx| {
                        let edit = if read {
                            MeetingEdit::Read { id: id.clone() }
                        } else {
                            MeetingEdit::Skip { id: id.clone() }
                        };
                        s.meeting_submit(edit, Action::Write, tx);
                    }));
                }
            }
            if !shared {
                let id = id.clone();
                items.push(super::context::Item::new(
                    messages::desktop_meetings_share(),
                    move |s, tx| {
                        s.show_meeting_control(&id, MeetingControl::Share, tx);
                    },
                ));
            }
            let id = id.clone();
            items.push(super::context::Item::new(
                messages::labels_field_project(),
                move |s, tx| {
                    s.show_meeting_control(&id, MeetingControl::Project, tx);
                },
            ));
        }
        if (orphan || yours) && state.pending.is_none() {
            let id = id.clone();
            items.push(
                super::context::Item::new(
                    if state.meetings.deleting.as_ref() == Some(&id) {
                        messages::desktop_meetings_confirm_delete()
                    } else {
                        messages::desktop_meetings_delete()
                    },
                    move |s, tx| {
                        if s.meetings.deleting.as_ref() == Some(&id) {
                            return s.meeting_submit(
                                MeetingEdit::Delete { id: id.clone() },
                                Action::Deleted(id.clone()),
                                tx,
                            );
                        }
                        s.meetings.deleting = Some(id.clone());
                        tx.focus(format!("meeting-delete-{id}"), true);
                    },
                )
                .danger(),
            );
        }
        items
    })
}

fn meeting_page(state: &State, window: (f32, f32)) -> El {
    let back = row().w_full().pb(6.0).child(ghost("meeting-back", messages::desktop_meetings_all_meetings(), None, |s, tx| {
        s.meetings_back(tx);
    }));
    let meeting = match &state.meetings.one {
        None => return col().w_full().child(back).child(label(messages::desktop_meetings_meeting_loading(), META, text_2()).key("meeting-loading")),
        Some(Err(_)) => {
            return col().w_full().child(back).child(header(messages::desktop_meetings_meeting(), None, None))
                .child(label(messages::desktop_meetings_meeting_missing(), BODY, text_2()).key("meeting-gone"));
        }
        Some(Ok(meeting)) => meeting,
    };
    let id = meeting.id.clone();
    let people: Vec<String> = meeting.people.iter().map(|p| if p.external { messages::desktop_meetings_external_person(&p.name) } else { p.name.clone() }).collect();
    let lede = format!("{} · {} · {}", provider_name(&meeting.provider), when(&meeting.started_at), people.join(", "));
    let mut body = col().key("meeting-page").w_full().grow(1.0).min_h(0.0).gap(30.0).pb(24.0)
        .scroll(rune::ScrollSpec { stick_bottom: false });
    if let Some(error) = &state.meetings.error {
        body = body.child(error_line(error));
    }
    if meeting.state == "asking" && meeting.yours {
        let actions = meeting_actions(&id);
        body = body.child(card(col().key("meeting-asking").gap(12.0)
            .child(label(if meeting.external { messages::desktop_meetings_ask_external() } else { messages::desktop_meetings_ask_analyse() }, BODY, text_1()).wrap())
            .child(row().gap(8.0)
                .child(actions.button(state, "meeting-read", messages::desktop_meetings_analyse(), Some(&icons::CHECK)))
                .child(actions.button(state, "meeting-skip", messages::desktop_meetings_do_not_analyse(), None)))));
    }
    match meeting.state.as_str() {
        "waiting" => body = body.child(card(label(messages::desktop_meetings_waiting_for_transcript(), BODY, text_2()).key("meeting-waiting"))),
        "processing" => body = body.child(card(label(messages::desktop_meetings_analysing(), BODY, text_2()).key("meeting-waiting"))),
        "agent" => {
            let stored = meeting.agent.as_ref().and_then(|a| a.reason.as_ref()).and_then(|r| r.as_str());
            let fallback = messages::web_meetings_die_ki_ist_gerade();
            let reason = stored.map_or_else(|| fallback.to_owned(), |r| meeting_reason(r, crate::i18n::lang(), fallback));
            body = body.child(card(label(messages::desktop_meetings_awaiting_reason(reason), BODY, text_2()).key("meeting-agent").wrap()));
        }
        _ => {}
    }
    let mine = meeting.mine();
    if !mine.is_empty() {
        body = body.child(section(
            "meeting-proposed",
            &messages::desktop_meetings_your_pending_decisions(mine.len()),
            Some(messages::desktop_meetings_suggestion_hint()),
            // The page's scroller below the back button, the header and this section's title:
            // measured at about 270 points; a little more keeps it on the safe side.
            tile(review(state, &id, &mine, true, Some(Seen {
                height: (window.1 - 300.0).max(0.0),
                width: COLUMN.min(window.0 - 240.0 - 56.0) - 28.0,
                above: 0.0,
            })).w_full().px(14.0).py(2.0).radius(18.0)),
        ));
    }
    let others = meeting.others();
    if !others.is_empty() {
        body = body.child(section(
            "meeting-proposed-others",
            &messages::desktop_meetings_open_decisions(others.len()),
            Some(messages::desktop_meetings_owner_decides()),
            tile(review(state, &id, &others, false, None).w_full().px(14.0).py(2.0).radius(18.0)),
        ));
    }
    let mut summary = col().gap(14.0)
        .child(col().w_full().gap(6.0)
            .child(label(messages::desktop_meetings_decided(), EYEBROW, text_3()))
            .child(points(&meeting.summary.decisions, Some(messages::desktop_meetings_nothing_recorded()))));
    if !meeting.summary.open.is_empty() {
        summary = summary.child(col().w_full().gap(6.0).child(label(messages::desktop_meetings_open(), EYEBROW, text_3())).child(points(&meeting.summary.open, None)));
    }
    body = body.child(section("meeting-summary", messages::desktop_meetings_discussed(), None, card(summary)));
    if !meeting.tasks.is_empty() {
        let mut list = col().w_full();
        for task in &meeting.tasks {
            list = list.child(task_row(task, true));
        }
        body = body.child(section("meeting-tasks", messages::desktop_meetings_all_tasks(), None, tile(list.px(6.0).py(6.0).radius(18.0))));
    }
    if !meeting.mentioned.is_empty() {
        let mut list = col().w_full();
        for task in &meeting.mentioned {
            list = list.child(task_row(task, false));
        }
        body = body.child(section("meeting-mentioned", messages::desktop_meetings_already_exists(), Some(messages::desktop_meetings_accepted_notes()), tile(list.px(6.0).py(6.0).radius(18.0))));
    }
    if let Some(follow) = meeting.follow_ups.as_ref().filter(|f| !f.tasks.is_empty()) {
        let id = follow.meeting.id.clone();
        let open = move |s: &mut State, tx: &mut Tx| s.open_meeting(&id, tx);
        let earlier = ghost("meeting-earlier", &format!("{}, {}", follow.meeting.title, when(&follow.meeting.started_at)), Some(&icons::CHEVRON), open.clone());
        let mut list = col().w_full().child(row().key(format!("earlier-{}", follow.meeting.id)).px(4.0).pb(4.0).child(super::context::reference(earlier, open)));
        for task in &follow.tasks {
            list = list.child(task_row(task, true));
        }
        body = body.child(section("meeting-follow-ups", messages::desktop_meetings_from_last_time(), None, tile(list.px(6.0).py(6.0).radius(18.0))));
    }
    body = body.child(sharing(state, meeting));
    body = body.child(filing(state, meeting));
    col().w_full().grow(1.0).min_h(0.0)
        .child(back)
        .child(header(&meeting.title, Some(lede), Some(browser_button())))
        .child(body)
}

#[test]
fn historical_meeting_reason_uses_the_reader_language() {
    use crate::i18n::Lang;
    let stored = messages::server_errors_ai_no_key_in(Lang::De);
    for language in [Lang::En, Lang::De] {
        assert_eq!(meeting_reason(stored, language, messages::web_meetings_die_ki_ist_gerade_in(language)), messages::web_meetings_ai_no_key_in(language));
    }
}

/// Who sees the meeting. Only its owner until shared; sharing is one step, said before it is
/// taken, and cannot be taken back: what people read once cannot be unread.
fn sharing(state: &State, meeting: &Meeting) -> El {
    if meeting.shared {
        return section("meeting-sharing", messages::desktop_meetings_visibility(), None,
            card(label(messages::desktop_meetings_team_visibility(), BODY, text_2()).wrap()));
    }
    if !meeting.yours {
        return el();
    }
    let busy = state.pending.is_some();
    let asking = state.meetings.sharing;
    let id = meeting.id.clone();
    let mut buttons = row().w_full().gap(8.0).justify_end();
    buttons = if asking {
        buttons
            .child(ghost("meeting-share-cancel", messages::desktop_meetings_cancel(), None, |s, _| s.meetings.sharing = false).disabled(busy))
            .child(ghost("meeting-share-confirm", messages::desktop_meetings_confirm_share(), None, move |s, tx| {
                s.meeting_submit(MeetingEdit::Share { id: id.clone() }, Action::Write, tx)
            }).disabled(busy).border(1.0, bernstein()))
    } else {
        buttons.child(meeting_actions(&meeting.id).button(state, "meeting-share", messages::desktop_meetings_share(), None))
    };
    section("meeting-sharing", messages::desktop_meetings_visibility(), None, card(col().gap(12.0)
        .child(label(if asking {
            messages::desktop_meetings_share_confirmation()
        } else {
            messages::desktop_meetings_private_visibility()
        }, BODY, if asking { text_1() } else { text_2() }).wrap().role(if asking { "alert" } else { "text" }))
        .child(buttons)))
}

fn filing(state: &State, meeting: &Meeting) -> El {
    let filed = match meeting.filed.as_deref() {
        Some("person") => Some(messages::desktop_meetings_assigned_manually()),
        Some("series") => Some(messages::desktop_meetings_same_as_series()),
        Some("inferred") => Some(messages::desktop_meetings_inferred_by_zack()),
        _ => None,
    };
    let current = meeting.project.as_ref().map_or(messages::desktop_meetings_no_project().to_string(), |p| p.name.clone());
    let mut content = col().gap(10.0).child(row().w_full().gap(10.0).center_y()
        .child(label(&current, BODY, text_1()).grow(1.0).min_w(0.0))
        .children(filed.map(|f| chip(label(f, META, text_2()))))
        .children(meeting.yours.then(|| meeting_actions(&meeting.id).named_button(state, "meeting-file", messages::labels_field_project(), if state.meetings.filing { messages::settings_areas_done() } else { messages::desktop_meetings_change() }, None))));
    if state.meetings.filing && meeting.yours {
        let projects = state.model.data.as_ref().map(|d| d.projects.clone()).unwrap_or_default();
        let mut chips = row().key("meeting-projects").w_full().gap(6.0).flex_wrap();
        for project in projects.iter().filter(|p| p.archived_at.is_none()) {
            let on = meeting.project.as_ref().is_some_and(|m| m.slug == project.slug);
            let (id, slug) = (meeting.id.clone(), project.slug.clone());
            chips = chips.child(ghost(&format!("meeting-project-{}", project.slug), &project.name, on.then_some(&icons::CHECK), move |s, tx| {
                if !on {
                    s.meeting_submit(MeetingEdit::File { id: id.clone(), project: Some(slug.clone()) }, Action::Write, tx);
                }
            }).checked(on).disabled(state.pending.is_some()));
        }
        content = content.child(chips);
    }
    section("meeting-filing", messages::labels_field_project(), None, card(content))
}

/// Scenes for the smoke run, with the made-up team and its meetings (nothing real).
pub mod scenes {
    use super::*;
    use crate::api::Api;

    /// The invented team, the area switched on, its meetings and the request log staged.
    pub fn team(state: &mut State) {
        if let Some(mock) = &mut state.mock {
            crate::mock::inbox::fragen(mock);
            mock.meetings = crate::mock::meetings::MockMeetings::stage(true);
            mock.handoffs = crate::mock::handoffs::MockHandoffs::stage(&mock.data.me.id);
            for area in mock.data.areas.iter_mut().filter(|a| a.id == "meetings") {
                area.enabled = true;
            }
            if let Ok(snapshot) = mock.snapshot() {
                state.model.replace(snapshot);
            }
        }
    }

    pub fn list(state: &mut State) {
        team(state);
        state.show(Screen::Meetings, &mut Tx::default());
    }

    pub fn one(state: &mut State) {
        team(state);
        state.open_meeting("m-weekly", &mut Tx::default());
    }

    pub fn asking(state: &mut State) {
        team(state);
        state.open_meeting("m-hafenblick", &mut Tx::default());
    }

    /// The Inbox with one meeting card on top.
    fn card_first(state: &mut State, id: &str) {
        team(state);
        state.model.show(Screen::Inbox);
        let wanted = format!("row-{id}");
        let mut turns = 0;
        while let Some(card) = state.card().filter(|c| c.id != wanted).map(|c| c.id.clone()) {
            state.model.skip(&card);
            turns += 1;
            if turns > 40 {
                break;
            }
        }
    }

    pub fn card(state: &mut State) {
        card_first(state, "m-weekly");
    }

    pub fn card_opened(state: &mut State) {
        card(state);
        state.toggle_card(&mut Tx::default());
    }

    pub fn card_asking(state: &mut State) {
        card_first(state, "m-hafenblick");
    }

    pub fn settings(state: &mut State) {
        team(state);
        state.open_settings(&mut Tx::default());
    }

    /// A pasted transcript, which becomes the person's own meeting.
    pub fn transcript(state: &mut State) {
        team(state);
        super::super::capture::scene(state);
        if let Some(form) = &mut state.capture.form {
            form.paste = true;
            form.text.text = messages::desktop_meetings_mock_transcript().into();
            form.title.text = messages::desktop_meetings_mock_meeting().into();
        }
    }

    pub fn handoffs(state: &mut State) {
        team(state);
        state.show(Screen::Agents, &mut Tx::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proposal(id: &str, kind: &str, title: &str, body: Option<&str>, note: Option<&str>) -> Proposal {
        serde_json::from_value(serde_json::json!({
            "id": id, "kind": kind, "state": "open", "yours": true,
            "proposed": { "title": title, "body": body, "note": note },
        }))
        .expect("proposal")
    }

    fn draft(title: &str, body: &str) -> Draft {
        Draft { title: TextEdit::new(title), body: TextEdit::new(body), ..Draft::default() }
    }

    #[test]
    fn share_waits_for_the_open_meetings_detail_and_permissions() {
        let mut state = State::new();
        let mut tx = Tx::default();
        state.meetings.open = Some("weekly".into());
        state.show_meeting_control("weekly", MeetingControl::Share, &mut tx);
        assert!(!state.meetings.sharing);
        state.meetings.one = Some(Ok(Meeting {
            id: "weekly".into(),
            yours: true,
            ..Default::default()
        }));
        assert!(state.apply_meeting_control(&mut tx));
        assert!(state.meetings.sharing);
        assert!(!state.apply_meeting_control(&mut tx));
        state.close_meeting();
        state.meetings.open = Some("weekly".into());
        state.show_meeting_control("weekly", MeetingControl::Project, &mut tx);
        state.meetings.one = Some(Ok(Meeting {
            id: "weekly".into(),
            yours: false,
            ..Default::default()
        }));
        assert!(!state.apply_meeting_control(&mut tx));
        assert!(!state.meetings.filing);
    }

    #[test]
    fn only_changed_wording_is_sent_and_a_cleared_text_is_sent_cleared() {
        let task = proposal("p1", "task", "Messplan schreiben", Some("Eine Seite."), None);
        let note = proposal("p2", "update", "Raster", None, Some("Zwölf Spalten."));
        let decision = proposal("p3", "decision", "Start am 18. Januar", None, None);
        let untouched = proposal("p4", "task", "Inventur", Some("Alles zählen."), None);
        let drafts = HashMap::from([
            ("p1".to_string(), draft("Messplan für den Pilot schreiben ", "")),
            ("p2".to_string(), draft("", "")),
            ("p3".to_string(), draft("Start am 18. Januar", "")),
            ("p4".to_string(), draft("Inventur", "Alles zählen.")),
        ]);
        let sent = wording(&[&task, &note, &decision, &untouched], &drafts);
        assert_eq!(
            sent,
            vec![
                Wording { id: "p1".into(), title: Some("Messplan für den Pilot schreiben".into()), body: Some(None) },
                Wording { id: "p2".into(), title: None, body: Some(Some(String::new())) },
            ]
        );
        // Nothing typed at all: Zack's wording, as shown.
        assert!(wording(&[&task], &HashMap::new()).is_empty());
    }

    #[test]
    fn all_are_accepted_at_once_only_where_all_are_in_view() {
        let task = proposal("p1", "task", "Messplan schreiben", Some("Eine Seite."), None);
        let decision = proposal("p2", "decision", "Wir bleiben beim Start am 18. Januar", None, None);
        let long = proposal("p3", "task", "Messplan schreiben", Some(&"Ein langer Text für das Team. ".repeat(40)), None);
        // A card in a 1440 × 1000 window: 560 points seen at once, 516 wide, two title lines.
        let card = Seen { height: 560.0, width: 516.0, above: 80.0 };
        assert!(seen_whole(&[&task, &decision], card));
        assert!(!seen_whole(&[&task, &decision, &long], card));
        // The smallest window shows none of it whole.
        assert!(!seen_whole(&[&task, &decision], Seen { height: 120.0, ..card }));
    }
}
