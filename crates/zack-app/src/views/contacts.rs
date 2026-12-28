//! Contacts of a project: one line to add, a list or a board by stage, and the drawer of one contact.
use super::inspector::{drawer, line, prop_chip, section};
use super::issues::{
    Head, ROOMY, TIGHT, blank_card, clamp, columns, layouts, lifts, sticks, title_width,
};
use super::widgets::*;
use crate::icons;
use crate::model::*;
use crate::sound::Sound;
use crate::state::contacts::{ContactAct, read_step, step_title};
use crate::state::{Act, State, wiki_links};
use rune::{Cx, El, GrowthSpec, TextEdit, TextStyle, Tx, col, el, row, text_input};
use std::rc::Rc;

/// Where the list starts below the window's top: the panel's margin, its header and the add line.
const BAR: f32 = 92.0;

fn act(a: ContactAct) -> Act {
    Act::Contact(a)
}

/// The end of the project's header. Without a contact there is only the menu that leads to the first.
/// `width` is what the header has. Beside an open issue with little room only the tab that is on is
/// named.
pub fn header_end(s: &State, p: &Project, head: El, width: f32) -> El {
    let t = &s.t;
    let on = s.contacts.on;
    if !on && !s.db.contacts.iter().any(|c| c.project == p.id) {
        let menu = icon_button(
            t,
            &icons::MORE,
            "Project menu",
            act(ContactAct::ProjectMenu),
        );
        return head.child(gap()).child(menu.key("project-menu"));
    }
    let tab = |name: &str, x: bool| (name.to_string(), on == x, act(ContactAct::Tab(x)));
    let mut tabs = vec![tab("Issues", false), tab("Contacts", true)];
    if s.open.is_some() && width < TIGHT {
        tabs.retain(|x| x.1);
    }
    let head = head.children(tab_strip(t, tabs, f32::MAX)).child(gap());
    if !on {
        return head;
    }
    let part = |i, name: &str, board| {
        let now = s.contacts.board == board;
        let c = if now { t.ink } else { t.ink3 };
        let a = act(ContactAct::Board(board));
        (Some(ic(i, 14.0, c)), name.to_string(), now, a)
    };
    let parts = vec![
        part(&icons::LIST, "List", false),
        part(&icons::BOARD, "Board", true),
    ];
    head.children(layouts(s, width < ROOMY, parts))
}

pub fn view(s: &State, cx: &mut Cx<State>, room: super::Room) -> El {
    let lists = s.stage_rows();
    let body = if lists.iter().all(Vec::is_empty) {
        let hint = "Type a name above, or paste a line from an email.";
        scroll("contacts").child(empty(&s.t, "No contacts yet", hint, None))
    } else if s.contacts.board {
        board(s, room.list(), lists)
    } else {
        list(s, cx, lists, room.list())
    };
    let add = add_line(s, room.list()).mr(room.covered);
    let body = body.mr(room.covered);
    let mut e = col().grow(1.0).min_h(0.0).child(add).child(body);
    if let Some(c) = s.contacts.open.as_ref().and_then(|id| s.db.contact(id)) {
        e = e.child(contact(s, c));
    }
    e
}

