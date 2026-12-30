//! Every action once. The keys, Cmd K, a right-click and the shortcut sheet read this list.
use crate::icons;
use crate::model::*;
use crate::platform::context::{self, Entry};
use crate::state::adding::Add;
use crate::state::contacts::ContactAct;
use crate::state::crm::CrmAct;
use crate::state::crm_merge;
use crate::state::lists::{self, By, Group};
use crate::state::map::MapAct;
use crate::state::time::TimeAct;
use crate::state::voice::{KEYS, Place, Voice, mb, named};
use crate::state::wiki::Do;
use crate::state::{Act, AgentTab, Glyph, PTab, Prop, Screen, State};
use crate::state::{crm_lists, crm_record};
use crate::state::{pad, plan, props, templates};
use rune::{El, Icon};
use zack_i18n::Choice;
use zack_proto::parts::Part;

/// What an action is about.
#[derive(Clone, Debug, PartialEq)]
pub enum On {
    Issues(Vec<String>),
    Project(String),
    Milestone(String),
    Cycle(String),
    Page(String),
    /// Customers, by the IDs of their rows.
    Customers(Vec<String>),
    /// A saved view.
    View(String),
    Agent(String),
    Person(String),
    /// A computer or anything else in Access.
    Thing(zack_proto::Id),
    /// A group of a list, a column or a row of a board.
    Group(Group),
    /// A group inside a group of a list: the outer one, then its own.
    Cell(Group, Group),
    App,
}
impl On {
    pub fn title(&self) -> &'static str {
        match self {
            On::Issues(ids) if ids.len() > 1 => t!("actions.selected_issues"),
            On::Issues(_) => t!("actions.this_issue"),
            On::Project(_) => t!("actions.this_project"),
            On::Milestone(_) => t!("linear-edit.this_milestone"),
            On::Cycle(_) => t!("linear-edit.this_cycle"),
            On::Page(_) => t!("actions.this_page"),
            On::Customers(ids) if ids.len() > 1 => t!("crm_app.selected"),
            On::Customers(_) => t!("crm_table.this_customer"),
            On::View(_) => t!("linear-lists.this_view"),
            On::Agent(_) => t!("linear-lists.this_agent"),
            On::Person(_) => t!("linear-lists.this_person"),
            On::Thing(_) => t!("access.access"),
            On::Group(_) | On::Cell(..) => t!("linear-lists.this_group"),
            On::App => t!("actions.commands"),
        }
    }
}

/// One action. One that cannot run now has no row.
pub struct Row {
    pub glyph: Glyph,
    pub name: String,
    /// As the screen shows it: "S", "G I", "ret".
    pub keys: &'static str,
    /// What else finds it in Cmd K.
    pub also: &'static str,
    /// A line stands between two groups of a menu. [`AWAY`] takes something away.
    pub group: u8,
    pub act: Act,
}
const AWAY: u8 = 9;

fn row(icon: &'static Icon, name: &str, keys: &'static str, group: u8, act: Act) -> Row {
    Row {
        glyph: Glyph::Icon(icon),
        name: name.into(),
        keys,
        also: "",
        group,
        act,
    }
}

fn away(name: &str, act: Act) -> Row {
    Row {
        also: t!("actions.delete_remove"),
        ..row(&icons::X, name, "", AWAY, act)
    }
}

