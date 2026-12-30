//! Named still states for `--scene`, which no released app has. Each one is reached through the same actions a person would use.
use crate::document::edit::Spot;
use crate::document::{Block, Kind};
use crate::model::{
    self, AgentState, Ask, AskKind, Clock, Closed, Contact, CrmKind, Db, Does, Filter, Heard, Opt,
    RecordId, St, Suggested,
};
use crate::now::{Life, Lives};
use crate::papers::Paper;
use crate::signin::{Agent, Step};
use crate::state::adding::{Add, Item, Stage};
use crate::state::contacts::ContactAct;
use crate::state::crm::CrmAct;
use crate::state::crm_lists::Do as List;
use crate::state::lists::{Aim, By, Do, Group};
use crate::state::settings::{Do as Set, LeStack, Page};
use crate::state::time::bring::{Tried, Whose};
use crate::state::time::{Doubt, Spot as Cell, TimeAct};
use crate::state::voice::{Fetching, Field, Now, Place, Voice};
use crate::state::*;
use crate::theme::{Accent, Theme};
use chrono::{TimeDelta, TimeZone, Utc};
use rune::TextEdit;
use serde_json::json;
use zack_i18n::{own, own_answer};
use zack_proto::{
    LockState, Presence,
    card::{Base, suggestion},
    now::{Doing, Verb},
    parts::Part,
    phrase,
    runner::Halted,
    screen::TurnState,
};

mod crm_bring;
pub mod map;

fn at(s: &mut State, acts: impl IntoIterator<Item = Act>) {
    // Like ZACK_LANGUAGE: the same scene in the other look.
    if std::env::var("ZACK_THEME").is_ok_and(|t| t == "light") && s.t.theme != Theme::Light {
        s.apply(Act::Theme(Theme::Light));
    }
    for a in acts {
        s.apply(a);
    }
    s.pointer = false;
    s.freeze();
}
/// A record beside the list, with what somebody did there.
fn record(
    s: &mut State,
    on: impl Fn(&State) -> RecordId,
    acts: impl IntoIterator<Item = crm_record::Do>,
) {
    let on = on(s);
    at(s, [Act::Go(Screen::Customers), Act::Crm(CrmAct::Open(on))]);
    at(s, acts.into_iter().map(Act::from));
}
fn a_company(s: &State) -> RecordId {
    RecordId::new(CrmKind::Company, &*s.db.companies[13].id)
}
/// Somebody with a deal, a company and a history.
fn a_person(s: &State) -> RecordId {
    let all = s.db.contacts.iter().filter(|c| c.project.is_empty());
    let one = all.max_by_key(|c| (s.db.notes_of(&c.id).len(), !c.phone.is_empty()));
    RecordId::new(CrmKind::Contact, one.map_or("", |c| &c.id))
}
fn a_new_person(s: &State) -> RecordId {
    let mut all = s.db.contacts.iter();
    let one = all.find(|c| !c.companies.is_empty() && s.db.notes_of(&c.id).is_empty());
    RecordId::new(CrmKind::Contact, one.map_or("", |c| &c.id))
}
const SAMPLE_LINE: &str = "Hotel Lindenhof, Clara Voss, clara@lindenhof.example";
/// The one with the longest history among the first rows, so that its row is in sight.
fn in_sight(s: &State) -> RecordId {
    let deck = s.crm_deck();
    let rows = deck.groups.first().into_iter().flat_map(|g| &g.1);
    let rows = rows
        .take(6)
        .filter_map(|n| s.db.customer_at(deck.id(&s.db, *n)?));
    let one = rows.max_by_key(|c| (s.timeline(c).len(), c.people.len()));
    one.map_or(RecordId::new(CrmKind::Deal, ""), |c| c.main())
}
fn at_agents(s: &mut State) {
    at(s, [Act::Go(Screen::Agents)]);
}
fn issues(s: &mut State) {
    at(s, [Act::Go(Screen::Issues)]);
}
fn customers(s: &mut State, board: bool) {
    at(s, [Act::Go(Screen::Customers), Act::Board(board)]);
}
fn palette(s: &mut State, q: &str) {
    issues(s);
    at(s, [Act::Palette]);
    s.query = TextEdit::new(q);
    s.palette_typed();
}
/// An agent that works in a thread of T3 Code.
fn threads(s: &mut State) {
    s.db.agents[0].t3 = Some(zack_proto::T3 {
        environment: zack_proto::Id::nil(),
        thread: "thread:one".into(),
        label: s.db.agents[0].machine.clone(),
    });
    at(s, [Act::Go(Screen::Agents)]);
}
/// The open handoff, with nothing over it. The launch film cuts between these.
fn theme(s: &mut State, t: Theme) {
    at(s, [Act::Go(Screen::Inbox), Act::Theme(t)]);
}
fn light(s: &mut State, scene: impl FnOnce(&mut State)) {
    at(s, [Act::Theme(Theme::Light)]);
    scene(s);
}
fn pick_two(s: &mut State) {
    card(s, "i4", |_, a| {
        a.pick = zack_proto::pick::Pick::new(Some(2), Some(3), 4);
        a.opts.iter_mut().skip(1).for_each(|o| o.on = false);
    });
}
fn theme_popover(s: &mut State, t: Theme) {
    theme(s, t);
    at(s, [Act::ThemePicker]);
}
fn look(s: &mut State, id: &str) {
    theme_popover(s, Theme::Dark);
    at(s, [Act::Look(id.into())]);
}
fn settings(s: &mut State, page: Page) {
    s.settings.lestack = LeStack::Off;
    s.settings.asked = true;
    at(
        s,
        [Act::Go(Screen::Settings), Act::Settings(Set::Show(page))],
    );
}
fn lestack(s: &mut State, t: Theme) {
    theme(s, t);
    s.settings.lestack = LeStack::Off;
}
fn accent(s: &mut State, a: Accent) {
    at(s, [Act::Go(Screen::Inbox), Act::Accent(a)]);
}
/// Somebody else answers the handoff while a reply to it is being written.
fn interrupted(s: &mut State, t: Theme) {
    theme(s, t);
    let mut reply = TextEdit::new("Keep the old webhook until Friday");
    reply.focused = true;
    s.reply.insert("i1".into(), reply);
    let before = s.before_news();
    let mut db = s.db.clone();
    db.inbox.retain(|a| a.id != "i1");
    s.replace_db(db);
    s.after_news(before, false);
}
fn agent_here(s: &mut State) {
    at(s, [Act::Go(Screen::Issues)]);
    s.agents_here = vec![crate::signin::Visitor {
        name: "web-1".into(),
        profile: String::new(),
    }];
}
/// The dialog for documents with these in it.
fn adding(s: &mut State, items: Vec<(&str, Stage)>) {
    at(s, [Act::Go(Screen::Wiki), Act::Adding(Add::Open(None))]);
    let item = |(id, (name, stage)): (usize, (&str, Stage))| Item {
        id: id as u64,
        page: zack_proto::Id::from_u128(id as u128),
        name: name.into(),
        stage,
        stop: Default::default(),
    };
    s.adding.items = items.into_iter().enumerate().map(item).collect();
}
fn paper(name: &str, title: &str, bytes: Option<usize>, md: &str) -> Stage {
    Stage::Ready(Box::new(Paper {
        name: name.into(),
        title: title.into(),
        md: md.into(),
        bytes: bytes.map(|n| vec![0; n]),
        ..Default::default()
    }))
}
/// Somebody is speaking into this field.
fn speaks(s: &mut State, into: Field) {
    s.speech.now = Now::Listening {
        into,
        level: 0.7,
        secs: 8,
        held: None,
        end: std::sync::mpsc::channel().0,
    };
}
/// The computers that reach each other, for what agents do at their screens.
fn computers(s: &mut State) {
    let some = [
        ("studio", "macOS", true, false, false, "no"),
        ("web-2", "Linux", true, false, false, "done"),
        ("laptop", "Windows", false, false, false, "no"),
        ("build", "Linux", true, true, false, "done"),
        ("old-server", "Linux", false, false, false, "asked"),
        ("lost-laptop", "macOS", false, false, true, "asked"),
    ];
    let all = some.iter().zip(1..).map(|(c, n)| {
        let (name, system, online, closed, removed, stop) = c;
        let (id, key) = (format!("{n:032x}"), format!("{n:064x}"));
        let signed = json!({"by": key, "at": 0, "reaches": n == 1, "signature": ""});
        json!({
            "id": id, "key": key, "name": name, "system": system, "root": *name == "web-2",
            "closed": closed, "online": online, "removed": removed, "stop": stop, "asked": 0,
            "signed": signed, "agents_allowed": *name == "studio",
        })
    });
    let all = serde_json::from_value(all.collect()).expect("computers");
    s.computers = Some(all);
    access(s, AccessTab::List, Theme::Dark);
}
fn access(s: &mut State, tab: AccessTab, t: Theme) {
    at(s, [Act::Theme(t), Act::AccessTab(tab)]);
}
/// Every state that a computer can have, one after the other, and a service that lost its sign-in.
fn access_states(s: &mut State) {
    use zack_proto::access::{Stands, What};
    let all = s.allowed.as_mut().expect("the sample");
    let one = all.things[1].clone();
    let service = all.things.iter_mut().find(|t| t.kind == What::Service);
    service.expect("a service").state = Stands::SignIn;
    let some = [
        ("web-2", Stands::Closing),
        ("build", Stands::Closed),
        ("lost-laptop", Stands::Leaving),
    ];
    for (n, (name, state)) in some.into_iter().enumerate() {
        let mut thing = one.clone();
        thing.id = zack_proto::Id::from_u128(150 + n as u128);
        (thing.name, thing.at, thing.state) = (name.into(), Some(name.into()), state);
        thing.removable = state != Stands::Leaving;
        thing.ways[0].id = thing.id;
        thing.ways.truncate(1);
        thing.ways[0].ends = false;
        thing.ways[0].ending = true;
        if state != Stands::Closing {
            thing.ways.clear();
        }
        all.things.insert(3 + n, thing);
    }
    access(s, AccessTab::List, Theme::Dark);
}
/// An agent at a screen: `on` one of the computers, or this one.
fn screen(s: &mut State, here: &str, turns: &[(&str, &str)]) {
    computers(s);
    s.freeze();
    s.screens.here = Some(here.into());
    let until = Utc.with_ymd_and_hms(2026, 7, 16, 14, 30, 0).unwrap();
    let all = s.computers.iter_mut().flatten();
    for c in all.filter(|c| c.name == here || turns.iter().any(|(on, _)| *on == c.name)) {
        let turn = turns.iter().zip(1..).find(|((on, _), _)| *on == c.name);
        let turn = turn.map(|((_, state), n)| {
            json!({
                "id": format!("{n:032x}"), "from": "studio", "agent": "Claude Code", "state": state, "until": until,
                "job": "Open the invoice from the printer shop in the mail program and save it under Taxes 2026",
            })
        });
        c.agents_allowed = turn.is_some();
        c.screen = serde_json::from_value(json!({"on": true, "turn": turn})).expect("screen");
    }
}
/// What was said on an issue before somebody else went on with it.
fn conversation(s: &mut State, t: Theme) {
    issues(s);
    at(s, [Act::Theme(t), Act::Open("Z-42".into()), Act::Talk]);
    let step = |n: u32, by: &str, kind: &str, text: &str| json!({"n":n,"by":by,"kind":kind,"text":text,"failed":n == 4});
    let steps = [
        step(
            1,
            "Mara",
            "person",
            "Refuse webhooks without a valid signature. Keep the old address until Friday.",
        ),
        step(
            2,
            "Claude",
            "agent",
            "The check goes into the receiver, before anything is stored. I write the test first.",
        ),
        step(
            3,
            "Claude",
            "files",
            "src/webhooks/verify.ts\ntests/verify.test.ts",
        ),
        step(
            4,
            "Claude",
            "command",
            "$ bun test verify\n✓ takes a valid signature\n✗ refuses an old one\n1 pass, 1 fail",
        ),
        step(41, "Mara", "person", "Five minutes are enough."),
        step(
            42,
            "Codex",
            "agent",
            "Taken over. Signatures older than five minutes are refused now, all 14 checks pass.",
        ),
    ];
    let talk = json!({"note":"","steps":steps,"total":42,"keys":1,"left_out":"5-40"});
    s.talk = serde_json::from_value(talk).ok();
    s.scene_scroll = Some("conversation");
}
/// One question alone in the Inbox.
fn card(s: &mut State, id: &str, f: impl FnOnce(&mut Db, &mut Ask)) {
    let mut db = s.db.clone();
    db.inbox.retain(|a| a.id == id);
    let mut a = db.inbox.remove(0);
    f(&mut db, &mut a);
    db.inbox.push(a);
    s.replace_db(db);
    at(s, [Act::Go(Screen::Inbox), Act::Item(id.into())]);
}
/// Before and after differ in the last characters only.
fn price(_: &mut Db, a: &mut Ask) {
    let now = json!({"id": "x", "number": 42, "title": "Approve payment EUR 1000"});
    let input = json!({"id": "x", "expected": "1", "patch": {"title": "Approve payment EUR 1999"}});
    let card = suggestion("issue.update", &input, Some(&now), Base::Same, &[]);
    suggests(a, "Change “Approve payment EUR 1000”?", card);
}
/// The only line that changes is the last one, below the edge.
fn read_on(_: &mut Db, a: &mut Ask) {
    let text = |end: &str| format!("{}Total {end}", "Reference\n".repeat(36));
    let now = json!({"id": "x", "number": 42, "title": "Payments", "body": text("1000")});
    let input = json!({"id": "x", "expected": "1", "patch": {"body": text("1999")}});
    let card = suggestion("issue.update", &input, Some(&now), Base::Same, &[]);
    suggests(a, "Change “Payments”?", card);
}
/// One paragraph of a long page changes, one goes and one is new.
fn difference(_: &mut Db, a: &mut Ask) {
    let rule = |n: usize| format!("Rule {n}: every payment has one owner and one receipt.");
    let old: Vec<String> = (1..=24).map(rule).collect();
    let mut new = old.clone();
    new[4] = "Rule 5: every payment has two owners and one receipt.".into();
    new.remove(11);
    new.push("Rule 25: a refund names the payment it belongs to.".into());
    let text = |lines: &[String]| lines.join("\n\n");
    let now = json!({"id": "x", "number": 42, "title": "Payments", "body": text(&old)});
    let input = json!({"id": "x", "expected": "1", "patch": {"body": text(&new)}});
    let card = suggestion("issue.update", &input, Some(&now), Base::Same, &[]);
    suggests(a, "Change “Payments”?", card);
}
fn mention(_: &mut Db, a: &mut Ask) {
    a.kind = AskKind::Mention;
    a.q = "@Leo which of the two limits holds for refunds?".into();
    a.cx = "The page says 500, the code says 1000. I left the code as it is.".into();
    a.opts.clear();
}
fn report(_: &mut Db, a: &mut Ask) {
    a.kind = AskKind::Report(zack_proto::FeedbackKind::Bug);
    a.q = "The board jumps to the top when I drop a card.".into();
    a.cx = "It happens in a project with more than 40 issues.\n\nApp 1.1.0, macOS aarch64\nServer 1.1.0\n2026-12-30 12:03:11 UTC  issue.update  stale_revision\n2026-12-30 12:02:23 UTC  issue.comment  ok".into();
    a.issue.clear();
    a.opts.clear();
}
fn reported(_: &mut Db, a: &mut Ask) {
    a.kind = AskKind::Reported;
    a.q = "Fixed. The board stays where it is after the next update.".into();
    let wrote = "The board jumps to the top when I drop a card.";
    a.cx = t!("feedback.you_wrote", text = wrote);
    a.issue.clear();
    a.opts.clear();
}
/// The dialog for a word about Zack. An address in the text is taken out in front of the person.
fn feedback(s: &mut State, t: Theme) {
    theme(s, t);
    at(s, [crate::state::feedback::Do::Open.into()]);
    s.feedback.text = TextEdit::new(
        "The board jumps to the top when I drop a card. Write to mira@example.com for a film of it.",
    );
}
fn branches(s: &mut State, t: Theme) {
    s.db.page_mut("regions").unwrap().parent = Some("import".into());
    s.db.sort_pages();
    at(
        s,
        [
            Act::Theme(t),
            Act::OpenPage("payments".into()),
            Act::OpenPage("import".into()),
        ],
    );
}