/// One line of typing adds a contact, several pasted ones add one each.
fn add_line(s: &State, width: f32) -> El {
    let t = &s.t;
    let hint = if width < TIGHT {
        "Add a contact"
    } else {
        "Add a contact: name, email, phone"
    };
    let input = text_input(&s.contacts.add, BODY)
        .key("contact-add")
        .label("Add a contact")
        .placeholder(hint, t.ink3)
        .color(t.ink)
        .wrap()
        .max_h(160.0)
        .on_edit(|s: &mut State| &mut s.contacts.add)
        .on_submit(|s: &mut State, tx| {
            tx.instant();
            s.run(act(ContactAct::Add), tx);
        });
    let mut e = row()
        .min_h(40.0)
        .py(8.0)
        .px(16.0)
        .gap(10.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(ic(&icons::PLUS, 16.0, t.ink3))
        .child(input.grow(1.0).min_w(0.0));
    if !s.contacts.add.text.trim().is_empty() {
        e = e.children(caps(t, "ret"));
    } else if !s.contacts.add.focused {
        e = e.children(caps(t, "N"));
    }
    e
}

// ── List and board ─────────────────────────────────────────────────────────

fn stage_head(t: &crate::theme::Tokens, stage: Stage, count: usize) -> Head {
    Head {
        key: format!("stage-{stage:?}"),
        mark: stage_mark(t, stage),
        name: stage.name(),
        count,
        fold: act(ContactAct::Fold(stage)),
    }
}
type Rows = Vec<(usize, Option<usize>)>;
/// Only what is near the window is built, so a frame costs the same with 20 contacts and with 2,000.
fn rows(
    l: Rows,
    height: f32,
    build: impl Fn(&State, &Contact, Option<&Issue>) -> El + 'static,
) -> El {
    let l = Rc::new(l);
    let of = l.clone();
    let name = move |s: &State, n: usize| {
        let c = of.get(n).and_then(|x| s.db.contacts.get(x.0));
        c.map(|c| format!("contact-{}", c.id)).unwrap_or_default()
    };
    col()
        .growth(GrowthSpec::default())
        .virtual_rows(
            l.len(),
            height,
            move |s: &State, n| name(s, n).into(),
            move |s: &State, n| {
                let Some((c, next)) = l.get(n) else {
                    return el();
                };
                let next = next.and_then(|i| s.db.issues.get(i)).map(|i| &**i);
                s.db.contacts.get(*c).map_or_else(el, |c| build(s, c, next))
            },
        )
        .scroll_anchor_off_top()
}

fn list(s: &State, cx: &mut Cx<State>, lists: [Rows; 5], width: f32) -> El {
    let groups = Stage::ALL.into_iter().zip(lists).filter_map(|(stage, l)| {
        if l.is_empty() {
            return None;
        }
        let folded = s.contacts.fold.contains(&stage);
        let head = stage_head(&s.t, stage, l.len());
        let stuck = sticks(s, cx, &head.key, BAR).then(|| cx.window_size().1);
        let head = head.group(s, stuck, BAR, 16.0, folded);
        let mut g = col().key(format!("contacts-{stage:?}")).child(head);
        if !folded {
            g = g.child(rows(l, 36.0, move |s, c, next| {
                contact_row(s, c, next, width >= TIGHT)
            }));
        }
        Some(g)
    });
    let groups: Vec<El> = groups.collect();
    scroll("contacts")
        .role("listbox")
        .label("Contacts")
        .pb(72.0)
        .children(groups)
        .child(several_lists())
}

/// Ring, words and day of the next step. Only a day that has passed is colored.
fn step(s: &State, c: &Contact, i: &Issue, style: TextStyle) -> El {
    let t = &s.t;
    let mut e = row()
        .gap(8.0)
        .min_w(0.0)
        .shrink()
        .items_center()
        .child(issue_ring(t, i))
        .child(cut(step_title(c, &i.title), style, t.ink2));
    if let Some(d) = &i.due {
        e = e.child(due(s, d, META));
    }
    e
}
fn due(s: &State, d: &Due, style: TextStyle) -> El {
    let late = d.day < s.db.timeline.today;
    txt(
        &d.label,
        num(style),
        if late { s.t.needs.ink } else { s.t.ink3 },
    )
}
fn interactive(e: El, s: &State, c: &Contact) -> El {
    let (over, open) = (c.id.clone(), c.id.clone());
    let company = if c.company.is_empty() { "" } else { ", " };
    e.key(format!("contact-{}", c.id))
        .role("option")
        .label(format!(
            "{}{company}{}, {}",
            c.name,
            c.company,
            c.stage.name()
        ))
        .checked(s.contacts.open.as_ref() == Some(&c.id))
        .on_hover_change(move |s: &mut State, on, tx| {
            tx.instant();
            // A lifted card keeps the cursor instead of handing it to whatever it passes.
            if on && s.ov.is_none() && s.lift.is_none() {
                s.contacts.cur = over.clone();
            }
        })
        .on_press(on(act(ContactAct::Open(open))))
}
fn lock(s: &State, c: &Contact) -> Option<El> {
    c.private.then(|| {
        ic(&icons::LOCK, 12.0, s.t.ink3)
            .role("image")
            .label("Private")
    })
}

/// Only a `wide` row says more than who it is.
fn contact_row(s: &State, c: &Contact, next: Option<&Issue>, wide: bool) -> El {
    let t = &s.t;
    let cur = s.contacts.cur == c.id;
    let mut e = row()
        .h(36.0)
        .mx(8.0)
        .px(8.0)
        .gap(10.0)
        .items_center()
        .radius(6.0);
    if cur {
        e = e.fill(t.cursor);
    }
    let half = || row().grow(1.0).w(0.0).min_w(0.0).gap(8.0).items_center();
    let mut who = half()
        .child(cut(&c.name, MEDIUM, t.ink))
        .children(lock(s, c));
    if !c.company.is_empty() {
        who = who.child(cut(&c.company, BODY, t.ink3));
    }
    // The names stand under the name of their stage.
    let mut e = e.child(el().w(16.0)).child(who);
    if wide {
        e = e
            .child(half().children(next.map(|i| step(s, c, i, BODY))))
            .child(badge(s, &c.owner))
            .child(
                row()
                    .w(34.0)
                    .justify_end()
                    .child(txt(&c.up, num(META), t.ink3)),
            );
    }
    if cur {
        // Last and with a key, so the rest of the row keeps its place and its identity.
        e = e.child(tick(t).key("tick"));
    }
    interactive(e.held(t.pressed), s, c)
}

fn board(s: &State, width: f32, lists: [Rows; 5]) -> El {
    let t = &s.t;
    let rail = s.contacts.fold.contains(&Stage::Lost);
    let line = title_width(width, Stage::ALL.len(), rail);
    columns("contact-board").children(Stage::ALL.into_iter().zip(lists).map(|(stage, l)| {
        let mut e = col().key(format!("stage-col-{stage:?}")).radius(8.0);
        if s.contacts.drop_on == Some(stage) {
            e = e.fill(t.hover);
        }
        let e = e
            .on_payload_hover(move |s: &mut State, h, tx| {
                tx.instant();
                if !h.left() {
                    s.contacts.drop_on = Some(stage);
                } else if s.contacts.drop_on == Some(stage) {
                    s.contacts.drop_on = None;
                }
            })
            .on_payload_drop_as::<State, String>(move |s, id, _, tx| {
                s.contacts.drop_on = None;
                s.pointer = true;
                tx.instant();
                let there = |s: &State| s.db.contact(id).is_some_and(|c| c.stage == stage);
                let was = there(s);
                s.run(act(ContactAct::ToStage(id.clone(), stage)), tx);
                if !was && there(s) {
                    s.sound(Sound::Drop);
                }
                // It lands where you see it, also in a column that is scrolled.
                let deck = format!("stage-cards-{stage:?}");
                tx.scroll_into_view_in(deck, format!("contact-{id}"));
            });
        let head = stage_head(t, stage, l.len());
        if stage == Stage::Lost && rail {
            return head.rail(t, e);
        }
        let cards =
            scroll(&format!("stage-cards-{stage:?}")).child(rows(l, 66.0, move |s, c, next| {
                // The card's own margin becomes part of the row.
                col().child(card(s, c, next, line))
            }));
        head.column(t, e, stage == Stage::Lost, cards)
    }))
}

fn card(s: &State, c: &Contact, next: Option<&Issue>, line: f32) -> El {
    let t = &s.t;
    let cur = s.contacts.cur == c.id;
    let mut e = blank_card(t).child(
        row()
            .gap(8.0)
            .items_start()
            .child(
                para(clamp(&c.name, line - 26.0, 2.0), MEDIUM, t.ink)
                    .max_lines(2)
                    .grow(1.0)
                    .w(0.0)
                    .min_w(0.0),
            )
            .children(lock(s, c).map(|l| row().h(20.0).items_center().child(l)))
            .child(badge(s, &c.owner)),
    );
    if !c.company.is_empty() {
        e = e.child(row().child(cut(&c.company, META, t.ink3)));
    }
    if let Some(i) = next {
        e = e.child(step(s, c, i, META).mt(8.0));
    }
    let e = e.border(1.0, if cur { t.accent.mark } else { t.line });
    interactive(lifts(s, e, &c.id), s, c)
}

// ── One contact ────────────────────────────────────────────────────────────

fn contact(s: &State, c: &Contact) -> El {
    let t = &s.t;
    let head = head(t)
        .child(txt("Contact", BODY, t.ink3))
        .children(lock(s, c))
        .child(gap())
        .child(
            icon_button(
                t,
                &icons::MORE,
                "More",
                act(ContactAct::MoreMenu(c.id.clone())),
            )
            .key("contact-more"),
        )
        .child(icon_button(
            t,
            &icons::X,
            "Close, Esc",
            act(ContactAct::Close),
        ));
    let name = text_input(&s.contacts.name, QUESTION)
        .key("contact-name")
        .label("Name")
        .placeholder("Name", t.ink3)
        .color(t.ink)
        .wrap()
        .on_edit(|s: &mut State| &mut s.contacts.name)
        .on_submit(leave);
    let stage = prop_chip(
        s,
        "contact-stage".into(),
        format!("Stage: {}", c.stage.name()),
        stage_mark(t, c.stage),
        c.stage.name(),
        act(ContactAct::StageMenu(c.id.clone())),
    );
    let owner = if c.owner.is_empty() {
        "No owner"
    } else {
        s.db.name(&c.owner)
    };
    let owner = prop_chip(
        s,
        "contact-owner".into(),
        format!("Owner: {owner}"),
        badge(s, &c.owner),
        owner,
        act(ContactAct::OwnerMenu(c.id.clone())),
    );
    let x = &s.contacts;
    let details = col()
        .mt(14.0)
        .child(detail(s, "Company", "contact-company", &x.company, |s| {
            &mut s.contacts.company
        }))
        .child(detail(s, "Email", "contact-email", &x.email, |s| {
            &mut s.contacts.email
        }))
        .child(detail(s, "Phone", "contact-phone", &x.phone, |s| {
            &mut s.contacts.phone
        }));
    let mut body = scroll(&format!("contact-body-{}", c.id))
        .px(24.0)
        .pt(20.0)
        .pb(24.0)
        .child(name)
        .child(
            row()
                .flex_wrap()
                .gap(6.0)
                .mt(14.0)
                .child(stage)
                .child(owner),
        )
        .child(details)
        .child(section(s, "Next step", "").child(next_step(s, c)));
    if !c.notes.is_empty() {
        let count = c.notes.len().to_string();
        let count = if c.notes.len() > 1 { &count } else { "" };
        body =
            body.child(section(s, "Notes", count).children(c.notes.iter().map(|n| note(s, c, n))));
    }
    drawer(
        s,
        "contact",
        format!("Contact {}", c.name),
        [head, body, composer(s)],
    )
}
fn leave(s: &mut State, tx: &mut rune::Tx) {
    s.commit_inspector();
    tx.blur();
}
/// Label and value on one line. An empty value says what goes there.
fn detail(
    s: &State,
    name: &str,
    key: &str,
    edit: &TextEdit,
    of: for<'a> fn(&'a mut State) -> &'a mut TextEdit,
) -> El {
    let t = &s.t;
    let input = text_input(edit, BODY)
        .key(key)
        .label(name)
        .placeholder("Empty", t.ink3)
        .color(t.ink)
        .wrap()
        .on_edit(of)
        .on_submit(leave);
    row()
        .py(4.0)
        .gap(8.0)
        .items_start()
        .child(txt(name, META.lh(20.0), t.ink3).w(72.0))
        .child(input.grow(1.0).min_w(0.0))
}