/// The first row of a thing opens it.
pub fn rows(s: &State, on: &On) -> Vec<Row> {
    match on {
        On::Issues(ids) => issues(s, ids),
        On::Project(id) => {
            let open = Act::OpenProject(id.clone());
            let mut out = vec![row(&icons::PROJECT, t!("actions.open"), "", 0, open)];
            out.extend(plan::rows(s, on));
            let keep = Act::Template(templates::Do::SaveProject(id.clone()));
            out.push(row(
                &icons::PAGE,
                t!("linear-edit.save_as_template"),
                "",
                2,
                keep,
            ));
            out.push(Row {
                also: t!("voice.words_for_documents"),
                ..row(
                    &icons::PAGE,
                    t!("voice.add_documents"),
                    "",
                    1,
                    Act::Adding(Add::Open(Some(id.clone()))),
                )
            });
            out.extend(outside(s, t!("rooms.page_for_a_customer"), on));
            out.push(away(
                t!("actions.archive_project"),
                Act::ArchiveProject(id.clone()),
            ));
            out
        }
        On::Milestone(_) | On::Cycle(_) => plan::rows(s, on),
        On::Page(id) => page(s, id),
        On::Customers(ids) => customers(s, ids),
        On::View(id) => view(s, id),
        On::Agent(id) => {
            let mut out = work(s, id);
            // The row on the page asks once more, as its own button does. One on several computers has
            // a row for each, and only the buttons there say which one ends.
            let rows: Vec<_> = s.db.agents.iter().filter(|a| a.id == *id).collect();
            if s.screen == Screen::Agents
                && s.agent_tab == AgentTab::Agents
                && let Some(a) = rows.first().filter(|a| s.may_disconnect(a))
                && rows.iter().all(|other| other.ends() == a.ends())
            {
                let ask = Act::Sure(Some(a.ends()));
                out.push(away(t!("agents.disconnect_menu"), ask));
            }
            out
        }
        On::Person(id) => work(s, id),
        On::Thing(id) => thing(s, *id),
        On::Group(g) => group(s, g, None),
        On::Cell(outer, g) => group(s, g, Some(outer)),
        On::App => app(s),
    }
}

/// What can be done with a computer besides ending who may use it.
fn thing(s: &State, id: zack_proto::Id) -> Vec<Row> {
    use zack_proto::access::{Stands, What};
    let Some(x) = s.things().iter().find(|x| x.id == id) else {
        return vec![];
    };
    let mut out = vec![];
    if x.kind == What::Machine && x.state == Stands::On {
        let name = t!("access.open_a_terminal_on", name = x.name);
        let go = Act::VisitComputer(x.name.clone());
        out.push(row(&icons::RIGHT, &name, "", 1, go));
    }
    if x.removable {
        let name = t!("access.remove_name", name = x.title());
        out.push(away(&name, Act::Sure(Some(format!("c:{id}")))));
    }
    out
}

/// What a person or an agent has to do.
fn work(s: &State, id: &str) -> Vec<Row> {
    let Some(w) = s.db.person(id) else {
        return vec![];
    };
    let filter = Filter {
        who: vec![w.id.clone()],
        ..Filter::default()
    };
    let show = lists::Do::Show(filter.into()).into();
    let new = lists::Do::New(Group::Who(w.id.clone())).into();
    let mut out = vec![row(
        &icons::ISSUES,
        t!("linear-lists.show_its_issues"),
        "",
        0,
        show,
    )];
    if !w.gone {
        out.push(row(
            &icons::PLUS,
            t!("linear-lists.new_issue_for_it"),
            "",
            1,
            new,
        ));
    }
    let ids: Vec<String> = s.sel.iter().cloned().collect();
    if !ids.is_empty() && !w.gone {
        let name = tn!("linear-lists.assign_selected", ids.len());
        let act = Act::Assign(ids, w.id.clone());
        out.push(row(&icons::USER, &name, "", 1, act));
    }
    out
}

fn view(s: &State, id: &str) -> Vec<Row> {
    let Some(v) = s.db.views.iter().find(|v| v.id == id) else {
        return vec![];
    };
    let id = || id.to_string();
    let act = |icon, name, group, act: lists::Do| row(icon, name, "", group, act.into());
    let mut out = vec![
        row(&icons::VIEWS, t!("actions.open"), "", 0, Act::View(id())),
        act(
            &icons::PAGE,
            t!("linear-lists.edit_view"),
            1,
            lists::Do::Form(Some(id())),
        ),
    ];
    if s.saved().is_some_and(|x| x.id == v.id) && s.strayed() {
        let update = lists::Do::Update(id());
        out.push(act(
            &icons::CHECK,
            t!("linear-lists.update_to_shown"),
            1,
            update,
        ));
        let reset = lists::Do::Reset(id());
        out.push(act(
            &icons::UNDO,
            t!("linear-lists.back_to_saved"),
            1,
            reset,
        ));
    }
    out.push(away(
        t!("linear-lists.delete_view"),
        lists::Do::Drop(id()).into(),
    ));
    out
}