/// Some words of a page are selected, and the bar stands above them.
fn selected(s: &mut State, t: Theme) {
    at(s, [Act::Theme(t), Act::OpenPage("payments".into())]);
    let long = |b: &&Block| b.kind == Kind::Text && b.text.is_ascii() && b.text.len() > 40;
    let Some(id) = s.wiki.ed.doc.blocks.iter().find(long).map(|b| b.id) else {
        return;
    };
    let spot = Spot::from(id);
    if let Some(f) = s.wiki.ed.field(spot) {
        f.set_selection(4, 24);
        f.focused = true;
    }
    s.wiki.ed.focus = Some(spot);
}
/// A session that a person opened stopped at the limit of its account.
fn limit(_: &mut Db, a: &mut Ask) {
    let q = "Codex on Mac mini reached its usage limit until 14:20.";
    a.q = own(q).into_owned();
    a.cx.clear();
    let options = ["Go on at 14:20", "Give it to codex-hetzner", "Leave it"];
    for (opt, text) in a.opts.iter_mut().zip(options) {
        (opt.label, opt.note) = (own_answer(q, text).into_owned(), String::new());
    }
}
/// What sync makes of work an agent has finished.
fn finished(db: &mut Db, a: &mut Ask) {
    let issue = db.issue_mut(&a.issue);
    if let Some(stand) = issue.and_then(|i| i.stand.as_mut()) {
        stand.done = "Every webhook is checked for its signature and its age".into();
        stand.next.clear();
    }
    a.kind = AskKind::Review;
    a.q = "Verify webhooks".into();
    for gone in [&mut a.cx, &mut a.to, &mut a.key, &mut a.collection] {
        gone.clear();
    }
    a.keys.clear();
    a.opts.truncate(1);
    a.opts[0].label = "Accept".into();
    a.opts[0].note = format!("Closes {}", a.issue);
    let fact = |name, value: &str, more: &str| (name, value.into(), more.into());
    a.facts = vec![
        fact(
            "Proof",
            "All 14 checks pass, also with a signature that is too old.",
            "Only the agent says so, citing a comment by Codex: All green",
        ),
        fact("Where", "branch webhooks", ""),
        fact(
            "Pull request",
            "#7, open",
            "https://github.com/acme/shop/pull/7",
        ),
    ];
}
fn suggests(a: &mut Ask, q: &str, card: zack_proto::card::Card) {
    let x = Suggested::new(card, "/approve/x".into());
    a.kind = AskKind::Proposal;
    a.issue = "Z-42".into();
    a.q = q.into();
    a.opts = x.options();
    a.suggested = Some(x);
}
/// What Claude Code asks in its own window, as `zack hook` sends it.
fn window_command(_: &mut Db, a: &mut Ask) {
    window(
        a,
        "May it run this command?",
        ["Deny", "Allow once", "Ask in the window from now on"],
    );
    a.cx = "cargo test --workspace --locked\ndescription: Run all tests\ntimeout: 10 min".into();
}
fn window_plan(_: &mut Db, a: &mut Ask) {
    window(a, "Is this plan good?", ["Go ahead", "Keep planning", ""]);
    a.cx = "1. Read the signature check of the webhooks\n2. Refuse one that is older than five minutes\n3. Test it with a clock that is off by an hour".into();
}
fn window(a: &mut Ask, q: &str, answers: [&str; 3]) {
    let answers = answers.into_iter().filter(|label| !label.is_empty());
    a.kind = AskKind::Single;
    a.q = own(q).into_owned();
    let answers = answers.map(|label| Opt::new(&own_answer(q, label), Does::Answer));
    a.opts = answers.collect();
}
/// A picture and a film came with the question, and one more picture goes along with the answer.
fn card_files(s: &mut State) {
    let shot = uuid::Uuid::from_u128(1);
    card(s, "i2", |_, a| {
        let file = |id, name: &str, mime: &str, size| model::Hung {
            id: uuid::Uuid::from_u128(id),
            name: name.into(),
            mime: mime.into(),
            size,
            by: a.from.clone(),
        };
        a.files = vec![
            file(1, "settings.png", "image/png", 214_000),
            file(2, "walkthrough.mp4", "video/mp4", 8_400_000),
        ];
    });
    let picture = include_bytes!("../assets/icon/dmg.png");
    s.sample_picture(shot, picture.to_vec());
    s.sample_held("i2", "wanted.png");
}
/// An agent of this person that said nothing for six minutes.
fn quiet(s: &mut State) {
    let now = chrono::Utc::now();
    let mut db = s.db.clone();
    db.clock = Clock(Some((now, std::time::Instant::now())));
    let me = db.me.clone();
    let at_work = |a: &&mut model::Agent| a.state == AgentState::Working && !a.on.is_empty();
    let Some(a) = db.agents.iter_mut().find(at_work) else {
        return;
    };
    a.heard = Some(now - chrono::Duration::minutes(6));
    a.session = Some("sample".into());
    let (who, on) = (a.id.clone(), a.on.clone());
    db.who
        .iter_mut()
        .filter(|w| w.id == who)
        .for_each(|w| w.boss.clone_from(&me));
    s.replace_db(db);
    at(s, [Act::Go(Screen::Issues), Act::Open(on)]);
}
/// A question of an agent that a colleague answers, on its issue and nowhere else.
fn elsewhere(s: &mut State) {
    let mut db = s.db.clone();
    let me = db.me.clone();
    let other = db.who.iter().find(|w| w.human && w.id != me);
    let Some(other) = other.map(|w| w.id.clone()) else {
        return;
    };
    let one = db.inbox.iter().position(|a| a.kind == AskKind::Single);
    let Some(mut a) = one.map(|n| db.inbox.remove(n)) else {
        return;
    };
    a.asked = other;
    let on = a.issue.clone();
    db.elsewhere.push(a);
    s.replace_db(db);
    at(s, [Act::Go(Screen::Issues), Act::Open(on)]);
}
/// Two agents, a key and a scope with names that fit on no line.
fn long_names(db: &mut Db, a: &mut Ask) {
    let names = [&mut a.from, &mut a.to];
    for (who, end) in names.into_iter().zip(["one", "two"]) {
        let name = format!("deliveries-international-communications-{end}");
        let mut agent = db.agents[0].clone();
        agent.id.clone_from(&name);
        db.agents.push(agent);
        *who = name;
    }
    a.q = format!("Hand Stripe webhooks to {}?", a.to);
    a.key = "STRIPE_RESTRICTED_KEY_FOR_INTERNATIONAL_DELIVERIES_1".into();
    a.collection = "Live, webhooks and charges, read only, for international deliveries".into();
    a.opts[0].note = format!("{} starts now", a.to);
    a.opts[2].label = format!("Keep it with {}", a.from);
}
fn long_answers(_: &mut Db, a: &mut Ask) {
    a.q = "Which addresses may the deploy call?".into();
    for (n, o) in a.opts.iter_mut().enumerate() {
        o.label = format!(
            "https://{}example.com/{n}",
            "deliveries.international.".repeat(3)
        );
        o.note = "Read only, until the first release is out".into();
        o.on = n < 2;
    }
}
fn projects(s: &mut State, t: PTab) {
    at(s, [Act::Go(Screen::Projects), Act::ProjectTab(t)]);
}