/// The issue that comes next, or the line that makes one.
fn next_step(s: &State, c: &Contact) -> El {
    let t = &s.t;
    if let Some(i) = s.db.next_step(c) {
        let mut e = line(s, &i.id)
            .child(issue_ring(t, i))
            .child(number(t, i, BODY, t.ink3))
            .child(cut(step_title(c, &i.title), BODY, t.ink))
            .child(gap());
        if let Some(d) = &i.due {
            e = e.child(due(s, d, BODY));
        }
        return e.child(badge(s, &i.who)).key("contact-next");
    }
    let edit = &s.contacts.step;
    let input = text_input(edit, BODY)
        .key("contact-step")
        .label("Next step")
        .placeholder("Send the offer on Friday", t.ink3)
        .color(t.ink)
        .on_edit(|s: &mut State| &mut s.contacts.step)
        .on_submit(|s: &mut State, tx| {
            tx.instant();
            s.run(act(ContactAct::SaveStep), tx);
        });
    // The day that was understood, before anything is created.
    let day = read_step(&edit.text, s.today()).1;
    let day = day.map(|d| tag(t, &d.format("%a, %b %-d").to_string()));
    field(t, input, edit.focused)
        .children(day)
        .children(caps(t, "ret"))
}

fn page_chip(s: &State, p: &Page) -> El {
    let t = &s.t;
    let e = row()
        .h(24.0)
        .px(8.0)
        .gap(6.0)
        .items_center()
        .radius(6.0)
        .border(1.0, t.line2)
        .hover_fill(t.hover)
        .max_w_full()
        .child(ic(&icons::PAGE, 14.0, t.ink3))
        .child(cut(&p.name, MEDIUM, t.ink));
    focusable(
        e.role("button")
            .label(&*p.name)
            .on_press(on(Act::OpenPage(p.id.clone()))),
        t,
    )
}