/// `outer` is the group of the list it stands in. A row of a board goes through all of them.
fn group(s: &State, g: &Group, outer: Option<&Group>) -> Vec<Row> {
    let shape = s.shape();
    let lane = g.by() == shape.lanes && shape.lanes != shape.group;
    let act = |icon, name: &str, group, act: Act| row(icon, name, "", group, act);
    let mut out = vec![];
    let new = matches!(g, Group::Who(_) | Group::Project(_) | Group::Priority(_));
    if new {
        let new = lists::Do::New(g.clone()).into();
        out.push(act(&icons::PLUS, t!("linear-lists.new_issue_here"), 0, new));
    }
    let here = |i: &&Issue| match lane {
        true => s.lane_of(i).as_ref() == Some(g) && outer.is_none_or(|o| s.group_of(i) == *o),
        false => s.group_of(i) == *g,
    };
    let all = s.db.issues.iter().map(|i| &**i).filter(|i| s.shows(i));
    let ids: Vec<_> = match g {
        Group::Stage(_) => {
            let mut all = s.groups().into_iter();
            let all = all.find(|x| x.0 == *g).map(|x| x.1).unwrap_or_default();
            let ids = all.into_iter().filter_map(|n| s.row_at(n));
            ids.map(String::from).collect()
        }
        _ => all.filter(here).map(|i| i.id.clone()).collect(),
    };
    if !ids.is_empty() && !s.folded(g) {
        let act_ = lists::Do::PickAll(ids).into();
        out.push(act(
            &icons::CHECK,
            t!("linear-lists.select_all_here"),
            0,
            act_,
        ));
    }
    let (icon, name, fold): (_, _, Act) = if lane {
        let shut = s.shut(Some(g));
        let name = if shut {
            t!("actions.open")
        } else {
            t!("overlays.close")
        };
        (&icons::DOWN, name, lists::Do::Lane(g.clone()).into())
    } else {
        let name = match (s.is_board(), s.folded(g)) {
            (true, false) => t!("linear-lists.hide_column"),
            (true, true) => t!("linear-lists.show_column"),
            (false, false) => t!("overlays.close"),
            (false, true) => t!("actions.open"),
        };
        (&icons::DOWN, name, Act::Fold(g.clone()))
    };
    out.push(act(icon, name, 0, fold));
    if let Group::Stage(x) = g {
        let all = s.stage_rows(x).into_iter();
        out.extend(all.filter_map(|m| match m.glyph {
            Glyph::Icon(icon) => Some(row(icon, &m.text, "", 1, m.act)),
            _ => None,
        }));
    }
    out
}