/// The first screen, without a workspace behind it.
fn welcome(s: &mut State, step: Step) {
    let t = s.t.clone();
    *s = State::welcome(Some("https://zack.example".into()), None);
    s.t = t;
    if let Some(w) = &mut s.welcome {
        w.step = step;
    }
    s.freeze();
}
fn approve() -> Step {
    Step::Approve {
        link: "https://zack.example/connect/K7Q4-M2XD".into(),
        code: "K7Q4-M2XD".into(),
    }
}
fn agents(note: Option<&str>) -> Step {
    let agent = |name: &str, text: &str| Agent {
        name: name.into(),
        text: text.into(),
        ok: true,
    };
    let found = vec![
        agent("Claude Code", "connected"),
        agent("Codex", "connected"),
        agent("Cursor", "already connected"),
        agent("OpenCode", "connected"),
    ];
    Step::Agents(found, note.map(String::from))
}
fn contacts(s: &mut State, acts: impl IntoIterator<Item = CrmAct>) {
    let project = Act::OpenProject("checkout".into());
    at(s, [project, Act::Contact(ContactAct::Tab(true))]);
    at(s, acts.into_iter().map(Act::Crm));
}
fn lena() -> CrmAct {
    CrmAct::Open(RecordId::new(CrmKind::Contact, "lena"))
}
/// All issues, arranged like this.
fn lists(s: &mut State, t: Theme, acts: impl IntoIterator<Item = Act>) {
    at(s, [Act::Theme(t), Act::Go(Screen::Issues)]);
    at(s, acts);
}
fn lanes(s: &mut State, t: Theme) {
    let acts = [Act::Board(true), Do::Lanes(By::Project).into()];
    lists(s, t, acts);
    at(s, [Do::Hide(Group::Status(St::Backlog)).into()]);
}
/// Work for customers among the other issues: a firm, a person with a firm and a person alone.
fn for_customers(s: &mut State, acts: impl IntoIterator<Item = Act>) {
    issues(s);
    let alone = s.db.contacts.iter().find(|c| c.companies.is_empty());
    let with = s.db.contacts.iter().find(|c| !c.companies.is_empty());
    let person = |c: &Contact| RecordId::new(CrmKind::Contact, &*c.id);
    let (alone, with) = (alone.map(|c| person(c)), with.map(|c| person(c)));
    let firm = |n: usize| Some(RecordId::new(CrmKind::Company, &*s.db.companies[n].id));
    for (id, whose) in [
        ("Z-42", firm(5)),
        ("Z-38", firm(12)),
        ("Z-45", firm(3)),
        ("Z-44", with),
        ("Z-58", firm(8)),
        ("Z-50", alone),
        ("Z-48", firm(21)),
    ] {
        let about = whose.map_or(vec![], |r| s.db.as_customer(&r));
        if let Some(i) = s.db.issue_mut(id) {
            i.about = about;
        }
    }
    at(s, acts);
}
fn view_form(s: &mut State, t: Theme) {
    lists(s, t, []);
    let prio = Filter::HIGH.into();
    let st = Filter::ACTIVE.into();
    let filter = Filter {
        prio,
        st,
        ..Filter::default()
    };
    at(s, [Act::SetFilter(filter.into()), Do::Form(None).into()]);
}

