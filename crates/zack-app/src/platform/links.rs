//! `zack://` links: from a browser, another app, a notification or a second launch.
use crate::model::{CrmKind, RecordId};
use crate::state::crm::CrmAct;
use crate::state::{Act, Screen, State, ToastAct};
use crate::sync::canonical_origin;
use reqwest::Url;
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
    /// A contact, a company or a deal.
    Record(CrmKind, String),
    /// The address of a server, for the sign-in screen. `None`: the link has none that Zack can use.
    Connect(Option<String>),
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
            ("connect", false) => Self::Connect(address(url)),
            ("inbox", false) => Self::Go(Screen::Inbox),
            ("my", false) => Self::Go(Screen::My),
            ("issues", false) => Self::Go(Screen::Issues),
            ("projects", false) => Self::Go(Screen::Projects),
            ("views", false) => Self::Go(Screen::Views),
            ("wiki", false) => Self::Go(Screen::Wiki),
            ("access", false) => Self::Go(Screen::Access),
            ("time", false) => Self::Go(Screen::Time),
            ("agents", false) => Self::Go(Screen::Agents),
            ("customers", false) => Self::Go(Screen::Customers),
            ("contact", true) => Self::Record(CrmKind::Contact, id()?),
            ("company", true) => Self::Record(CrmKind::Company, id()?),
            ("deal", true) => Self::Record(CrmKind::Deal, id()?),
            ("settings", false) => Self::Go(Screen::Settings),
            _ => Self::Front,
        })
    }
}