fn lasting<'a>(all: impl Iterator<Item = &'a &'a Issue>) -> Vec<String> {
    all.map(|i| i.lasting().into()).collect()
}
fn issues(s: &State, ids: &[String]) -> Vec<Row> {
    let found: Vec<&Issue> = ids.iter().filter_map(|i| s.db.issue(i)).collect();
    let mut out = vec![];
    if let [i] = found[..] {
        let id = i.lasting().to_string();
        out.push(row(
            &icons::RIGHT,
            t!("actions.open"),
            "ret",
            0,
            Act::Open(id.clone()),
        ));
        if s.open.is_none() {
            let peek = Act::Peek(id.clone());
            out.push(row(
                &icons::SEARCH,
                t!("actions.peek"),
                t!("actions.space"),
                0,
                peek,
            ));
            out.push(row(
                &icons::CHECK,
                t!("actions.select"),
                "X",
                0,
                Act::Pick(id.clone()),
            ));
        }
        if let Some((first, n)) = s.db.questions(&i.id) {
            let name = tn!("now.answer", n);
            let act = Act::Question(first.into());
            out.push(row(&icons::INBOX, &name, "R", 0, act));
        }
        if i.draft {
            let yes = Act::Approve(id.clone());
            out.push(row(&icons::CHECK, t!("actions.approve"), "", 1, yes));
            out.push(away(t!("actions.discard_draft"), Act::Discard(id)));
        }
        let link = Act::CopyLink(i.id.clone());
        out.push(row(&icons::LINK, t!("actions.copy_link"), "", 2, link));
        if !matches!(i.stored, Stored::Done | Stored::Canceled) {
            let on = On::Issues(vec![i.lasting().into()]);
            out.extend(outside(s, t!("rooms.ask_outside"), &on));
        }
    }
    // A draft only waits for a yes or a no.
    let ids = lasting(found.iter().filter(|i| !i.draft));
    if !ids.is_empty() {
        let prop = |glyph, name, keys, p| Row {
            glyph,
            ..row(&icons::X, name, keys, 1, Act::PropMenu(p, ids.clone()))
        };
        out.extend([
            prop(
                Glyph::Ring(St::Working),
                t!("actions.status"),
                "S",
                Prop::Status,
            ),
            prop(Glyph::Prio(3), t!("actions.priority"), "P", Prop::Priority),
            prop(
                Glyph::Icon(&icons::USER),
                t!("actions.assign_to"),
                "A",
                Prop::Who,
            ),
            prop(
                Glyph::Icon(&icons::CALENDAR),
                t!("actions.due_date"),
                "D",
                Prop::Due,
            ),
            prop(
                Glyph::Icon(&icons::PROJECT),
                t!("actions.project"),
                "",
                Prop::Project,
            ),
        ]);
        out.extend(props::rows(s, &ids));
    }
    if let [i] = found[..]
        && !i.draft
    {
        let name = match s.runs_on(&i.id) {
            true => t!("time.stop_timer"),
            false => t!("time.start_timer"),
        };
        let act = Act::Time(TimeAct::Toggle(Some(i.lasting().into())));
        if !s.off(Part::Time) || s.runs_on(&i.id) {
            out.push(row(&icons::CLOCK, name, "T", 1, act));
        }
        if s.open.as_deref().is_some_and(|open| i.is(open)) {
            let draw = pad::Do::Open.into();
            out.push(row(&icons::PEN, t!("linear-edit.draw"), "", 1, draw));
        }
        let keep = templates::Do::SaveIssue(i.lasting().into());
        let keep = Act::Template(keep);
        out.push(row(
            &icons::PAGE,
            t!("linear-edit.save_as_template"),
            "",
            2,
            keep,
        ));
        out.push(away(
            t!("actions.archive_issue"),
            Act::Archive(i.id.clone()),
        ));
    }
    if ids.len() > 1 {
        let name = tn!("linear-lists.archive_issues", ids.len());
        // "delete" finds Cancel first, as it does for one issue.
        out.push(Row {
            also: "",
            ..away(&name, lists::Do::Archive(ids).into())
        });
    }
    let running = |i: &&&Issue| s.db.takes(i, Stored::Canceled);
    let ids = lasting(found.iter().filter(running));
    if !ids.is_empty() {
        let name = match ids.len() {
            1 => t!("actions.cancel_issue").into(),
            n => t!("actions.cancel_issues", n = n),
        };
        out.push(away(&name, Act::Cancel(ids)));
    }
    out.sort_by_key(|r| r.group);
    out
}

/// A link lets a stranger in, so only a person in the browser makes one.
fn outside(s: &State, name: &str, on: &On) -> Option<Row> {
    s.outside_page(on)?;
    Some(Row {
        also: t!("rooms.also"),
        ..row(&icons::USERS, name, "", 2, Act::Outside(on.clone()))
    })
}

