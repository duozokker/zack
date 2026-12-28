//! `zack://` links: from a browser, another app, a notification or a second launch.
use crate::state::{Act, Screen, State, ToastAct};
use rune::Tx;

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// Bring the window forward, nothing else.
    Front,
    Go(Screen),
    /// An issue or a proposal.
    Issue(String),
    /// A question in the inbox, by its id.
    Ask(String),
    Project(String),
    Page(String),
}
impl Link {
    /// `None` for anything that is not ours. A link comes from anywhere, so ids are plain or refused.
    pub fn parse(url: &str) -> Option<Self> {
        let (scheme, rest) = url.trim().split_once("://")?;
        if !scheme.eq_ignore_ascii_case(super::SCHEME) {
            return None;
        }
        let rest = rest.split(['?', '#']).next()?.trim_end_matches('/');
        let (head, id) = rest.split_once('/').unwrap_or((rest, ""));
        let plain = !id.is_empty()
            && id.len() <= 128
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
        let id = || plain.then(|| id.to_string());
        Some(match (head, rest.contains('/')) {
            ("issue" | "proposal", true) => Self::Issue(id()?),
            ("ask", true) => Self::Ask(id()?),
            ("project", true) => Self::Project(id()?),
            ("page", true) => Self::Page(id()?),
            ("inbox", false) => Self::Go(Screen::Inbox),
            ("my", false) => Self::Go(Screen::My),
            ("issues", false) => Self::Go(Screen::Issues),
            ("projects", false) => Self::Go(Screen::Projects),
            ("views", false) => Self::Go(Screen::Views),
            ("wiki", false) => Self::Go(Screen::Wiki),
            ("agents", false) => Self::Go(Screen::Agents),
            _ => Self::Front,
        })
    }
}

/// `App::on_open_url`.
pub fn opened(s: &mut State, url: &str, tx: &mut Tx) {
    // Windows reports a click on a notification as a link, with ours inside.
    let link = match rune_notify::click_from_url(url) {
        Some(click) => super::notify::target(&click),
        None => Link::parse(url),
    };
    if let Some(link) = link {
        follow(s, link, None, tx);
    }
}

/// Brings the window forward, also from the Dock. `token` is the permission a Linux desktop gives to
/// take the focus.
pub(super) fn front(s: &State, token: Option<&str>) {
    if let Some(w) = &s.shell.window {
        w.open();
        match token {
            Some(token) => w.activate(token),
            None => w.focus(),
        }
    }
}
/// Goes there once the workspace is known and no dialog holds unsent text. Says so if that is later.
pub fn follow(s: &mut State, link: Link, token: Option<&str>, tx: &mut Tx) {
    front(s, token);
    if link == Link::Front {
        return;
    }
    s.shell.link = Some(link);
    poll(s, tx);
    let later = match &s.shell.link {
        None => return,
        Some(_) if s.holding() => "The link opens once you finish or close this dialog",
        Some(_) if s.welcome.is_some() => "The link opens once you are signed in",
        Some(_) if s.offline => "The link opens once Zack is connected",
        Some(_) => return,
    };
    s.say(later, ToastAct::None);
    s.arm(tx);
}