/// The server in `zack://connect?url=…`: what the address field takes, and an origin alone. The field
/// drops a path in silence, but a link that has more than an origin is not what it looks like.
fn address(link: &str) -> Option<String> {
    let link = Url::parse(link.trim()).ok()?;
    let mut all = link.query_pairs().filter(|(name, _)| name == "url");
    let (text, second) = (all.next()?.1, all.next());
    let host = text.split_once("://").map_or(&*text, |(_, host)| host);
    let host = host.strip_suffix('/').unwrap_or(host);
    let more = ['/', '\\', '?', '#', '@'];
    let plain = !host.contains(more) && !text.contains(char::is_whitespace);
    if second.is_some() || link.fragment().is_some() || !plain {
        return None;
    }
    // No name of a host is longer than 253. The rest is the scheme and the port.
    canonical_origin(&text).ok().filter(|o| o.len() <= 267)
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
/// Goes there once the workspace is known, and says so if that is later. An open dialog closes and
/// keeps its text. Only a choice between two versions has to be made first.
pub fn follow(s: &mut State, link: Link, token: Option<&str>, tx: &mut Tx) {
    front(s, token);
    if let Link::Connect(origin) = link {
        // A link that waits for the workspace goes on waiting.
        let none = || Some(t!("links.this_link_has_no_server").into());
        let line = origin.map_or_else(none, |origin| s.fill_server(origin));
        if let Some(line) = line {
            s.warn(line, ToastAct::None);
            s.arm(tx);
        }
        return;
    }
    if link == Link::Front {
        return;
    }
    s.shell.link = Some(link);
    go(s, true, tx);
    let later = match &s.shell.link {
        None => return,
        Some(_) if s.deciding() => t!("links.the_link_opens_once_you_2"),
        Some(_) if s.welcome.is_some() => t!("links.the_link_opens_once_you"),
        // The disk did not take what is typed, and that was said.
        Some(_) if s.holding() => return,
        Some(_) if s.offline => t!("links.the_link_opens_once_zack"),
        Some(_) => return,
    };
    s.say(later, ToastAct::None);
    s.arm(tx);
}

/// Follows a link that waited. True if the screen changed.
pub(crate) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    go(s, false, tx)
}
/// `now`: somebody opens the link at this moment. One that comes later interrupts nobody who types.
fn go(s: &mut State, now: bool, tx: &mut Tx) -> bool {
    // Behind the sign-in is no workspace yet, or one that nobody sees.
    if s.welcome.is_some() || s.live.is_some() && s.db.who.is_empty() {
        return false;
    }
    if s.deciding() || s.holding() && !now {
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
        Link::Front | Link::Connect(_) => return false,
        Link::Go(_) => ("", true),
        Link::Issue(id) => (t!("links.this_issue_is_not_in"), s.db.issue(id).is_some()),
        Link::Ask(id) => (
            t!("links.this_question_is_no_longer"),
            s.db.inbox.iter().any(|a| a.id == *id),
        ),
        Link::Project(id) => (
            t!("links.this_project_is_not_in"),
            s.db.project(id).is_some(),
        ),
        Link::Page(id) => (t!("links.this_page_is_not_in"), s.db.page(id).is_some()),
        Link::Record(kind, id) => (
            t!("crm_app.it_is_gone"),
            s.db.record_name(&RecordId::new(*kind, id)).is_some(),
        ),
    };
    if !here {
        s.warn(missing, ToastAct::None);
        s.arm(tx);
        return true;
    }
    if !s.lay_all() {
        s.shell.link = Some(link);
        s.arm(tx);
        return true;
    }
    let acts = match link {
        Link::Front | Link::Connect(_) => vec![],
        Link::Go(to) => vec![Act::Go(to)],
        Link::Issue(id) => vec![Act::Open(id)],
        Link::Ask(id) => vec![Act::Go(Screen::Inbox), Act::Item(id)],
        Link::Project(id) => vec![Act::OpenProject(id)],
        Link::Page(id) => vec![Act::OpenPage(id)],
        Link::Record(kind, id) => vec![Act::Crm(CrmAct::Open(RecordId::new(kind, id)))],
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
    use crate::signin::Step;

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
    fn old_and_new_keys_open_the_same_issue() {
        let mut s = State::mock();
        let i = s.db.issue_mut("Z-42").unwrap();
        i.key = Some("BETA-1".into());
        i.aliases = vec!["ALPHA-1".into(), "BETA-1".into()];
        for key in ["ALPHA-1", "BETA-1", "Z-42", "ZCK-42"] {
            opened(&mut s, &format!("zack://issue/{key}"), &mut Tx::default());
            assert_eq!(s.open.as_deref(), Some("Z-42"));
            s.query.text = key.into();
            assert!(
                s.results()
                    .into_iter()
                    .flatten()
                    .any(|i| i.number == "BETA-1")
            );
        }
    }
    #[test]
    fn a_link_waits_for_the_workspace() {
        let mut s = State::mock();
        let who = std::mem::replace(&mut s.db.who, vec![].into());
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
    /// Every dialog, every way to navigate: the place opens, and the text is back with its dialog.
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
                let left = s.unsent().map(|u| u.words()).unwrap_or_default();
                assert_eq!(left.trim_end_matches(" is"), what, "{way}");
                assert!(s.shell.link.is_none(), "{open:?} {way}");
                assert_eq!(s.open.is_some(), way == "link", "{open:?} {way}");
                assert_eq!(s.screen == Screen::Wiki, way == "menu", "{open:?} {way}");
                // Nothing opened, or the same dialog once more: it is still there.
                let stays = ["front", "missing"].contains(&way)
                    || (way, what) == ("new", "new issue")
                    || (way, what) == ("project", "new project")
                    || (way, what) == ("connect", "");
                let now = format!("{:?}", s.ov);
                assert_eq!(now == before, stays, "{open:?} {way}: {now}");
                s.run(Act::CloseOverlay, &mut tx);
                s.run(open.clone(), &mut tx);
                assert_eq!(format!("{:?}", s.ov), before, "{open:?} {way}");
                let fields = [&s.draft.title, &s.draft.desc, &s.question, &s.server];
                let back = fields.iter().any(|e| e.text.eq_ignore_ascii_case("mine"));
                assert!(back && s.holding(), "{open:?} {way}");
            }
        }
        // A menu of the dialog is part of it.
        let (mut s, mut tx) = (State::mock(), Tx::default());
        s.run(Act::New("Mine".into()), &mut tx);
        s.run(Act::DraftMenu(crate::state::Prop::Who), &mut tx);
        opened(&mut s, "zack://wiki", &mut tx);
        assert!(s.ov.is_none() && s.screen == Screen::Wiki);
        s.run(Act::New(String::new()), &mut tx);
        assert!(matches!(s.ov, Some(Overlay::NewIssue)) && s.draft.title.text == "Mine");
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

    /// Percent-encoded as a page writes it.
    fn connect(address: &str) -> String {
        let query = url_query(address);
        format!("zack://connect?{query}")
    }
    fn url_query(address: &str) -> String {
        let mut url = Url::parse("zack://connect").unwrap();
        url.query_pairs_mut().append_pair("url", address);
        url.query().unwrap().to_string()
    }
    /// Nobody is signed in, and a link comes.
    fn linked(address: &str) -> (State, Tx) {
        let (mut s, mut tx) = (State::welcome(None, None), Tx::default());
        opened(&mut s, &connect(address), &mut tx);
        (s, tx)
    }
    fn line(s: &State) -> Option<&str> {
        s.toast.as_ref().map(|t| t.text.as_str())
    }
    fn step(s: &State) -> &Step {
        &s.welcome.as_ref().unwrap().step
    }

    #[test]
    fn a_connect_link_names_a_server_and_nothing_more() {
        let of = |url: &str| match Link::parse(url) {
            Some(Link::Connect(origin)) => origin,
            other => panic!("{url}: {other:?}"),
        };
        for (address, origin) in [
            ("https://zack.example", "https://zack.example"),
            ("https://zack.example/", "https://zack.example"),
            ("https://ZACK.example:8443", "https://zack.example:8443"),
            ("zack.example", "https://zack.example"),
            ("http://127.0.0.1:8080", "http://127.0.0.1:8080"),
            // A letter that only looks like another one shows.
            ("https://z\u{430}ck.example", "https://xn--zck-6cd.example"),
        ] {
            assert_eq!(of(&connect(address)).as_deref(), Some(origin), "{address}");
        }
        let long = format!("https://{}example", "a.".repeat(140));
        for address in [
            // What the field refuses.
            "http://zack.example",
            "ftp://zack.example",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https://",
            "",
            // More than an origin.
            "https://sam:secret@zack.example",
            "https://sam@zack.example",
            "https://@zack.example",
            "https://zack.example/team",
            "https://zack.example//",
            "https://zack.example\\team",
            "https:/zack.example",
            "https://zack.example?a=b",
            "https://zack.example/?",
            "https://zack.example#team",
            "https://zack.example/#",
            "https://zack.\nexample",
            " https://zack.example",
            &long,
        ] {
            assert_eq!(of(&connect(address)), None, "{address}");
        }
        for link in [
            "zack://connect",
            "zack://connect?server=https%3A%2F%2Fzack.example",
            "zack://connect?url=https%3A%2F%2Fzack.example&url=https%3A%2F%2Fother.example",
            "zack://connect?url=https://zack.example/#team",
        ] {
            assert_eq!(of(link), None, "{link}");
        }
        // Browsers and macOS may write a slash after the name.
        let slash = "ZACK://connect/?url=https%3A%2F%2Fzack.example";
        assert_eq!(of(slash).as_deref(), Some("https://zack.example"));
    }
    #[test]
    fn a_connect_link_fills_the_address_and_waits() {
        fn known() -> State {
            State::welcome(Some("https://old.example".into()), None)
        }
        fn ended() -> State {
            State::welcome(None, Some("The sign-in has ended.".into()))
        }
        fn dialog() -> State {
            let mut s = known();
            s.run(Act::Connect, &mut Tx::default());
            s
        }
        for start in [
            || State::welcome(None, None),
            known,
            ended,
            dialog,
            State::demo,
        ] {
            let (mut s, mut tx) = (start(), Tx::default());
            opened(&mut s, &connect("https://zack.example"), &mut tx);
            assert_eq!(s.server.text, "https://zack.example");
            assert!(s.welcome.as_ref().unwrap().ask && s.ov.is_none());
            assert_eq!(step(&s), &Step::Ready, "nobody pressed Sign in");
            assert_eq!(line(&s), None);
        }
        // A link that is no address changes nothing, says so and repeats none of it.
        let (s, _) = linked("https://sam:secret@zack.example");
        assert!(s.server.text.is_empty());
        let why = "This link has no server address that Zack can use";
        assert_eq!(line(&s), Some(why));
    }
    #[test]
    fn a_connect_link_changes_nothing_for_somebody_who_is_signed_in() {
        let (mut s, mut tx) = (State::mock(), Tx::default());
        let login = crate::sync::Login {
            origin: "http://127.0.0.1:1".into(),
            token: "t".into(),
            key: None,
            profile: None,
        };
        s.live = Some(crate::sync::start(login, None, || {}).unwrap());
        s.run(Act::New("Mine".into()), &mut tx);
        let before = format!("{:?}", (&s.ov, s.screen, &s.server.text));
        opened(&mut s, &connect("https://zack.example"), &mut tx);
        assert!(s.welcome.is_none());
        assert_eq!(format!("{:?}", (&s.ov, s.screen, &s.server.text)), before);
        assert_eq!(line(&s), Some("This Zack belongs to http://127.0.0.1:1"));
    }
    /// Typed, or put there by the first link: somebody may be reading it.
    #[test]
    fn a_connect_link_leaves_the_address_that_is_there() {
        let typed = || {
            let mut s = State::welcome(None, None);
            s.server = rune::TextEdit::new("mine.example");
            s
        };
        let failed = || {
            let mut s = linked("https://mine.example").0;
            s.welcome.as_mut().unwrap().step = Step::Failed("The code expired.".into());
            s
        };
        for start in [typed, || linked("https://mine.example").0, failed] {
            let (mut s, mut tx) = (start(), Tx::default());
            let before = (s.server.text.clone(), format!("{:?}", step(&s)));
            opened(&mut s, &connect("https://zack.example"), &mut tx);
            assert_eq!((s.server.text.clone(), format!("{:?}", step(&s))), before);
            assert!(line(&s).unwrap().starts_with("There is an address already"));
        }
    }
    /// The sample has no disk, so a link that left it would throw the text away.
    #[test]
    fn a_connect_link_leaves_a_draft_in_the_sample() {
        let (mut s, mut tx) = (State::demo(), Tx::default());
        s.run(Act::New("Mine".into()), &mut tx);
        opened(&mut s, &connect("https://zack.example"), &mut tx);
        assert!(s.welcome.is_none() && s.server.text.is_empty());
        assert_eq!(
            (s.draft.title.text.as_str(), s.ov.is_some()),
            ("Mine", true)
        );
        let why = "Your new issue is not sent, so the link changed nothing";
        assert_eq!(line(&s), Some(why));
        s.run(Act::CloseOverlay, &mut tx);
        opened(&mut s, &connect("https://zack.example"), &mut tx);
        assert!(s.welcome.is_none(), "closed, but still not sent");
    }
    /// Nor a change of an issue or a contact that is not saved yet.
    #[test]
    fn a_connect_link_leaves_a_changed_field_in_the_sample() {
        use crate::state::{crm::CrmAct, crm_record::Do};
        type Change = fn(&mut State, &mut Tx);
        let changes: [Change; 2] = [
            |s, tx| {
                s.run(Act::Open("Z-58".into()), tx);
                s.desc_edit = rune::TextEdit::new("Mine");
            },
            |s, tx| {
                let first = crate::model::CrmKind::Contact;
                let first = crate::model::RecordId::new(first, &*s.db.contacts[0].id);
                s.run(Act::Crm(CrmAct::Open(first.clone())), tx);
                let name = Do::Edit(first, "role".into());
                s.run(Act::Crm(CrmAct::Record(name)), tx);
                s.crm.record.text = rune::TextEdit::new("Mine");
            },
        ];
        for change in changes {
            let (mut s, mut tx) = (State::demo(), Tx::default());
            change(&mut s, &mut tx);
            opened(&mut s, &connect("https://zack.example"), &mut tx);
            assert!(s.welcome.is_none());
            let why = "Your change is not sent, so the link changed nothing";
            assert_eq!(line(&s), Some(why));
        }
    }
    #[test]
    fn a_connect_link_does_not_disturb_a_sign_in() {
        let approve = Step::Approve {
            link: "https://mine.example/connect/K7Q4".into(),
            code: "K7Q4".into(),
        };
        for now in [Step::Asking, approve, Step::Agents(vec![], None)] {
            let (mut s, mut tx) = (State::welcome(None, None), Tx::default());
            s.welcome.as_mut().unwrap().step = now.clone();
            opened(&mut s, &connect("https://zack.example"), &mut tx);
            assert_eq!((step(&s), s.server.text.as_str()), (&now, ""));
            assert!(line(&s).unwrap().starts_with("Zack is already signing in"));
        }
    }
    /// Whoever empties the field does not want that server, also not after a try that failed.
    #[test]
    fn an_emptied_field_forgets_the_linked_server() {
        let (mut s, mut tx) = linked("https://zack.example");
        let w = s.welcome.as_mut().unwrap();
        w.step = Step::Failed("The sign-in was declined.".into());
        w.origin = w.linked.clone();
        assert_eq!(s.origin(), "https://zack.example");
        s.server = rune::TextEdit::new("");
        assert_eq!(s.origin(), "");
        s.run(Act::SignIn, &mut tx);
        assert!(matches!(step(&s), Step::Failed(why) if why.starts_with("Type the address")));
        assert!(
            s.welcome.unwrap().linked.is_some(),
            "the next try knows it too"
        );
    }
    #[test]
    fn a_connect_link_lets_another_one_wait() {
        let (mut s, mut tx) = (State::welcome(None, None), Tx::default());
        opened(&mut s, "zack://issue/Z-42", &mut tx);
        opened(&mut s, &connect("https://zack.example"), &mut tx);
        assert_eq!(s.shell.link, Some(Link::Issue("Z-42".into())));
    }
    /// A link comes from anywhere, so nobody signs in to a host they could not read to its end.
    #[test]
    fn the_whole_host_can_be_read_before_the_sign_in() {
        use rune::{Env, Runtime};
        let long = format!(
            "zack.example.com.{}evil.example",
            "very-long-name.".repeat(14)
        );
        assert!(long.len() > 230 && long.len() <= 253);
        for host in ["zack.example.com", &long] {
            // The smallest window, and the same at the largest zoom.
            for (size, failed) in [
                ((960.0, 600.0), false),
                ((640.0, 400.0), false),
                ((960.0, 600.0), true),
            ] {
                let (mut s, _) = linked(&format!("https://{host}"));
                if failed {
                    let why = "The server refused this sign-in.";
                    s.welcome.as_mut().unwrap().step = Step::Failed(why.into());
                }
                s.freeze();
                let mut rt = Runtime::new(s, crate::views::view, size, Env::new(true, 1.0));
                let has = |rt: &Runtime<State>| {
                    let all = rt.elements();
                    let text = |t: &str| t.contains(&format!("only if {host} is"));
                    let e = all.iter().find(|e| e.text.as_deref().is_some_and(text));
                    e.map(|e| (e.rect, e.truncate, e.text.clone().unwrap()))
                };
                for n in 0..3 {
                    rt.frame(f64::from(n));
                }
                let ([x, y, w, h], cut, text) = has(&rt).expect("the host");
                let high =
                    rune::text::measure(&text, &[], crate::views::widgets::CONTEXT, Some(w)).1;
                let what = format!("{size:?}: {:?} {high}", [x, y, w, h]);
                assert!(!cut && h >= high - 1.0, "{what}");
                assert!(
                    x >= 0.0 && x + w <= size.0 && y >= 0.0 && y + h <= size.1,
                    "{what}"
                );
                let all = rt.elements();
                let button = all.iter().find(|e| e.key.as_deref() == Some("sign-in"));
                let button = button.unwrap().rect;
                assert!(y + h <= button[1], "{what}: {button:?}");
                // A host of 200 letters fills the zoomed window on its own.
                let fits = button[1] + button[3] <= size.1;
                assert!(
                    fits || size.0 < 960.0 && host.len() > 200,
                    "{what}: {button:?}"
                );
                // Another address in the field, and the sentence about the link goes.
                rt.update(|s, _| s.server = rune::TextEdit::new("https://mine.example"));
                rt.frame(4.0);
                assert!(has(&rt).is_none());
            }
        }
    }
}