fn page(s: &State, id: &str) -> Vec<Row> {
    // The house rules stay at their place, so there is nothing to do with them but open them.
    let Some(p) = s.db.page(id).filter(|p| !p.house()) else {
        return vec![];
    };
    let act = |name, icon, group, act| row(icon, name, "", group, Act::Wiki(act));
    let id = || id.to_string();
    let mut out = vec![
        row(&icons::PAGE, t!("actions.open"), "", 0, Act::OpenPage(id())),
        act(
            t!("actions.new_page_inside"),
            &icons::PLUS,
            1,
            Do::New(Some(id()), p.private),
        ),
        act(t!("actions.rename"), &icons::PAGE, 1, Do::Rename(id())),
    ];
    if s.places(p).next().is_some() {
        out.push(act(
            t!("first-morning.move_below"),
            &icons::PAGE,
            1,
            Do::Below(id()),
        ));
    }
    if p.parent.is_some() && p.part_of.is_none() {
        let top = Do::Move(id(), None);
        out.push(act(t!("actions.move_to_the_top"), &icons::PAGE, 1, top));
    }
    // It writes into the page that is open, where the caret is or at the end.
    let open = s.screen == Screen::Wiki && s.wiki.page == id();
    if open && s.speech.works() && s.wiki.history.is_none() && s.changed_page().is_none() {
        let speak = Act::Voice(Voice::Press(Place::Page));
        let name = t!("voice.speak", keys = named(KEYS));
        out.push(row(&icons::MIC, &name, "", 1, speak));
    }
    out.push(away(t!("actions.archive"), Act::Wiki(Do::Archive(id()))));
    out
}

fn customers(s: &State, ids: &[String]) -> Vec<Row> {
    let mut out = vec![];
    let one = match ids {
        [id] => s.db.customer_at(id).map(|c| (id, c)),
        _ => None,
    };
    if let Some((id, _)) = &one {
        let open = Act::Open(id.to_string());
        out.push(row(&icons::RIGHT, t!("actions.open"), "ret", 0, open));
        if s.open.is_none() {
            let pick = Act::Pick(id.to_string());
            out.push(row(&icons::CHECK, t!("actions.select"), "X", 0, pick));
        } else if s.open.as_ref() == Some(*id) {
            let write = Act::Crm(CrmAct::Record(crm_record::Do::Write(
                crm_record::Write::Note,
            )));
            out.push(row(&icons::PEN, t!("crm_app.write_down"), "N", 1, write));
        }
    }
    out.extend(crm_lists::rows(ids));
    if let Some((_, c)) = one {
        out.extend(c.people.first().and_then(|p| help(s, 2, &p.id)));
        let merge = c.named().filter(|r| r.kind != CrmKind::Deal);
        let merge = merge.map(|r| crm_merge::does(crm_merge::Do::With(r)));
        let name = t!("crm_bring.merge_with_row");
        out.extend(merge.map(|act| row(&icons::COPY, name, "", 2, act)));
    }
    let gone = Act::Crm(CrmAct::Archive(ids.to_vec()));
    out.push(away(t!("contacts.remove"), gone));
    out
}

/// The page that makes the link is for people alone, so the browser opens it.
fn help(s: &State, group: u8, contact: &str) -> Option<Row> {
    let act = Act::Help(contact.into());
    s.help_page(contact)?;
    Some(Row {
        also: t!("access.also_help"),
        ..row(&icons::SCREEN, t!("visit.help_a_customer"), "", group, act)
    })
}