/// The open issue with two files under it.
fn files(s: &mut State) {
    use crate::sync::files::Source;
    let (wide, high) = (640, 400);
    let mut rgba = vec![];
    for y in 0..high {
        for x in 0..wide {
            let line = (y / 40) % 2 == 0 && x > 60 && x < 580;
            let c = if line {
                [96, 108, 180, 255]
            } else {
                [236, 238, 244, 255]
            };
            rgba.extend(c);
        }
    }
    issues(s);
    at(s, [Act::Open("Z-40".into())]);
    if let Some(p) = rune::ClipboardImage::from_rgba(wide, high, &rgba) {
        let new = vec![
            ("checkout.png".to_string(), Source::Bytes(p.png().into())),
            ("measured.csv".to_string(), Source::Bytes(b"a,b"[..].into())),
        ];
        at(s, [Act::Files(crate::state::files::Do::Add(new, false))]);
    }
}
/// The open issue, and three things that happened to it.
fn history(s: &mut State) {
    use zack_proto::{Change, Event, Id, Ref, Seq};
    issues(s);
    at(s, [Act::Open("Z-40".into())]);
    let of = |id| Ref::Object {
        kind: "issue".into(),
        id,
    };
    let issue = Id::from_u128(40);
    let known = |n: u128| {
        let id = Id::from_u128(n).to_string();
        Some(crate::model::Remote {
            id,
            rev: "0".into(),
        })
    };
    let mut db = s.db.clone();
    if let Some(i) = db.issue_mut("Z-40") {
        i.remote = known(40);
    }
    if let Some(w) = db.who.row(|w| w.id == "mara") {
        w.remote = known(7);
    }
    s.db = db;
    let new = [
        ("title", json!("Second")),
        ("priority", json!("high")),
        ("due_on", json!("2027-01-08")),
    ];
    let events = new
        .into_iter()
        .enumerate()
        .filter_map(|(n, (field, after))| {
            Some(Event {
                id: Id::from_u128(n as u128 + 1),
                seq: Seq::new(9 - n as i64).ok()?,
                at: chrono::DateTime::from_timestamp(1_798_300_000 - n as i64 * 40_000, 0)?,
                actor: Id::from_u128(7),
                op: "issue.update".into(),
                subjects: vec![of(issue)],
                changes: vec![Change {
                    subject: of(issue),
                    field: field.into(),
                    before: None,
                    after: Some(after),
                }],
                undoable: true,
                inverse_of: None,
            })
        });
    s.past.of = known(40);
    s.past.events = events.collect();
}
fn scaled(s: &mut State, scale: plan::Scale) {
    projects(s, PTab::Roadmap);
    let open = plan::Do::Unfold("checkout".into());
    at(s, [open.into(), plan::Do::Scale(scale).into()]);
}
fn pad(s: &mut State) {
    use rune::Phase;
    issues(s);
    at(s, [Act::Open("Z-40".into()), pad::Do::Open.into()]);
    s.pad.stroke(Phase::Down, [200., 500.]);
    for n in 0..80 {
        let x = n as f32;
        s.pad
            .stroke(Phase::Move, [200. + x * 9., 400. + (x / 7.).sin() * 120.]);
    }
}
fn import(s: &mut State) {
    let mut text =
        "\"List Name\",\"Title\",\"Due Date\",\"Repeat\",\"Status\",\"taskId\"\n".to_string();
    for (n, line) in [
        "Home,Water the plants,2027-01-02T11:00:00+0000,FREQ=WEEKLY,0",
        "Home,Call the printer about the letterheads,2027-01-04T11:00:00+0000,,0",
        "Work,Read the offer again,,,0",
        "Work,Book the train,,,2",
    ]
    .into_iter()
    .enumerate()
    {
        text += &format!("{line},{n}\n");
    }
    issues(s);
    if let Ok(found) = import::read(&text, |_| false) {
        s.ov = Some(Overlay::Import(found.into()));
    }
    s.freeze();
}

/// `n` sessions of the person's agents, each at an issue of the sample as long as there are some.
fn lives(s: &mut State, n: usize) {
    use Presence::*;
    let doing = |verb, object: &str| {
        let object = (!object.is_empty()).then(|| object.into());
        Some(Doing { verb, object })
    };
    let kinds = [
        (
            Working,
            doing(Verb::Edit, "crates/checkout/src/webhooks.rs"),
            8,
        ),
        (WaitingForHuman, doing(Verb::Zack, ""), 40),
        (Working, doing(Verb::Run, "cargo test"), 47),
        (Working, doing(Verb::Run, "docker compose up"), 372),
        (Working, doing(Verb::Search, ""), 2),
        (Idle, doing(Verb::Read, "README.md"), 5400),
        (Working, None, 12),
        (HandingOff, None, 61),
    ];
    // An agent stays on its own issue, so the team, the list and the table show the same.
    let mut on: Vec<String> = s.db.agents.iter().map(|a| a.on.clone()).collect();
    let open = s.db.issues.iter().filter(|i| !i.draft && i.st != St::Done);
    let free = open.map(|i| i.id.clone()).filter(|id| !on.contains(id));
    let free: Vec<String> = free.collect();
    on.extend(free);
    let at = Utc::now();
    let all = (0..n).map(|n| {
        let agent = s.db.agents[n % s.db.agents.len()].id.clone();
        let (state, doing, ago) = kinds[n % kinds.len()].clone();
        Life {
            session: match n < s.db.agents.len() {
                true => agent.clone(),
                false => format!("session-{n}"),
            },
            agent,
            issue: on.get(n).filter(|id| !id.is_empty()).cloned(),
            state,
            doing,
            sign: Some(at - TimeDelta::seconds(ago)),
        }
    });
    let all: Vec<Life> = all.collect();
    // What the workspace says about them is the same.
    for a in s.db.agents.iter_mut() {
        let life = all.iter().find(|life| life.session == a.id);
        a.state = life.map_or(AgentState::Idle, |life| life.state.into());
    }
    s.lives = Lives::new(all, at);
}
fn board(s: &mut State, t: Theme, n: usize) {
    at(
        s,
        [Act::Theme(t), Act::Go(Screen::Issues), Act::Board(true)],
    );
    lives(s, n);
}
fn list(s: &mut State, t: Theme, n: usize) {
    at(
        s,
        [Act::Theme(t), Act::Go(Screen::Issues), Act::Board(false)],
    );
    lives(s, n);
}
fn wall(s: &mut State, t: Theme, n: usize) {
    at(s, [Act::Theme(t), Act::Go(Screen::Issues), Act::Wall]);
    lives(s, n);
}
/// Every name that a line can have, longer than its place.
fn long_lives(s: &mut State) {
    lives(s, 6);
    for p in &mut s.db.projects {
        p.name = format!("{} for international deliveries and communications", p.name);
    }
    for i in &mut s.db.issues {
        let i = std::sync::Arc::make_mut(i);
        i.title = format!(
            "{}, also for every country that joined after the first release",
            i.title
        );
    }
    let file = format!("{}.rs", "a_very_long_name_of_a_file_".repeat(2));
    s.lives.each(|life| {
        life.doing = Some(Doing {
            verb: Verb::Edit,
            object: Some(file.clone()),
        });
    });
}

fn heard(s: &mut State, all: bool) {
    use zack_proto::{SourceKind as Kind, SourceOf as Of};
    at(s, [Act::OpenProject("checkout".into())]);
    let said = [
        (
            Of::Slack,
            Kind::Message,
            "4m",
            "Mara",
            "The new payment page is live for ten percent of visitors",
        ),
        (Of::Slack, Kind::File, "4m", "Mara", "Checkout, final.pdf"),
        (Of::Slack, Kind::Huddle, "3h", "", "Huddle notes: refunds"),
        (
            Of::Mail,
            Kind::Mail,
            "1d",
            "Lena Hofmann",
            "Which cards can our customers pay with from January on?",
        ),
        (
            Of::Recording,
            Kind::Call,
            "2d",
            "Jonas",
            "Call with the bank about the second signature",
        ),
        (Of::Google, Kind::Page, "5d", "Mara", "Prices 2027"),
        (
            Of::Slack,
            Kind::Message,
            "6d",
            "Jonas",
            "Safari still asks twice for the address",
        ),
    ];
    let lines = said.iter().enumerate().map(|(n, x)| Heard {
        id: n.to_string(),
        source: x.0,
        kind: x.1,
        at: x.2.into(),
        author: x.3.into(),
        title: x.4.into(),
        link: Some("https://example.com/said".into()),
    });
    let lines = lines.collect();
    let project = s.db.project("checkout").map(|p| Said::new(p, lines));
    s.heard = project;
    let said = plan::Do::Below("checkout".into(), plan::Below::Said).into();
    at(s, [said, Act::AllHeard(all)]);
}

fn github(s: &mut State, theme: Theme) {
    let mut db = s.db.clone();
    if let Some(issue) = db.issue_mut("Z-42") {
        issue.pulls.push(zack_proto::PrLink {
            issue: None,
            repo_id: "1".into(),
            number: 318,
            draft: true,
            state: zack_proto::PrLinkState::Open,
            head_sha: "abc".into(),
            url: "https://github.com/acme/shop/pull/318".into(),
            checks: Some("passed".into()),
            review: Some("changes_requested".into()),
        });
    }
    s.replace_db(db);
    at(
        s,
        [
            Act::Theme(theme),
            Act::Go(Screen::Issues),
            Act::Open("Z-42".into()),
        ],
    );
}