/// Follows a link that waited. True if the screen changed.
pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    // Behind the sign-in is no workspace yet, or one that nobody sees.
    if s.welcome.is_some() || s.live.is_some() && s.db.who.is_empty() {
        return false;
    }
    if s.holding() {
        return false;
    }
    let Some(link) = s.shell.link.take() else {
        return false;
    };
    if s.locked.is_some() {
        return false;
    }
    // What this device remembers may be older than the link: a question somebody answered elsewhere,
    // an issue that is gone. Only a list from the server says what is there.
    if s.live.is_some() && !s.current && !matches!(link, Link::Front | Link::Go(_)) {
        s.shell.link = Some(link);
        return false;
    }
    let (missing, here) = match &link {
        Link::Front => return false,
        Link::Go(_) => ("", true),
        Link::Issue(id) => (
            "This issue is not in your workspace",
            s.db.issue(id).is_some(),
        ),
        Link::Ask(id) => (
            "This question is no longer open",
            s.db.inbox.iter().any(|a| a.id == *id),
        ),
        Link::Project(id) => (
            "This project is not in your workspace",
            s.db.projects.iter().any(|p| p.id == *id),
        ),
        Link::Page(id) => (
            "This page is not in your workspace",
            s.db.page(id).is_some(),
        ),
    };
    if !here {
        s.say(missing, ToastAct::None);
        s.arm(tx);
        return true;
    }
    let acts = match link {
        Link::Front => vec![],
        Link::Go(to) => vec![Act::Go(to)],
        Link::Issue(id) => vec![Act::Open(id)],
        Link::Ask(id) => vec![Act::Go(Screen::Inbox), Act::Item(id)],
        Link::Project(id) => vec![Act::OpenProject(id)],
        Link::Page(id) => vec![Act::OpenPage(id)],
    };
    s.pointer = false;
    tx.instant();
    s.run(Act::CloseOverlay, tx);
    for act in acts {
        s.run(act, tx);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_name_places_and_nothing_else() {
        for (url, link) in [
            ("zack://issue/Z-42", Some(Link::Issue("Z-42".into()))),
            ("ZACK://proposal/Z-7/", Some(Link::Issue("Z-7".into()))),
            ("zack://ask/01J-a_b.c", Some(Link::Ask("01J-a_b.c".into()))),
            ("zack://inbox", Some(Link::Go(Screen::Inbox))),
            ("zack://wiki/?from=mail", Some(Link::Go(Screen::Wiki))),
            // Something newer than this app still brings it forward.
            ("zack://", Some(Link::Front)),
            ("zack://meeting/1", Some(Link::Front)),
            // Ids are plain.
            ("zack://issue/", Some(Link::Front)),
            ("zack://issue/../../etc", None),
            ("zack://page/a%20b", None),
            ("https://example.com/issue/Z-42", None),
            ("issue/Z-42", None),
        ] {
            assert_eq!(Link::parse(url), link, "{url}");
        }
        assert_eq!(
            Link::parse(&format!("zack://issue/{}", "a".repeat(129))),
            None
        );
    }
    #[test]
    fn a_link_opens_what_it_names() {
        let mut s = State::mock();
        let mut tx = Tx::default();
        opened(&mut s, "zack://issue/Z-42", &mut tx);
        assert_eq!(s.open.as_deref(), Some("Z-42"));
        let ask = s.db.inbox[1].id.clone();
        opened(&mut s, &format!("zack://ask/{ask}"), &mut tx);
        assert_eq!((s.screen, s.item.as_ref()), (Screen::Inbox, Some(&ask)));
        assert!(s.open.is_none());
        opened(&mut s, "zack://issue/NOPE-1", &mut tx);
        assert!(
            s.toast
                .as_ref()
                .unwrap()
                .text
                .contains("not in your workspace")
        );
        opened(&mut s, "zack://ask/gone", &mut tx);
        assert!(s.toast.as_ref().unwrap().text.contains("no longer open"));
    }
    #[test]
    fn a_link_waits_for_the_workspace() {
        let mut s = State::mock();
        let who = std::mem::take(&mut s.db.who);
        // Nothing listens there, so the workspace never arrives by itself.
        let login = crate::sync::Login {
            origin: "http://127.0.0.1:1".into(),
            token: "t".into(),
            key: None,
            profile: None,
        };
        s.live = Some(crate::sync::start(login, None, || {}).unwrap());
        let mut tx = Tx::default();
        opened(&mut s, "zack://issue/Z-42", &mut tx);
        assert!(s.open.is_none() && s.toast.is_none());
        s.db.who = who;
        assert!(!poll(&mut s, &mut tx) && s.open.is_none());
        s.current = true;
        assert!(poll(&mut s, &mut tx));
        assert_eq!(s.open.as_deref(), Some("Z-42"));
        assert!(!poll(&mut s, &mut tx));
        // What this device remembers does not say what exists, neither for what it knows nor for
        // what it does not. The first answer does.
        let (ask, project) = (s.db.inbox[0].id.clone(), s.db.projects[0].id.clone());
        let page = s.db.pages[0].id.clone();
        for (link, known) in [
            ("issue/Z-42".into(), true),
            ("issue/Z-999".into(), false),
            (format!("ask/{ask}"), true),
            ("ask/new".into(), false),
            (format!("project/{project}"), true),
            ("project/new".into(), false),
            (format!("page/{page}"), true),
            ("page/new".into(), false),
        ] {
            s.run(Act::Go(Screen::My), &mut tx);
            (s.current, s.toast) = (false, None);
            opened(&mut s, &format!("zack://{link}"), &mut tx);
            assert!(s.toast.is_none() && s.shell.link.is_some(), "{link}");
            assert!(s.screen == Screen::My && s.open.is_none(), "{link}");
            s.current = true;
            assert!(poll(&mut s, &mut tx), "{link}");
            assert_eq!(s.toast.is_none(), known, "{link}");
        }
        // A place is always there.
        s.current = false;
        opened(&mut s, "zack://wiki", &mut tx);
        assert_eq!(s.screen, Screen::Wiki);
    }
    /// Every dialog, every way to navigate: what was typed is still there, and the link follows later.
    #[test]
    fn unsent_text_survives_every_way_to_navigate() {
        use crate::state::Overlay;
        use rune::TextEdit;
        type Fill = fn(&mut State);
        let dialogs: [(Act, Fill, &str); 4] = [
            (
                Act::New(String::new()),
                |s| s.draft.title = TextEdit::new("Mine"),
                "new issue",
            ),
            (
                Act::NewProject,
                |s| s.draft.desc = TextEdit::new("Mine"),
                "new project",
            ),
            (
                Act::Status(vec!["Z-42".into()], crate::model::St::Needs),
                |s| s.question = TextEdit::new("Mine"),
                "question",
            ),
            (Act::Connect, |s| s.server = TextEdit::new("mine"), ""),
        ];
        type Way = fn(&mut State, &mut Tx);
        let ways: [(&str, Way); 8] = [
            ("link", |s, tx| opened(s, "zack://issue/Z-45", tx)),
            ("missing", |s, tx| opened(s, "zack://ask/gone", tx)),
            ("front", |s, tx| opened(s, "zack://", tx)),
            ("menu", |s, tx| s.run(Act::Go(Screen::Wiki), tx)),
            ("new", |s, tx| s.run(Act::New(String::new()), tx)),
            ("project", |s, tx| s.run(Act::NewProject, tx)),
            ("search", |s, tx| s.run(Act::Palette, tx)),
            ("connect", |s, tx| s.run(Act::Connect, tx)),
        ];
        for (open, fill, what) in dialogs {
            for (way, go) in ways {
                let (mut s, mut tx) = (State::mock(), Tx::default());
                s.run(open.clone(), &mut tx);
                fill(&mut s);
                let before = format!("{:?}", s.ov);
                go(&mut s, &mut tx);
                assert_eq!(format!("{:?}", s.ov), before, "{open:?} {way}");
                assert!(s.holding(), "{open:?} {way}");
                let left = s.unsent().map(|u| u.words()).unwrap_or_default();
                assert_eq!(left.trim_end_matches(" is"), what, "{way}");
                assert_eq!(s.screen, Screen::Inbox, "{open:?} {way}");
                // The person closes the dialog. Only now the link may go on.
                s.run(Act::CloseOverlay, &mut tx);
                assert!(s.shell.link.is_none());
                assert_eq!(s.open.is_some(), way == "link", "{open:?} {way}");
            }
        }
        // A menu of the dialog is part of it.
        let (mut s, mut tx) = (State::mock(), Tx::default());
        s.run(Act::New("Mine".into()), &mut tx);
        s.run(Act::DraftMenu(crate::state::Prop::Who), &mut tx);
        opened(&mut s, "zack://inbox", &mut tx);
        assert!(matches!(s.ov, Some(Overlay::Menu(_))) && s.draft.title.text == "Mine");
    }
    #[test]
    fn a_comment_waits_at_its_issue() {
        use rune::TextEdit;
        let (mut s, mut tx) = (State::mock(), Tx::default());
        s.run(Act::Open("Z-42".into()), &mut tx);
        s.comment = TextEdit::new("Half a thought");
        opened(&mut s, "zack://issue/Z-45", &mut tx);
        assert!(s.comment.text.is_empty() && s.unsent().unwrap().words() == "comment is");
        opened(&mut s, "zack://wiki", &mut tx);
        opened(&mut s, "zack://issue/Z-42", &mut tx);
        assert_eq!(s.comment.text, "Half a thought");
        s.run(Act::Comment, &mut tx);
        assert!(s.comment.text.is_empty() && s.unsent().is_none());
    }
}