fn app(s: &State) -> Vec<Row> {
    use Screen::*;
    let c = |icon, name: &str, keys, act| row(icon, name, keys, 0, act);
    let go =
        |icon, name: &str, keys, to| c(icon, &t!("actions.go_to", name = name), keys, Act::Go(to));
    let roadmap = Act::ProjectTab(PTab::Roadmap);
    let mut v = vec![
        c(
            &icons::PLUS,
            t!("actions.new_issue"),
            "C",
            Act::New(String::new()),
        ),
        Row {
            also: t!("linear-edit.todo_note_notiz_private"),
            ..c(
                &icons::BOLT,
                t!("linear-edit.quick_capture"),
                "Q",
                Act::Capture,
            )
        },
        Row {
            also: t!("linear-edit.ticktick_csv_todo_backup_tasks_importieren"),
            ..c(
                &icons::ARROWDOWN,
                t!("linear-edit.import_from_ticktick"),
                "",
                Act::PickImport,
            )
        },
        go(&icons::INBOX, t!("actions.inbox"), "G I", Inbox),
        go(&icons::CAL2, t!("time.today"), "G D", Today),
        go(&icons::USER, t!("actions.my_issues"), "G M", My),
        go(&icons::ISSUES, t!("actions.all_issues"), "G A", Issues),
        go(&icons::PROJECT, t!("actions.projects"), "G P", Projects),
        go(&icons::VIEWS, t!("actions.views"), "G V", Views),
        go(&icons::WIKI, t!("actions.wiki_memory"), "G W", Wiki),
        go(&icons::CLOCK, t!("time.time"), "G T", Time),
        go(&icons::SHIELD, t!("access.access"), "G E", Access),
        go(&icons::KEY, t!("actions.agents_vault"), "G K", Agents),
        Row {
            also: t!("actions.also_wall"),
            ..c(&icons::USERS, t!("now.go"), "G N", Act::Wall)
        },
        Row {
            also: t!("company.settings_also"),
            ..go(&icons::SETTINGS, t!("company.settings"), "G S", Settings)
        },
        c(
            &icons::MAP,
            t!("access.open_map"),
            "",
            Act::Map(MapAct::Back),
        ),
        c(&icons::CAL2, t!("actions.open_roadmap"), "", roadmap),
        c(
            &icons::PROJECT,
            t!("actions.new_project"),
            "",
            Act::NewProject,
        ),
        Row {
            also: t!("linear-edit.sprint_zyklus"),
            ..c(
                &icons::CYCLE,
                t!("linear-edit.new_cycle"),
                "",
                plan::Do::NewCycle(String::new()).into(),
            )
        },
        Row {
            also: t!("voice.words_for_documents"),
            ..c(
                &icons::PAGE,
                t!("voice.add_documents_to_the_wiki"),
                "",
                Act::Adding(Add::Open(None)),
            )
        },
    ];
    if s.off(Part::Wiki) {
        v.retain(|r| !matches!(r.act, Act::Go(Wiki) | Act::Adding(_)));
    }
    // In its contacts, "New customer" is the same.
    if s.proj.is_some() && s.has_crm() && !s.on_contacts() {
        let act = Act::Contact(ContactAct::Start);
        v.push(c(&icons::USERS, t!("actions.add_contact"), "", act));
    }
    if s.has_crm() {
        v.extend(about_customers(s));
    }
    let time = Act::Time(TimeAct::New);
    let keys = if s.screen == Time { "N" } else { "" };
    v.push(c(&icons::CLOCK, t!("time.new_time"), keys, time));
    // Without an issue under the cursor the key is about the timer alone.
    if !matches!(current(s), On::Issues(ids) if ids.iter().any(|i| s.db.issue(i).is_some())) {
        let name = match s.running() {
            Some(_) => t!("time.stop_timer"),
            None => t!("time.start_timer"),
        };
        v.push(c(
            &icons::CLOCK,
            name,
            "T",
            Act::Time(TimeAct::Toggle(None)),
        ));
    }
    if s.off(Part::Time) && s.running().is_none() {
        v.retain(|r| !matches!(r.act, Act::Go(Time) | Act::Time(_)));
    }
    // With a contact at hand the action for that one stands above in Cmd K.
    if !matches!(current(s), On::Customers(all) if all.len() == 1) {
        v.extend(help(s, 0, ""));
    }
    v.extend(
        outside(s, t!("rooms.open_to_people_outside"), &On::App).map(|r| Row { group: 0, ..r }),
    );
    if s.screen == Issues || s.screen == Customers && s.on_customers() {
        v.push(c(
            &icons::FILTER,
            t!("actions.filter"),
            "F",
            Act::FilterMenu,
        ));
    }
    if matches!(s.crm_screen(), Issues | My | Customers) {
        let board = s.shape().board;
        let act = Act::Board(!board);
        let (icon, name) = if board {
            (&icons::LIST, t!("actions.show_as_list"))
        } else {
            (&icons::BOARD, t!("actions.show_as_board"))
        };
        v.push(c(icon, name, "V", act));
    }
    if s.is_list() && s.screen != Today && !s.on_customers() {
        type To = fn(By) -> Act;
        let lanes = if s.is_board() {
            t!("linear-lists.rows_by")
        } else {
            t!("linear-lists.then_group_by")
        };
        let groups = s.divisions();
        let lane: To = |by| lists::Do::Lanes(by).into();
        for (icon, verb, all, act) in [
            (
                &icons::LIST,
                t!("issues.group_by"),
                &groups[..],
                Act::GroupBy as To,
            ),
            (&icons::LIST, lanes, &groups[..], lane),
            (
                &icons::ARROWDOWN,
                t!("issues.sort_by"),
                &By::SORTS[..],
                Act::SortBy,
            ),
        ] {
            v.extend(all.iter().map(|by| {
                let name = format!("{verb} {}", zack_i18n::lower(by.name()));
                c(icon, &name, "", act(*by))
            }));
        }
        let nest = s.shape().nest;
        let name = match nest {
            true => t!("linear-lists.nest_off"),
            false => t!("linear-lists.nest_on"),
        };
        v.push(c(&icons::SUB, name, "", lists::Do::Nest(!nest).into()));
    }
    if s.screen == Issues {
        let save = Row {
            also: "save list filter",
            ..c(
                &icons::VIEWS,
                t!("linear-lists.save_as_a_new_view"),
                "",
                lists::Do::Form(None).into(),
            )
        };
        v.push(save);
        if let Some(view) = s.saved() {
            v.extend(rows(s, &On::View(view.id.clone())).into_iter().skip(1));
        }
    }
    let theme = Act::ThemePicker;
    let people = match s.people {
        true => t!("asks.inbox_usual_order"),
        false => t!("asks.inbox_people_first"),
    };
    let on = |on_: bool| {
        if on_ {
            t!("actions.off")
        } else {
            t!("actions.on")
        }
    };
    let sounds = t!("actions.turn_sounds", t = on(s.sounds));
    let clicks = t!("first-morning.turn_clicks", t = on(s.clicks));
    if s.shell.away.is_none() {
        v.push(c(
            &icons::COPY,
            t!("actions.copy_connect_prompt"),
            "",
            Act::CopyPrompt,
        ));
    }
    v.extend([
        Row {
            also: t!("actions.light_dark_color"),
            ..c(
                &icons::PALETTE,
                t!("actions.theme_and_accent"),
                t!("actions.shift_v"),
                theme,
            )
        },
        c(&icons::PALETTE, &sounds, "", Act::Sounds),
        c(&icons::PALETTE, &clicks, "", Act::Clicks),
        Row {
            also: t!("asks.sort_order"),
            ..c(&icons::INBOX, people, "", Act::PeopleFirst)
        },
    ]);
    if s.speech.space > 0 {
        let name = t!("voice.remove_the_speech_model", size = mb(s.speech.space));
        v.push(Row {
            also: t!("voice.words_for_speech"),
            ..c(&icons::MIC, &name, "", Act::Voice(Voice::Remove))
        });
    }
    // Each language is named in itself, so it is found from either side.
    v.extend(
        [
            (t!("actions.language_of_the_system_sprache"), Choice::System),
            (t!("actions.language_english"), Choice::English),
            (t!("actions.sprache_deutsch"), Choice::German),
        ]
        .map(|(name, to)| c(&icons::PALETTE, name, "", Act::Language(to))),
    );
    if s.demo {
        v.push(c(&icons::PLUG, t!("actions.sign_in"), "", Act::SignIn));
    }
    v.extend([
        c(
            &icons::UNDO,
            t!("actions.undo"),
            "Z",
            Act::Undo { sure: false },
        ),
        c(&icons::PANEL, t!("actions.sidebar"), "[", Act::Mini),
        c(
            &icons::CMD,
            t!("actions.keyboard_shortcuts"),
            "?",
            Act::Shortcuts,
        ),
        Row {
            also: t!("feedback.also"),
            ..c(
                &icons::COMMENT,
                t!("feedback.give"),
                "",
                crate::state::feedback::Do::Open.into(),
            )
        },
        c(
            &icons::CYCLE,
            t!("actions.check_for_updates"),
            "",
            Act::CheckUpdates,
        ),
    ]);
    if s.live.is_none() {
        let (offline, reset) = (Act::ToggleOffline, Act::ResetDemo);
        v.extend([
            c(
                &icons::OFF,
                t!("actions.demo_toggle_offline_state"),
                "",
                offline,
            ),
            c(
                &icons::UNDO,
                t!("actions.demo_reset_the_sample_data"),
                "",
                reset,
            ),
        ]);
    }
    v
}