fn time(s: &mut State, acts: impl IntoIterator<Item = TimeAct>) {
    let acts = acts.into_iter().map(Act::Time);
    at(s, [Act::Go(Screen::Time)].into_iter().chain(acts));
}
/// The timer of this person runs since that many hours.
fn runs(s: &mut State, hours: i64) {
    at(s, [Act::Time(TimeAct::Toggle(Some("Z-42".into())))]);
    let id = s.running().map(|w| w.id.clone()).unwrap_or_default();
    if let Some(w) = s.db.work_mut(&id) {
        w.start -= chrono::Duration::minutes(hours * 60 + 12);
    }
}
/// What another program exports: a project nobody has here, a person nobody knows, a broken line.
const REPORT: &str = "Project,Description,User,Billable,Start Date,Start Time,End Date,End Time
Checkout,Call about Z-42,Leo,Yes,14/12/2026,09:00,14/12/2026,10:30
Online shop of the previous agency,Review,Mara,No,15/12/2026,11:00,15/12/2026,12:00
Checkout,,Somebody Else,No,15/12/2026,11:00,15/12/2026,12:00
Checkout,,Leo,No,,,,
";
/// Everybody of that report is somebody here, or nobody.
fn assigned() -> [TimeAct; 3] {
    [
        TimeAct::Assign(0, Whose::Is("leo".into())),
        TimeAct::Assign(1, Whose::Is("mara".into())),
        TimeAct::Assign(2, Whose::Out),
    ]
}
/// Two weeks that wait, one that came back, and an hour that came too late.
fn weeks(s: &mut State) {
    let mut db = s.db.clone();
    let monday = phrase::monday(s.today());
    let week = |who: &str, state, note: &str| Closed {
        id: format!("week-{who}"),
        who: Some(who.into()),
        from: Some(monday),
        until: monday + chrono::Days::new(6),
        state,
        note: note.into(),
    };
    db.closed = vec![
        week("mara", LockState::HandedIn, ""),
        week("aylin", LockState::HandedIn, ""),
        week(
            "leo",
            LockState::Returned,
            "Wednesday is missing, and the call with Acme is billable",
        ),
    ]
    .into();
    let late = db
        .work
        .iter()
        .find(|w| w.who == "mara")
        .map(|w| w.id.clone());
    let all: Vec<String> = db.work.iter().map(|w| w.id.clone()).collect();
    for id in all {
        let Some(w) = db.work_mut(&id) else { continue };
        w.locked = matches!(&*w.who, "mara" | "aylin");
        w.late = Some(&id) == late.as_ref();
    }
    s.db = db;
}
/// Many entries, on things with long names and with short ones.
fn many(s: &mut State, count: usize) {
    let long = "Reconcile international settlement reports with the ledger of the previous year";
    let names = [long, "Q", "Verify everything once more"];
    let mut db = s.db.clone();
    for (n, i) in (0_usize..).zip(["Z-42", "Z-45", "Z-53"]) {
        if let Some(i) = db.issue_mut(i) {
            i.title = names[n].into();
        }
    }
    if let Some(p) = db.projects.row(|p| p.id == "checkout") {
        p.name = "Checkout for Germany, Austria and Switzerland with invoices".into();
    }
    let whole: Vec<_> = db.work.iter().cloned().collect();
    let here = |n: usize| &whole[n % whole.len()];
    let more = (0..count).map(|n| {
        let mut w = (**here(n)).clone();
        w.id = format!("many-{n}");
        w.note = long.repeat(1 + n % 3);
        if n % 2 == 0 {
            w.day = s.today();
            (w.issue, w.project) = (String::new(), db.projects[n % 4].id.clone());
        }
        std::sync::Arc::new(w)
    });
    let more: Vec<_> = more.collect();
    db.work.extend(more);
    s.replace_db(db);
}