fn note(s: &State, c: &Contact, n: &Note) -> El {
    let t = &s.t;
    let mut top = row()
        .h(20.0)
        .gap(8.0)
        .items_center()
        .child(txt(s.db.name(&n.who), MEDIUM, t.ink))
        .children(n.meeting.then(|| txt("Meeting", BODY, t.ink3)));
    let fixing = s.contacts.fix.as_ref() == Some(&n.id);
    if !fixing && (s.db.is_mine(&n.who) || s.db.keeps(c)) {
        let menu = act(ContactAct::NoteMenu(n.id.clone()));
        let more = icon_button(t, &icons::MORE, "Edit or remove this note", menu)
            .size(28.0, 20.0)
            .group_opacity(0.0, 1.0)
            .key(format!("note-more-{}", n.id));
        top = top.child(gap()).child(more);
    }
    let mut words = col().child(top);
    if !n.with.is_empty() {
        words = words.child(para(format!("With {}", n.with.join(", ")), BODY, t.ink3));
    }
    if fixing {
        let edit = &s.contacts.words;
        let input = text_input(edit, BODY)
            .key("contact-fix")
            .label("Text of the note")
            .color(t.ink)
            .wrap()
            .max_h(240.0)
            .on_edit(|s: &mut State| &mut s.contacts.words)
            .on_submit(leave);
        let input = field(t, input, edit.focused).py(7.0);
        words = words.child(input.mt(4.0).children(caps(t, "ret")));
        return entry(s, n, words);
    }
    // A link reads as its name in the sentence and can be opened below it.
    let mut text = n.text.clone();
    let mut chips = vec![];
    for l in wiki_links(&n.text) {
        let mut name = l.clone();
        if s.db.issue(&l).is_some() {
            chips.push(issue_chip(s, &l, true));
        } else if let Some(p) = s.db.page(&l) {
            name = p.name.clone();
            chips.push(page_chip(s, p));
        }
        text = text.replace(&format!("[[{l}]]"), &name);
    }
    words = words.child(para(text, BODY, t.ink).selectable(true));
    if !chips.is_empty() {
        words = words.child(row().flex_wrap().gap(6.0).mt(6.0).children(chips));
    }
    entry(s, n, words)
}
fn entry(s: &State, n: &Note, words: El) -> El {
    row()
        .py(6.0)
        .gap(10.0)
        .items_start()
        .hover_group()
        .child(row().h(20.0).items_center().child(badge(s, &n.who)))
        .child(words.grow(1.0).w(0.0).min_w(0.0))
        .child(txt(&n.at, num(META).lh(20.0), s.t.ink3))
}