/// Everything about customers that needs none of them.
fn about_customers(s: &State) -> Vec<Row> {
    let go = |icon, name: &str, keys, to| {
        let name = t!("actions.go_to", name = name);
        row(icon, &name, keys, 0, Act::Go(to))
    };
    let here = s.on_customers();
    let add = Act::Crm(CrmAct::Add);
    let keys = if here { "N" } else { "" };
    use Screen::*;
    vec![
        go(&icons::USERS, t!("crm_app.customers"), "G C", Customers),
        row(&icons::USERS, t!("crm_app.new_customer"), keys, 0, add),
        Row {
            also: t!("crm_app.import_also"),
            ..row(
                &icons::ARROWDOWN,
                t!("crm_app.import"),
                "",
                0,
                Act::Go(CrmImport),
            )
        },
    ]
}

pub fn by_key(s: &State, on: &On, keys: &str) -> Option<Act> {
    let row = rows(s, on).into_iter().find(|r| r.keys == keys);
    row.map(|r| r.act)
}

impl State {
    /// These rows, which are all of one kind.
    pub fn on(&self, ids: Vec<String>) -> On {
        match self.are_customers(&ids) {
            true => On::Customers(ids),
            false => On::Issues(ids),
        }
    }
}
/// The issue or the customer that is open or under the cursor.
pub fn one(s: &State) -> On {
    s.on(vec![s.meant()])
}
/// The same, or what is selected. On a page of its own it is what the page shows.
pub fn current(s: &State) -> On {
    if s.open.is_none() && s.is_list() && !s.sel.is_empty() {
        return s.on(s.sel.iter().cloned().collect());
    }
    if s.open.is_some() || s.is_list() && s.has_row(&s.cur) {
        return one(s);
    }
    match (s.screen, &s.proj) {
        (Screen::Projects, Some(p)) => On::Project(p.clone()),
        (Screen::Wiki, _) => On::Page(s.page.clone()),
        _ => On::App,
    }
}