type Scene = (&'static str, fn(&mut State));

pub static SCENES: &[Scene] = &[
    ("inbox-dark", |s| at(s, [Act::Go(Screen::Inbox)])),
    ("inbox-order", |s| {
        at(s, [Act::Go(Screen::Inbox), Act::InboxMenu])
    }),
    ("inbox-limit", |s| card(s, "i2", limit)),
    ("inbox-released", |s| at(s, [Act::Choose("i1".into(), 0)])),
    ("inbox-interrupted-dark", |s| interrupted(s, Theme::Dark)),
    ("inbox-interrupted-light", |s| interrupted(s, Theme::Light)),
    ("card-price", |s| card(s, "i2", price)),
    ("card-handoff", |s| card(s, "i1", long_names)),
    ("card-read-on", |s| card(s, "i2", read_on)),
    ("card-difference-dark", |s| card(s, "i2", difference)),
    ("card-difference-light", |s| {
        card(s, "i2", difference);
        at(s, [Act::Theme(Theme::Light)]);
    }),
    ("card-mention-dark", |s| card(s, "i2", mention)),
    ("card-mention-light", |s| {
        card(s, "i2", mention);
        at(s, [Act::Theme(Theme::Light)]);
    }),
    ("card-report-dark", |s| card(s, "i2", report)),
    ("card-report-light", |s| light(s, |s| card(s, "i2", report))),
    ("card-reported-dark", |s| card(s, "i2", reported)),
    ("card-reported-light", |s| {
        light(s, |s| card(s, "i2", reported))
    }),
    ("feedback-dark", |s| feedback(s, Theme::Dark)),
    ("feedback-light", |s| feedback(s, Theme::Light)),
    ("feedback-black", |s| feedback(s, Theme::Black)),
    ("feedback-glass", |s| feedback(s, Theme::Glass)),
    ("card-refused", |s| {
        card(s, "i2", read_on);
        s.warn(REST, ToastAct::None);
    }),
    ("card-answers", |s| card(s, "i4", long_answers)),
    ("card-finished", |s| card(s, "i1", finished)),
    ("card-pick-two", pick_two),
    ("card-pick-two-light", |s| light(s, pick_two)),
    ("card-files", card_files),
    ("card-files-light", |s| light(s, card_files)),
    ("card-window-command-light", |s| {
        light(s, |s| card(s, "i2", window_command))
    }),
    ("card-window-plan-light", |s| {
        light(s, |s| card(s, "i2", window_plan))
    }),
    ("issue-quiet-light", |s| light(s, quiet)),
    ("card-window-command", |s| card(s, "i2", window_command)),
    ("card-window-plan", |s| card(s, "i2", window_plan)),
    ("card-refused-always", |s| {
        s.reply
            .insert("i2".into(), TextEdit::new("Never on a Friday"));
        at(s, [Act::Go(Screen::Inbox), Act::Item("i2".into())]);
        at(s, [Act::Reply("i2".into())]);
    }),
    ("house-always", |s| {
        at(s, [Act::Always("Never on a Friday".into())])
    }),
    ("issue-quiet", quiet),
    ("issue-elsewhere-light", |s| light(s, elsewhere)),
    ("issue-elsewhere", elsewhere),
    ("issues-dark", issues),
    ("github-light", |s| github(s, Theme::Light)),
    ("github-dark", |s| github(s, Theme::Dark)),
    ("issues-cursor-dark", |s| {
        issues(s);
        s.cur = "Z-45".into();
        s.sel.extend(["Z-45".to_string(), "Z-53".to_string()]);
    }),
    ("conversation-dark", |s| conversation(s, Theme::Dark)),
    ("conversation-light", |s| conversation(s, Theme::Light)),
    ("board-dark", |s| {
        at(s, [Act::Go(Screen::Issues), Act::Board(true)])
    }),
    ("lists-groups", |s| {
        let acts = [Act::GroupBy(By::Project), Do::Lanes(By::Status).into()];
        lists(s, Theme::Dark, acts);
    }),
    ("lists-people-light", |s| {
        lists(s, Theme::Light, [Act::GroupBy(By::Who)]);
    }),
    ("lists-nested", |s| {
        let acts = [Act::GroupBy(By::Project), Do::Nest(true).into()];
        lists(s, Theme::Dark, acts);
    }),
    ("lists-filtered", |s| {
        let filter = Filter {
            st: Filter::ACTIVE.into(),
            prio: Filter::HIGH.into(),
            agent: Some(true),
            ..Filter::default()
        };
        lists(s, Theme::Dark, [Act::SetFilter(filter.into())]);
    }),
    ("lists-drag", |s| {
        lists(s, Theme::Dark, [Act::SortBy(By::Hand)]);
        let all = s.order();
        let (Some(a), Some(b)) = (all.first(), all.get(2)) else {
            return;
        };
        let to = s.db.issue(b).map(|i| s.group_of(i));
        s.lift = Some(a.clone());
        s.lists.aim = Some(Aim {
            to: to.into_iter().collect(),
            at: Some((b.clone(), true)),
        });
    }),
    ("lists-lanes", |s| lanes(s, Theme::Dark)),
    ("lists-lanes-light", |s| lanes(s, Theme::Light)),
    ("lists-view-form", |s| view_form(s, Theme::Dark)),
    ("lists-view-form-light", |s| view_form(s, Theme::Light)),
    ("customer-list", |s| for_customers(s, [])),
    ("customer-board", |s| for_customers(s, [Act::Board(true)])),
    ("customer-groups", |s| {
        for_customers(s, [Act::GroupBy(By::Customer)]);
    }),
    ("customer-chip", |s| {
        for_customers(s, [Act::Open("Z-58".into())])
    }),
    ("customer-property", |s| {
        let all = props::Do::Open(props::Kind::All, vec!["Z-58".into()]);
        for_customers(s, [Act::Open("Z-58".into()), Act::Props(all)]);
    }),
    ("customer-pick", |s| {
        let ask = props::Do::Open(props::Kind::Customer, vec!["Z-58".into()]);
        for_customers(s, [Act::Open("Z-58".into()), Act::Props(ask)]);
    }),
    ("customer-new", |s| {
        let ask = props::Do::Open(props::Kind::Customer, vec!["Z-58".into()]);
        for_customers(s, [Act::Open("Z-58".into()), Act::Props(ask)]);
        s.props.find = TextEdit::new("Tee");
    }),
    ("customer-filter", |s| for_customers(s, [Act::FilterBy(11)])),
    ("customer-filtered", |s| {
        let filter = Filter {
            customer: Some(true),
            ..Filter::default()
        };
        for_customers(s, [Act::SetFilter(filter.into())]);
    }),
    ("lists-views", |s| at(s, [Act::Go(Screen::Views)])),
    ("lists-views-light", |s| {
        at(s, [Act::Theme(Theme::Light), Act::Go(Screen::Views)]);
    }),
    ("palette-1", |s| palette(s, "")),
    ("palette-2", |s| palette(s, "str")),
    ("palette-3", |s| palette(s, "stripe")),
    ("peek-dark", |s| {
        issues(s);
        s.ov = Some(Overlay::Peek { id: "Z-42".into() });
    }),
    ("draft-kept", |s| {
        let words = "Invoice PDFs are empty in Safari";
        at(s, [Act::New(words.into()), Act::CloseOverlay]);
        at(s, [Act::New(String::new())]);
    }),
    ("theme-light", |s| theme(s, Theme::Light)),
    ("theme-obsidian", |s| theme(s, Theme::Dark)),
    ("theme-black", |s| theme(s, Theme::Black)),
    ("theme-glass", |s| theme(s, Theme::Glass)),
    ("theme-popover-glass", |s| theme_popover(s, Theme::Glass)),
    ("theme-popover-light", |s| theme_popover(s, Theme::Light)),
    ("look-evening", |s| look(s, "evening")),
    ("look-frost", |s| look(s, "frost")),
    ("accent-ember", |s| accent(s, Accent::Ember)),
    ("accent-cobalt", |s| accent(s, Accent::Cobalt)),
    ("accent-emerald", |s| accent(s, Accent::Emerald)),
    ("accent-indigo", |s| accent(s, Accent::Indigo)),
    ("wiki-branches-dark", |s| branches(s, Theme::Dark)),
    ("wiki-branches-light", |s| branches(s, Theme::Light)),
    ("wiki-selected-dark", |s| selected(s, Theme::Dark)),
    ("wiki-selected-light", |s| selected(s, Theme::Light)),
    ("wiki-payments", |s| {
        at(s, [Act::OpenPage("payments".into())])
    }),
    ("wiki-menu", |s| {
        let menu = crate::state::wiki::Do::Menu("payments".into());
        at(s, [Act::OpenPage("payments".into()), Act::Wiki(menu)]);
    }),
    ("wiki-facts", |s| {
        at(s, [Act::OpenPage("payments".into())]);
        s.scene_scroll = Some("facts");
    }),
    ("settings-you", |s| settings(s, Page::You)),
    ("settings-look", |s| settings(s, Page::Look)),
    ("settings-computer", |s| {
        settings(s, Page::Computer);
        at(s, [Act::Settings(Set::Report)]);
    }),
    ("settings-team", |s| {
        settings(s, Page::Team);
        at(s, [Act::Settings(Set::Part(Part::Cycles, false))]);
    }),
    ("settings-light", |s| {
        theme(s, Theme::Light);
        settings(s, Page::You);
    }),
    ("settings-team-light", |s| {
        theme(s, Theme::Light);
        settings(s, Page::Team);
    }),
    ("lestack-question", |s| lestack(s, Theme::Dark)),
    ("lestack-question-light", |s| lestack(s, Theme::Light)),
    ("agents-connect", at_agents),
    ("agents-limited", |s| {
        let at = chrono::Utc::now() + chrono::Duration::hours(2);
        let halted = [Halted::LimitedUntil(at), Halted::SignedOut];
        for (agent, halted) in s.db.agents.iter_mut().zip(halted) {
            agent.halted = Some(halted);
        }
        at_agents(s);
    }),
    ("agents-connected", |s| {
        at(s, [Act::Go(Screen::Agents), Act::CopyPrompt]);
        s.connect_studio();
    }),
    ("agents-t3", threads),
    ("agents-t3-light", |s| {
        theme(s, Theme::Light);
        threads(s);
    }),
    ("access-dark", |s| access(s, AccessTab::List, Theme::Dark)),
    ("access-light", |s| access(s, AccessTab::List, Theme::Light)),
    ("access-states", access_states),
    ("access-new", |s| {
        s.allowed = Some(Default::default());
        s.db.leases = vec![].into();
        access(s, AccessTab::List, Theme::Dark);
    }),
    ("access-map-dark", |s| {
        access(s, AccessTab::Map, Theme::Dark)
    }),
    ("access-map-light", |s| {
        access(s, AccessTab::Map, Theme::Light);
    }),
    ("screen-asks", |s| screen(s, "studio", &[("web-2", "asks")])),
    ("screen-asks-light", |s| {
        screen(s, "studio", &[("web-2", "asks")]);
        s.apply(Act::Theme(Theme::Light));
    }),
    ("screen-acts", |s| {
        screen(s, "web-2", &[("web-2", "acts")]);
        s.apply(Act::Go(Screen::Inbox));
    }),
    ("screen-acts-light", |s| {
        screen(s, "web-2", &[("web-2", "acts")]);
        s.apply(Act::Theme(Theme::Light));
        s.apply(Act::Go(Screen::Inbox));
    }),
    // Two at once, and one that was told to stop.
    ("screen-two", |s| {
        screen(s, "studio", &[("web-2", "looks"), ("build", "acts")]);
        let all = s.computers.iter_mut().flatten();
        let turns = all.filter_map(|c| c.screen.turn.as_mut());
        turns.for_each(|turn| turn.stopping = turn.state == TurnState::Acts);
    }),
    ("screen-off", |s| {
        screen(s, "studio", &[]);
        let me = s.computers.iter_mut().flatten().next().expect("one");
        me.screen = Default::default();
    }),
    ("projects-overview", |s| projects(s, PTab::Overview)),
    ("project-heard", |s| heard(s, false)),
    ("project-heard-light", |s| {
        theme(s, Theme::Light);
        heard(s, true);
    }),
    ("projects-roadmap", |s| projects(s, PTab::Roadmap)),
    ("projects-archive", |s| {
        let issue = s.db.issues.iter().find(|i| !i.draft);
        let issue = issue.map(|i| i.id.clone()).unwrap_or_default();
        let project = s.db.projects[1].id.clone();
        at(s, [Act::Archive(issue), Act::ArchiveProject(project)]);
        projects(s, PTab::Archive);
    }),
    ("timeline-years", |s| scaled(s, plan::Scale::Years)),
    ("timeline-weeks", |s| scaled(s, plan::Scale::Weeks)),
    ("timeline-days", |s| scaled(s, plan::Scale::Days)),
    ("project-page", |s| {
        at(s, [Act::OpenProject("checkout".into())])
    }),
    ("project-milestone", |s| {
        at(s, [plan::Do::NewMilestone("checkout".into()).into()]);
        s.plan.text = TextEdit::new("Beta friday");
    }),
    ("issue-assign", |s| {
        issues(s);
        let who = Act::PropMenu(crate::state::Prop::Who, vec!["Z-42".into()]);
        at(s, [Act::Open("Z-42".into()), who]);
    }),
    ("issue-properties", |s| {
        issues(s);
        let all = props::Do::Open(props::Kind::All, vec!["Z-40".into()]);
        at(s, [Act::Open("Z-40".into()), Act::Props(all)]);
    }),
    ("issue-sub", |s| {
        issues(s);
        let sub = props::Do::Adding("Z-40".into());
        at(s, [Act::Open("Z-40".into()), Act::Props(sub)]);
    }),
    ("issue-files", files),
    ("issue-files-light", |s| {
        files(s);
        at(s, [Act::Theme(Theme::Light)]);
    }),
    ("project-page-light", |s| {
        let light = Act::Theme(Theme::Light);
        at(s, [light, Act::OpenProject("checkout".into())]);
    }),
    ("timeline-weeks-light", |s| {
        scaled(s, plan::Scale::Weeks);
        at(s, [Act::Theme(Theme::Light)]);
    }),
    ("issue-properties-light", |s| {
        issues(s);
        let all = props::Do::Open(props::Kind::All, vec!["Z-40".into()]);
        let light = Act::Theme(Theme::Light);
        at(s, [light, Act::Open("Z-40".into()), Act::Props(all)]);
    }),
    ("issue-history", history),
    ("issue-draw", pad),
    ("capture", |s| {
        issues(s);
        at(s, [Act::Capture]);
        s.draft.title = TextEdit::new("Call the printer tomorrow");
    }),
    ("new-from-template", |s| {
        issues(s);
        let keep = templates::Do::SaveIssue("Z-40".into());
        at(s, [Act::Template(keep), Act::New(String::new())]);
        let first = s.templates(templates::Of::Issue);
        let key = first.first().map(|p| p.key().to_string());
        let using = |key| Act::Template(templates::Do::Use(templates::Of::Issue, key));
        at(s, key.map(using));
    }),
    ("import-ticktick", import),
    ("vault-dark", |s| at(s, [Act::OpenVault])),
    ("map-0-dark", |s| map::show(s, map::company(0), Theme::Dark)),
    ("map-0-light", |s| {
        map::show(s, map::company(0), Theme::Light)
    }),
    ("map-3-dark", |s| map::show(s, map::company(3), Theme::Dark)),
    ("map-3-light", |s| {
        map::show(s, map::company(3), Theme::Light)
    }),
    ("map-12-dark", |s| {
        map::show(s, map::company(12), Theme::Dark)
    }),
    ("map-12-light", |s| {
        map::show(s, map::company(12), Theme::Light)
    }),
    ("map-60-dark", |s| {
        map::show(s, map::company(60), Theme::Dark)
    }),
    ("map-60-light", |s| {
        map::show(s, map::company(60), Theme::Light)
    }),
    ("map-200-dark", |s| {
        map::show(s, map::company(200), Theme::Dark)
    }),
    ("map-200-light", |s| {
        map::show(s, map::company(200), Theme::Light)
    }),
    ("map-long-12", |s| map::show(s, map::long(12), Theme::Dark)),
    ("map-long-60", |s| map::show(s, map::long(60), Theme::Dark)),
    ("map-glass", |s| {
        map::show(s, map::company(12), Theme::Glass)
    }),
    ("map-lit", |s| {
        map::show(s, map::company(60), Theme::Dark);
        let who = s.db.agents[0].id.clone();
        s.map.pin = Some(crate::map::Kind::Agents.of(&who));
    }),
    ("welcome-dark", |s| welcome(s, Step::Ready)),
    ("welcome-light", |s| {
        theme(s, Theme::Light);
        welcome(s, Step::Ready);
    }),
    ("welcome-address", |s| {
        *s = State::welcome(None, None);
        s.freeze();
    }),
    ("welcome-approve", |s| welcome(s, approve())),
    ("welcome-agents", |s| welcome(s, agents(None))),
    ("welcome-agents-switched", |s| {
        let note = t!("signin.your_agents_act_for_you", name = "Mara");
        welcome(s, agents(Some(&note)));
    }),
    ("welcome-failed", |s| {
        let why = "The code expired before it was approved.";
        welcome(s, Step::Failed(why.into()));
    }),
    ("agents-unknown", |s| {
        at(s, [Act::Go(Screen::Inbox)]);
        s.agents_open =
            Some("The agents on this computer may still belong to somebody else.".into());
    }),
    ("agent-here", agent_here),
    ("agent-here-light", |s| {
        at(s, [Act::Theme(Theme::Light)]);
        agent_here(s);
    }),
    ("welcome-sample", |s| {
        *s = State::demo();
        at(s, [Act::Go(Screen::Inbox)]);
    }),
    ("now-board-dark", |s| board(s, Theme::Dark, 6)),
    ("now-board-light", |s| board(s, Theme::Light, 6)),
    ("now-board-many", |s| board(s, Theme::Dark, 40)),
    ("now-board-long", |s| {
        board(s, Theme::Light, 6);
        long_lives(s);
    }),
    ("now-list-dark", |s| list(s, Theme::Dark, 6)),
    ("now-list-light", |s| list(s, Theme::Light, 6)),
    ("now-list-long", |s| {
        list(s, Theme::Dark, 6);
        long_lives(s);
    }),
    ("now-team-dark", |s| {
        list(s, Theme::Dark, 6);
        at(s, [Act::Team]);
    }),
    ("now-team-light", |s| {
        list(s, Theme::Light, 6);
        at(s, [Act::Team]);
    }),
    ("now-agents-dark", |s| {
        lives(s, 6);
        at(s, [Act::Theme(Theme::Dark), Act::Go(Screen::Agents)]);
    }),
    ("now-agents-light", |s| {
        lives(s, 6);
        at(s, [Act::Theme(Theme::Light), Act::Go(Screen::Agents)]);
    }),
    ("now-none-dark", |s| wall(s, Theme::Dark, 0)),
    ("now-none-light", |s| wall(s, Theme::Light, 0)),
    ("now-others-dark", |s| {
        wall(s, Theme::Dark, 0);
        s.db.agent_mut("claude-mara").unwrap().state = AgentState::Working;
    }),
    ("now-three-dark", |s| wall(s, Theme::Dark, 3)),
    ("now-three-light", |s| wall(s, Theme::Light, 3)),
    ("now-forty-dark", |s| wall(s, Theme::Dark, 40)),
    ("now-forty-light", |s| wall(s, Theme::Light, 40)),
    ("now-long-dark", |s| {
        wall(s, Theme::Dark, 6);
        long_lives(s);
    }),
    ("now-long-light", |s| {
        wall(s, Theme::Light, 6);
        long_lives(s);
    }),
    ("adding-empty", |s| adding(s, vec![])),
    ("adding-files", |s| {
        let table = paper("Prices 2027.docx", "Prices 2027", Some(48_200), "Text");
        let mut scan = paper("Contract.pdf", "Contract", Some(2_140_000), "");
        if let Stage::Ready(p) = &mut scan {
            p.pictures = (vec![1, 2, 3], 3);
        }
        let wrong = Stage::Failed(t!("voice.why_locked").into(), None);
        let items = vec![
            ("Prices 2027.docx", table),
            ("Contract.pdf", scan),
            ("Report.pdf", Stage::Reading),
            ("Salaries.xlsx", wrong),
        ];
        adding(s, items);
    }),
    ("adding-recording", |s| {
        let weekly = paper("Weekly.vtt", "Weekly", Some(21_000), "Text");
        let items = vec![
            ("Weekly.vtt", weekly),
            ("Kickoff.m4a", Stage::Waits("Kickoff.m4a".into())),
        ];
        adding(s, items);
    }),
    ("adding-models", |s| {
        let items = vec![("Kickoff.m4a", Stage::Waits("Kickoff.m4a".into()))];
        adding(s, items);
        s.speech.fetching = Some(Fetching {
            have: 212_000_000,
            all: 636_461_664,
            stop: Default::default(),
        });
    }),
    ("adding-hearing", |s| {
        let done = paper("Weekly.mp3", "Weekly", None, "Text");
        let items = vec![("Weekly.mp3", done), ("Kickoff.m4a", Stage::Hearing(0.43))];
        adding(s, items);
    }),
    ("speak-ask", |s| {
        let press = Act::Voice(Voice::Press(Place::Draft));
        at(s, [Act::New("Refunds".into()), press]);
    }),
    ("speak-draft", |s| {
        at(s, [Act::New("Refunds".into())]);
        speaks(s, Field::Details);
    }),
    ("speak-comment", |s| {
        at(s, [Act::Go(Screen::Issues), Act::Open("Z-42".into())]);
        speaks(s, Field::Comment("Z-42".into()));
    }),
    ("speak-reply", |s| {
        at(s, [Act::Go(Screen::Inbox)]);
        if let Some(id) = s.item.clone() {
            speaks(s, Field::Reply(id));
        }
    }),
    ("speak-writing", |s| {
        contacts(s, [lena()]);
        let row = s.open.clone().unwrap_or_default();
        s.speech.now = Now::Writing(Field::Comment(row));
    }),
    ("speak-page", |s| {
        at(s, [Act::OpenPage("payments".into())]);
        let first = s.wiki.ed.doc.blocks[0].id;
        speaks(s, Field::Page("payments".into(), first.into()));
    }),
    ("time-week", |s| time(s, [])),
    ("time-light", |s| {
        theme(s, Theme::Light);
        time(s, []);
    }),
    ("time-team", |s| time(s, [TimeAct::Team(true)])),
    ("time-team-light", |s| {
        theme(s, Theme::Light);
        time(s, [TimeAct::Team(true)]);
    }),
    ("time-filter", |s| {
        time(s, [TimeAct::Team(true), TimeAct::FilterMenu])
    }),
    ("time-export", |s| time(s, [TimeAct::ExportMenu])),
    ("time-empty", |s| time(s, [TimeAct::Turn(-3)])),
    ("time-team-empty", |s| {
        time(s, [TimeAct::Team(true), TimeAct::Turn(-3)])
    }),
    ("time-cell", |s| {
        let who = s.db.me.clone();
        let spot = Cell {
            who,
            project: "checkout".into(),
            issue: "Z-45".into(),
        };
        time(s, [TimeAct::Cell(spot, 1)]);
    }),
    ("time-fix", |s| time(s, [TimeAct::Fix("w10".into())])),
    ("time-more", |s| time(s, [TimeAct::More("w10".into())])),
    ("time-running", |s| {
        runs(s, 1);
        time(s, []);
    }),
    ("time-mini", |s| {
        runs(s, 1);
        time(s, []);
        at(s, [Act::Mini]);
    }),
    ("time-open", |s| {
        time(s, []);
        at(s, [Act::Open("Z-42".into())]);
    }),
    ("time-again", |s| time(s, [TimeAct::AgainMenu])),
    ("time-doubt", |s| {
        runs(s, 11);
        time(s, []);
        s.time.doubt = s.running().map(|w| Doubt {
            id: w.id.clone(),
            end: w.start + chrono::Duration::hours(8),
            slept: false,
            ahead: false,
        });
    }),
    ("time-ahead", |s| {
        at(s, [Act::Time(TimeAct::Toggle(Some("Z-42".into())))]);
        s.time.doubt = s.running().map(|w| Doubt {
            id: w.id.clone(),
            end: w.start,
            slept: false,
            ahead: true,
        });
        time(s, []);
        s.toast = None;
    }),
    ("time-slept", |s| {
        theme(s, Theme::Light);
        runs(s, 4);
        time(s, []);
        s.time.doubt = s.running().map(|w| Doubt {
            id: w.id.clone(),
            end: w.start + chrono::Duration::hours(1),
            slept: true,
            ahead: false,
        });
    }),
    ("time-import", |s| {
        time(s, []);
        let _ = s.read_table(REPORT);
    }),
    ("time-import-asks", |s| {
        time(s, []);
        let _ = s.read_table(&REPORT.replace("14/12", "03/12").replace("15/12", "04/12"));
        s.time.zone = rune::TextEdit::new("Europe/Berlin");
        time(s, [TimeAct::DayFirst(true)]);
    }),
    ("time-import-ready", |s| {
        time(s, []);
        let _ = s.read_table(REPORT);
        time(s, assigned());
        if let Some(b) = &mut s.time.brought {
            b.tried = Tried::Is([2, 1, 14, 3, 1]);
        }
    }),
    ("time-import-light", |s| {
        theme(s, Theme::Light);
        time(s, []);
        let _ = s.read_table(REPORT);
        time(s, assigned());
    }),
    ("time-handed-in", |s| {
        time(s, [TimeAct::HandIn]);
        s.toast = None;
    }),
    ("time-returned", |s| {
        weeks(s);
        time(s, []);
    }),
    ("time-returned-light", |s| {
        theme(s, Theme::Light);
        weeks(s);
        time(s, []);
    }),
    ("time-weeks", |s| {
        weeks(s);
        time(s, [TimeAct::Team(true)]);
    }),
    ("time-weeks-light", |s| {
        theme(s, Theme::Light);
        weeks(s);
        time(s, [TimeAct::Team(true)]);
    }),
    ("time-send-back", |s| {
        weeks(s);
        time(
            s,
            [TimeAct::Team(true), TimeAct::Why(Some("week-mara".into()))],
        );
    }),
    ("time-many", |s| {
        many(s, 200);
        time(s, []);
    }),
    ("time-team-many", |s| {
        many(s, 200);
        time(s, [TimeAct::Team(true)]);
    }),
    ("time-issue", |s| {
        runs(s, 1);
        issues(s);
        at(s, [Act::Open("Z-42".into())]);
    }),
    ("time-project", |s| {
        let worth = plan::Do::Below("checkout".into(), plan::Below::Worth);
        at(s, [Act::OpenProject("checkout".into()), worth.into()])
    }),
    ("project-documents", |s| {
        let project = s.db.projects[0].id.clone();
        for page in s.db.pages.iter_mut().take(3) {
            std::sync::Arc::make_mut(page).project = Some(project.clone());
        }
        let pages = plan::Do::Below(project, plan::Below::Pages);
        at(s, [Act::OpenProject("checkout".into()), pages.into()])
    }),
    ("crm-list", |s| customers(s, false)),
    ("crm-board", |s| customers(s, true)),
    ("crm-import", |s| at(s, [Act::Go(Screen::CrmImport)])),
    ("crm-bring-empty", |s| crm_bring::show(s, "empty")),
    ("crm-bring-settings", |s| crm_bring::show(s, "settings")),
    ("crm-bring-palette", |s| crm_bring::show(s, "palette")),
    ("crm-bring-first", |s| crm_bring::show(s, "first")),
    ("crm-bring-how", |s| crm_bring::show(s, "how")),
    ("crm-bring-earlier", |s| crm_bring::show(s, "earlier")),
    ("crm-bring-reading", |s| crm_bring::show(s, "reading")),
    ("crm-bring-ready", |s| crm_bring::show(s, "ready")),
    ("crm-bring-ready-files", |s| {
        crm_bring::show(s, "ready-files")
    }),
    ("crm-bring-ready-all", |s| crm_bring::show(s, "ready-all")),
    ("crm-bring-writing", |s| crm_bring::show(s, "writing")),
    ("crm-bring-elsewhere", |s| crm_bring::show(s, "elsewhere")),
    ("crm-bring-done", |s| crm_bring::show(s, "done")),
    ("crm-bring-stopped", |s| crm_bring::show(s, "stopped")),
    ("crm-bring-failed", |s| crm_bring::show(s, "failed")),
    ("crm-bring-undone", |s| crm_bring::show(s, "undone")),
    ("crm-bring-refused", |s| crm_bring::show(s, "refused")),
    ("crm-merge-find", |s| crm_bring::show(s, "find")),
    ("crm-merge-both", |s| crm_bring::show(s, "both")),
    ("crm-filter", |s| {
        customers(s, false);
        at(s, [Act::FilterMenu]);
    }),
    ("crm-more", |s| {
        customers(s, false);
        at(s, [Act::from(List::More)]);
    }),
    ("crm-stage", |s| {
        customers(s, false);
        let stage = s.db.pipelines[0].stages[1].id;
        at(s, [Act::from(List::Name(stage))]);
        if let Some((_, edit)) = &mut s.crm.lists.naming {
            edit.focused = true;
        }
    }),
    ("crm-record", |s| record(s, in_sight, [])),
    ("crm-record-company", |s| record(s, a_company, [])),
    ("crm-record-contact", |s| record(s, a_person, [])),
    // Nothing happened yet, as with most of what an import brings.
    ("crm-record-new", |s| record(s, a_new_person, [])),
    ("crm-record-person", |s| {
        record(s, in_sight, []);
        let who = s.record().and_then(|r| s.db.customer_at(&r.id));
        let who = who.and_then(|c| Some(c.people.first()?.id.clone()));
        at(s, who.map(|id| crm_record::Do::Who(id).into()));
    }),
    ("crm-record-then", |s| {
        let call = crm_record::Do::Write(crm_record::Write::Call);
        record(s, in_sight, [call]);
        s.comment = TextEdit::new(t!("crm_app.sample_call_prices"));
        s.crm.record.then = TextEdit::new(t!("contacts.send_the_offer_on_friday"));
        s.crm.record.then.focused = true;
    }),
    ("crm-record-lost", |s| {
        record(s, in_sight, []);
        let lost = s.db.pipelines[0].stages[4].id;
        let row = s.open.clone().unwrap_or_default();
        at(s, [List::Set("stage", vec![row], json!(lost)).into()]);
    }),
    ("crm-record-fields", |s| {
        let all = crm_record::Do::All(crm_record::Adding::Fact);
        record(s, in_sight, [all]);
    }),
    ("crm-record-plus", |s| {
        let on = in_sight(s);
        record(s, in_sight, [crm_record::Do::Plus(on)]);
    }),
    // The worst that a workspace can hold.
    ("crm-record-worst", |s| {
        let on = s.db.worst_customer();
        record(s, |_| on.clone(), []);
    }),
    ("crm-add", |s| {
        customers(s, false);
        at(s, [Act::Crm(CrmAct::Add)]);
        s.crm.lists.add = TextEdit::new(SAMPLE_LINE);
    }),
    ("crm-add-board", |s| {
        customers(s, true);
        at(s, [Act::Crm(CrmAct::Add)]);
        s.crm.lists.add = TextEdit::new(SAMPLE_LINE);
    }),
    ("crm-there", |s| {
        let name = s.db.contacts[3].name.clone();
        customers(s, false);
        s.crm.lists.add = TextEdit::new(name);
        s.crm_add_typed();
    }),
    ("crm-empty", |s| {
        (s.db.contacts, s.db.companies) = (vec![].into(), vec![].into());
        s.db.deals = vec![].into();
        customers(s, false);
    }),
    ("contacts-list", |s| contacts(s, [])),
    ("contacts-board", |s| {
        contacts(s, []);
        at(s, [Act::Board(true)]);
    }),
    ("contacts-open", |s| contacts(s, [lena()])),
];