fn composer(s: &State) -> El {
    let t = &s.t;
    let x = &s.contacts;
    let kind = |name: &str, meeting| {
        let a = act(ContactAct::Meeting(meeting));
        (None, name.to_string(), x.meeting == meeting, a)
    };
    let mut top = row().gap(8.0).items_center().child(segment(
        t,
        "Kind",
        vec![kind("Note", false), kind("Meeting", true)],
    ));
    if x.meeting {
        let day = match x.day {
            0 => "Today".to_string(),
            1 => "Yesterday".to_string(),
            n => (s.today() - chrono::Days::new(n.into()))
                .format("%A")
                .to_string(),
        };
        let with = text_input(&x.with, BODY)
            .key("contact-with")
            .label("Who was there")
            .placeholder("Who was there?", t.ink3)
            .color(t.ink)
            .on_edit(|s: &mut State| &mut s.contacts.with)
            .on_submit(|_: &mut State, tx| tx.focus("contact-note", false));
        top = top
            .child(prop_chip(
                s,
                "contact-day".into(),
                format!("Day: {day}"),
                ic(&icons::CALENDAR, 14.0, t.ink2),
                &day,
                act(ContactAct::DayMenu),
            ))
            .child(with.grow(1.0).min_w(0.0));
    }
    let hint = if x.meeting {
        "What was said?"
    } else {
        "Add a note"
    };
    let input = text_input(&x.note, BODY)
        .key("contact-note")
        .label(hint)
        .placeholder(hint, t.ink3)
        .color(t.ink)
        .wrap()
        .max_h(160.0)
        .on_edit(|s: &mut State| &mut s.contacts.note)
        .on_submit(|s: &mut State, tx| {
            tx.instant();
            s.run(act(ContactAct::SaveNote), tx);
        });
    col()
        .px(16.0)
        .pt(10.0)
        .pb(12.0)
        .gap(8.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(top)
        .child(
            field(t, input, x.note.focused)
                .py(7.0)
                .children(caps(t, "ret")),
        )
        .on_layout_tx(|s: &mut State, rect: [f32; 4], tx: &mut Tx| {
            if (s.contacts.foot - rect[3]).abs() > 0.5 {
                s.contacts.foot = rect[3];
            } else {
                tx.live_only();
            }
        })
}