/// A right-click on `e` offers the actions of what it stands for, or of everything selected with it.
pub fn menu(e: El, on: On) -> El {
    context::menu(e, move |s| {
        let marked = |id: &String| s.sel.contains(id);
        match &on {
            On::Issues(ids) | On::Customers(ids) if ids.iter().all(marked) => {
                entries(s, &s.on(s.sel.iter().cloned().collect()))
            }
            // How the list is divided stands on the head of each group as well.
            On::Group(_) | On::Cell(..) if !s.on_customers() => {
                let mut all = entries(s, &on);
                all.push(Entry::Line);
                all.extend(crate::views::issues::arranged(s));
                all
            }
            on => entries(s, on),
        }
    })
}
pub(crate) fn entries(s: &State, on: &On) -> Vec<Entry> {
    let mut out = vec![];
    let mut group = 0;
    for r in rows(s, on) {
        if std::mem::replace(&mut group, r.group) != r.group {
            out.push(Entry::Line);
        }
        let more = s.choices(&r.act);
        out.push(if !more.is_empty() {
            let more = more.into_iter();
            let more = more.map(|m| Entry::act(m.text, m.act).checked(m.on));
            Entry::more(r.name, more.collect())
        } else {
            let e = Entry::act(r.name, r.act).keys(r.keys);
            if r.group == AWAY { e.danger() } else { e }
        });
    }
    out
}
