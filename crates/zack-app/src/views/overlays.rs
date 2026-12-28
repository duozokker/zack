//! Everything that floats: palette, peek, menus, theme, dialogs, team, toast.
use super::inspector::stand;
use super::widgets::*;
use crate::icons;
use crate::model::*;
use crate::state::*;
use crate::theme::{Accent, Theme, Tokens};
use rune::{Align, El, ScrollSpec, Side as Edge, Transition, col, el, row, text_input};

const KEYS: [(&str, &[(&str, &str)]); 4] = [
    (
        "Everywhere",
        &[
            ("Search or run", "cmd"),
            ("New issue", "C"),
            ("Undo", "Z"),
            ("Theme", "Shift V"),
            ("Sidebar", "["),
            ("Close", "Esc"),
            ("Shortcuts", "?"),
        ],
    ),
    (
        "Go to, press G first",
        &[
            ("Inbox", "I"),
            ("My Issues", "M"),
            ("All Issues", "A"),
            ("Projects", "P"),
            ("Views", "V"),
            ("Wiki & Memory", "W"),
            ("Agents & Vault", "K"),
        ],
    ),
    (
        "Inbox",
        &[
            ("Answer", "1 2 3"),
            ("Take the recommended one", "ret"),
            ("Reply", "R"),
            ("Snooze", "H"),
            ("Dismiss", "E"),
            ("Next, previous", "J K"),
        ],
    ),
    (
        "Issues",
        &[
            ("Peek", "Space"),
            ("Open", "ret"),
            ("Select", "X"),
            ("Status", "S"),
            ("Priority", "P"),
            ("Assign", "A"),
            ("Filter", "F"),
            ("List or board", "V"),
            ("Add a contact, on Contacts", "N"),
        ],
    ),
];

fn close(s: &mut State, tx: &mut rune::Tx) {
    s.run(Act::CloseOverlay, tx);
}
/// Popovers opened by pointer grow in 120 ms. Keyboard opens are instant.
fn grow(s: &State, e: El) -> El {
    let small = Transition::asymmetric(
        Transition::scale(0.97).combined(Transition::opacity()),
        Transition::none(),
    );
    e.transition(if s.pointer { small } else { Transition::none() })
}
fn layer(size: (f32, f32), e: El) -> El {
    el().key("layer")
        .absolute(0.0, 0.0)
        .size(size.0, size.1)
        .raise()
        .child(e)
}
fn drawn_conflict(s: &State) -> Option<(String, Option<serde_json::Value>, bool)> {
    let Some(Overlay::Conflict(p)) = &s.ov else {
        return None;
    };
    Some((p.key.clone(), p.reviewed(s), p.archived(s)))
}

/// Centered dialog over the scrim, 14 % from the top.
fn dialog(s: &State, size: (f32, f32), name: &str, w: f32, body: El) -> El {
    let t = &s.t;
    let drawn = drawn_conflict(s);
    // The clip sits inside the shell, so it never cuts the shell's top edge.
    let body = col()
        .key("dialog")
        .w(w.min(size.0 - 32.0))
        .child(body.max_h((size.1 * 0.72).round()).clip_rounded(12.0))
        .role("dialog")
        .label(name.to_string())
        .modal_tx(true, move |s: &mut State, tx| {
            if drawn_conflict(s) == drawn {
                close(s, tx);
            }
        });
    let scrim = col()
        .absolute(0.0, 0.0)
        .size(size.0, size.1)
        .pt((size.1 * 0.14).round())
        .items_center()
        .fill(t.scrim)
        .child(sheen(t, overlay(t, body)));
    layer(size, scrim)
}

/// The open layer. A menu of a dialog hangs on a field of it, so the dialog stays behind the menu.
pub fn view(s: &State, size: (f32, f32)) -> Vec<El> {
    let behind = match &s.ov {
        Some(Overlay::Menu(m)) => m.back.as_deref(),
        _ => None,
    };
    let all = behind.into_iter().chain(&s.ov);
    all.filter_map(|o| one(s, size, o)).collect()
}
fn one(s: &State, size: (f32, f32), o: &Overlay) -> Option<El> {
    Some(match o {
        Overlay::Palette { pick } => palette(s, size, pick),
        Overlay::Peek { id } => peek(s, size, s.db.issue(id)?),
        Overlay::Menu(m) => menu(s, m),
        Overlay::Theme => theme(s),
        Overlay::NewIssue => new_issue(s, size),
        Overlay::NewProject => new_project(s, size),
        Overlay::Keys => shortcuts(s, size),
        Overlay::Connect => connect(s, size),
        Overlay::Conflict(p) => conflict(s, size, p),
        Overlay::Evidence => evidence(s, size),
        Overlay::Question { issue } => question(s, size, issue),
    })
}

const LIST_PAD: f32 = 6.0;

fn palette(s: &State, size: (f32, f32), pick: &str) -> El {
    let t = &s.t;
    let input = text_input(&s.query, BODY.lh(22.0))
        .key("palette-input")
        .test_id("palette-input")
        .font(rune::TextStyle::new(15.0, 400.0).lh(22.0).tracking(-0.09))
        .label("Search or run")
        // The thin space keeps the caret off the first letter.
        .placeholder("\u{2009}Search or run", t.ink3)
        .color(t.ink)
        .autofocus()
        .on_edit(|s: &mut State| &mut s.query)
        .on_input_change(|s: &mut State, _tx| s.pick_first());
    let top = row()
        .h(48.0)
        .px(14.0)
        .gap(10.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(ic(&icons::SEARCH, 16.0, t.ink3))
        .child(input.grow(1.0).min_w(0.0))
        .children(caps(t, "Esc"))
        .test_id("palette-bar");
    let results = s.results();
    // The list ends after a whole row, never inside one.
    let room = (size.1 * 0.6).min(430.0);
    let mut height = LIST_PAD;
    for r in &results {
        let next = height + if r.is_err() { 30.0 } else { 36.0 };
        if next > room {
            break;
        }
        height = next;
    }
    let rows = results.into_iter().map(|r| match r {
        Err(title) => txt(title, META, t.ink3)
            .px(10.0)
            .pt(8.0)
            .pb(4.0)
            .test_id("result-group"),
        Ok(i) => {
            let id = i.id();
            let on_ = id == pick;
            let mut e = row().h(36.0).px(10.0).gap(10.0).items_center().radius(6.0);
            if on_ {
                e = e.fill(t.selected);
            }
            e = e.children(glyph(s, &i.glyph));
            if i.draft {
                e = e.child(draft_badge(t));
            } else if !i.number.is_empty() {
                e = e.child(txt(&i.number, num(BODY), t.ink3).test_id(".number"));
            }
            e = e.child(cut(&i.text, BODY, t.ink).grow(1.0).test_id(".text"));
            if on_ && i.keys.is_empty() {
                let verb = if i.number.is_empty() && !i.draft {
                    "Run"
                } else {
                    "Open"
                };
                e = e
                    .children(caps(t, "ret"))
                    .child(txt(verb, META, t.ink2).ml(-4.0).test_id(".verb"));
            }
            e.children(caps(t, i.keys))
                .key(format!("pal-{id}"))
                .test_id("result")
                .role("option")
                .checked(on_)
                .label(if i.number.is_empty() {
                    i.text.clone()
                } else {
                    format!("{} {}", i.number, i.text)
                })
                // Not on hover: news can put another row under a pointer that rests.
                .on_pointer_move({
                    let pick = id.clone();
                    move |s: &mut State, _| s.ov = Some(Overlay::Palette { pick: pick.clone() })
                })
                .on_press(on(Act::PaletteRun(id)))
        }
    });
    let list = col()
        .key("palette-list")
        .max_h(height)
        .min_h(0.0)
        .px(6.0)
        .pt(LIST_PAD)
        .scroll(ScrollSpec::default())
        .role("listbox")
        .label("Results")
        .children(rows);
    dialog(
        s,
        size,
        "Search or run",
        600.0,
        col().pb(10.0).child(top).child(list),
    )
}

fn foot(s: &State) -> El {
    row()
        .px(12.0)
        .py(10.0)
        .gap(4.0)
        .items_center()
        .justify_end()
        .border_sides([1.0, 0.0, 0.0, 0.0], s.t.line)
}

fn peek(s: &State, size: (f32, f32), i: &Issue) -> El {
    let t = &s.t;
    let mut top = row()
        .gap(8.0)
        .items_center()
        .child(issue_ring(t, i))
        .child(number(t, i, BODY, t.ink3).test_id(".number"))
        .child(
            txt(
                i.st.name(),
                MEDIUM,
                status(t, i.st).map_or(t.ink2, |s| s.ink),
            )
            .test_id(".state"),
        )
        .child(gap())
        .test_id("peek-top");
    if let Some(p) = s.db.project(&i.project) {
        let name = txt(&p.name, BODY, t.ink3).test_id(".project");
        top = top.child(bead(t, p.bead)).child(name);
    }
    let top = top.child(prio(t, i.prio)).child(badge(s, &i.who));
    let mut body = pane("peek")
        .shrink()
        .px(20.0)
        .pt(18.0)
        .pb(20.0)
        .child(top)
        .child(
            para(&i.title, SECTION, t.ink)
                .mt(8.0)
                .role("heading")
                .test_id("peek-title"),
        );
    if let Some(x) = &i.stand {
        body = body.child(stand(s, x, false).mt(16.0));
    }
    body = body.child(para(&i.desc, BODY, t.ink2).mt(14.0).test_id("peek-desc"));
    if let Some(a) = i.act.iter().find(|a| a.say) {
        body = body.child(
            row()
                .mt(12.0)
                .py(6.0)
                .gap(10.0)
                .items_start()
                .child(row().h(20.0).items_center().child(badge(s, &a.who)))
                .child(para(&a.text, BODY, t.ink2).grow(1.0).w(0.0).min_w(0.0))
                .test_id("peek-comment"),
        );
    }
    let bar = foot(s)
        .py(8.0)
        .children(caps(t, "J"))
        .child(txt("Next", META, t.ink3).ml(2.0).test_id(".next"))
        .child(el().w(8.0))
        .children(caps(t, "K"))
        .child(txt("Previous", META, t.ink3).ml(2.0).test_id(".previous"))
        .child(gap())
        .test_id("peek-bar")
        .child(
            button(t, Kind::Quiet, None, "Close", "Space", Act::CloseOverlay).test_id("peek-close"),
        )
        .child(
            button(
                t,
                Kind::Secondary,
                None,
                "Open",
                "ret",
                Act::Open(i.id.clone()),
            )
            .key("peek-open")
            .test_id("peek-open"),
        );
    dialog(
        s,
        size,
        &format!("{} {}", i.number(), i.title),
        560.0,
        col().child(body).child(bar),
    )
}

fn menu(s: &State, m: &Menu) -> El {
    let t = &s.t;
    let mut e = col()
        .key("menu")
        .min_w(200.0)
        .max_w(300.0)
        .padding(4.0)
        .max_h(360.0)
        .scroll(ScrollSpec::default());
    if !m.title.is_empty() {
        e = e.child(cut(&m.title, META, t.ink3).px(8.0).pt(6.0).pb(4.0));
    }
    e = e.children(m.items.iter().enumerate().map(|(n, i)| {
        let mut r = row().h(32.0).px(8.0).gap(10.0).items_center().radius(6.0);
        r = if n == m.sel {
            r.fill(t.selected)
        } else {
            r.hover_fill(t.hover)
        };
        r = r
            .children(glyph(s, &i.glyph))
            .child(cut(&i.text, BODY, t.ink).grow(1.0));
        if i.on {
            r = r.child(ic(&icons::CHECK, 14.0, t.ink3));
        } else if n < 9 {
            r = r.child(txt((n + 1).to_string(), num(KEY), t.ink3));
        }
        r.key(format!("menu-{n}"))
            .role("menuitem")
            .checked(i.on)
            .label(&*i.text)
            .on_press(on(Act::MenuRun(n)))
    }));
    let e = overlay(t, e).role("menu").label(if m.title.is_empty() {
        "Menu".into()
    } else {
        m.title.clone()
    });
    grow(
        s,
        e.modal_tx(true, close)
            .anchored(m.anchor.clone(), Edge::Bottom, Align::Start, 4.0),
    )
}

/// Theme and accent. As wide as the sidebar, so the screen it changes stays in full view.
/// Each tile is drawn from the tokens of the theme it stands for.
fn theme(s: &State) -> El {
    let t = &s.t;
    let tile = |n: usize, th: Theme| {
        let p = Tokens::new(th, t.accent_name);
        let on_ = t.theme == th;
        let line = |w: f32, c, o: f32| el().h(2.0).w(w).radius(1.0).fill(c).opacity(o);
        let bg = match p.ground {
            Some([a, b]) => row().gradient(a, b),
            None => row().fill(p.canvas),
        };
        let pane = col()
            .grow(1.0)
            .px(5.0)
            .py(5.0)
            .gap(3.0)
            .radius(3.0)
            .fill(p.panel)
            .border(1.0, p.line2)
            .child(line(22.0, p.ink, 1.0))
            .child(line(14.0, p.ink3, 1.0))
            .child(
                el().size(12.0, 5.0)
                    .mt(1.0)
                    .radius(2.0)
                    .fill(p.accent.solid),
            );
        let preview = bg
            .size(60.0, 36.0)
            .radius(5.0)
            .clip_rounded(5.0)
            .py(4.0)
            .pr(4.0)
            .child(
                col()
                    .w(15.0)
                    .px(4.0)
                    .py(2.0)
                    .gap(3.0)
                    .children([1.0, 0.5, 0.5].map(|o| line(7.0, p.ink3, o))),
            )
            .child(pane)
            // The thumbnail's own edge, or a black theme vanishes in a black popover.
            .child(
                el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .radius(5.0)
                    .border(1.0, t.line2)
                    .inert(),
            );
        let mut e = row()
            .h(46.0)
            .pl(5.0)
            .pr(5.0)
            .gap(9.0)
            .items_center()
            .radius(8.0)
            .child(preview)
            .child(cut(th.name(), META_M, if on_ { t.ink } else { t.ink2 }).grow(1.0))
            .child(cap(t, Cap::T(&(n + 1).to_string()), false));
        e = if on_ {
            e.fill(t.selected).border(1.5, t.accent.mark)
        } else {
            e.hover_fill(t.hover)
        };
        let e = e
            .key(format!("theme-{}", th.id()))
            .role("radio")
            .checked(on_)
            .label(th.name());
        focusable(e.on_press(on(Act::Theme(th))), t)
    };
    let swatch = |a: Accent| {
        let on_ = t.accent_name == a;
        let mut c = el()
            .size(16.0, 16.0)
            .radius(8.0)
            .items_center()
            .justify_center()
            .fill(a.reference());
        if on_ {
            c = c.child(ic(&icons::TICK, 10.0, t.on));
        }
        let e = row()
            .h(28.0)
            .w(0.0)
            .grow(1.0)
            .items_center()
            .justify_center()
            .radius(6.0)
            .child(c);
        let e = if on_ {
            e.fill(t.selected)
        } else {
            e.hover_fill(t.hover)
        };
        let e = e
            .key(format!("accent-{}", a.name().to_lowercase()))
            .role("radio")
            .checked(on_)
            .label(a.name())
            .on_hover_change(move |s: &mut State, over, _| {
                if over {
                    s.accent_over = Some(a);
                } else if s.accent_over == Some(a) {
                    s.accent_over = None;
                }
            });
        focusable(e.on_press(on(Act::Accent(a))), t)
    };
    let named = s.accent_over.unwrap_or(t.accent_name);
    let e = col()
        .key("theme-popover")
        .w(204.0)
        .padding(7.0)
        .role("dialog")
        .label("Theme")
        .child(
            col().gap(2.0).role("radiogroup").label("Theme").children(
                Theme::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(n, th)| tile(n, th)),
            ),
        )
        .child(hair(t.line).my(7.0))
        .child(
            row()
                .px(6.0)
                .mb(4.0)
                .child(txt("Accent", META, t.ink3))
                .child(gap())
                .child(txt(named.name(), META_M, t.ink)),
        )
        .child(
            row()
                .role("radiogroup")
                .label("Accent")
                .children(Accent::ALL.map(swatch)),
        );
    let e = sheen(t, overlay(t, e)).raise().modal_tx(true, close);
    grow(s, e.pin(Some(8.0), None, None, Some(90.0)))
}

fn prop(s: &State, p: Prop, g: El, l: &str) -> El {
    let t = &s.t;
    let e = row()
        .h(26.0)
        .px(9.0)
        .gap(6.0)
        .items_center()
        .radius(6.0)
        .border(1.0, t.line)
        .hover_fill(t.hover);
    let e = e
        .child(g)
        .child(txt(l, META_M, t.ink2).test_id(".label"))
        .test_id(format!("new-{}", format!("{p:?}").to_lowercase()))
        .key(format!("new-{p:?}"))
        .role("button")
        .label(format!("{p:?}: {l}"));
    focusable(e.on_press(on(Act::DraftMenu(p))), t)
}
fn title_input(
    s: &State,
    key: &'static str,
    name: &'static str,
    hint: &'static str,
    done: Act,
) -> El {
    let t = &s.t;
    text_input(&s.draft.title, SECTION)
        .key(key)
        .test_id(key)
        .label(name)
        .placeholder(hint, t.ink3)
        .color(t.ink)
        .autofocus()
        .on_edit(|s: &mut State| &mut s.draft.title)
        .on_submit(on(done))
}
fn details(s: &State, name: &'static str, hint: &'static str, lines: f32) -> El {
    let t = &s.t;
    text_input(&s.draft.desc, CONTEXT)
        .key("new-details")
        .test_id("new-details")
        .label(name)
        .placeholder(hint, t.ink3)
        .color(t.ink)
        .wrap()
        .return_inserts_newline(true)
        .min_h(22.0 * lines)
        .mt(8.0)
        .on_edit(|s: &mut State| &mut s.draft.desc)
}
fn new_issue(s: &State, size: (f32, f32)) -> El {
    let t = &s.t;
    let d = &s.draft;
    let project = s.db.project(&d.project);
    let props = row()
        .mt(8.0)
        .gap(6.0)
        .child(prop(
            s,
            Prop::Project,
            project_bead(s, &d.project),
            project.map_or("No project", |p| &p.name),
        ))
        .child(prop(
            s,
            Prop::Priority,
            prio(t, d.prio),
            PRIORITY[d.prio as usize],
        ))
        .child(prop(s, Prop::Who, badge(s, &d.who), s.db.name(&d.who)));
    let body = col()
        .px(20.0)
        .pt(18.0)
        .pb(14.0)
        .child(title_input(
            s,
            "new-title",
            "Title",
            "What needs to happen?",
            Act::Create,
        ))
        .child(details(s, "Details", "Details", 3.0))
        .child(props);
    let bar = foot(s)
        .child(
            button(t, Kind::Quiet, None, "Cancel", "", Act::CloseOverlay).test_id("dialog-cancel"),
        )
        .child(
            button(t, Kind::Primary, None, "Create issue", "ret", Act::Create)
                .test_id("dialog-create"),
        );
    dialog(s, size, "New issue", 560.0, col().child(body).child(bar))
}
fn new_project(s: &State, size: (f32, f32)) -> El {
    let t = &s.t;
    let d = &s.draft;
    let date = if d.target.is_empty() {
        "No date"
    } else {
        &d.target
    };
    let props = row()
        .mt(8.0)
        .gap(6.0)
        .child(prop(s, Prop::Lead, badge(s, &d.lead), s.db.name(&d.lead)))
        .child(prop(
            s,
            Prop::Target,
            ic(&icons::CALENDAR, 14.0, t.ink3),
            date,
        ));
    let body = col()
        .px(20.0)
        .pt(18.0)
        .pb(14.0)
        .child(title_input(
            s,
            "newp-title",
            "Name",
            "Project name",
            Act::CreateProject,
        ))
        .child(details(s, "Goal", "What is true when it is done?", 2.0))
        .child(props);
    let bar = foot(s)
        .child(
            button(t, Kind::Quiet, None, "Cancel", "", Act::CloseOverlay).test_id("dialog-cancel"),
        )
        .child(
            button(
                t,
                Kind::Primary,
                None,
                "Create project",
                "ret",
                Act::CreateProject,
            )
            .test_id("dialog-create"),
        );
    dialog(s, size, "New project", 560.0, col().child(body).child(bar))
}
fn reference<'a>(db: &'a Db, field: &str, id: &str) -> Option<&'a str> {
    let matches = |r: &Option<Remote>| r.as_ref().is_some_and(|r| r.id == id);
    match field {
        "owner" | "lead_id" | "assignee" => Some(
            db.who
                .iter()
                .find(|p| matches(&p.remote))
                .map_or("somebody you cannot see", |p| p.name.as_str()),
        ),
        "project" => Some(
            db.projects
                .iter()
                .find(|p| matches(&p.remote))
                .map_or("a project you cannot see", |p| p.name.as_str()),
        ),
        "contact" => Some(
            db.contact(id)
                .map_or("a contact you cannot see", |c| c.name.as_str()),
        ),
        "next" => Some(
            db.issues
                .iter()
                .find(|i| matches(&i.remote))
                .map_or("a step you cannot see", |i| i.title.as_str()),
        ),
        _ => None,
    }
}

fn comparison(db: &Db, field: &str, now: &serde_json::Value, mine: &serde_json::Value) -> String {
    let label = match field {
        "health" => "Status",
        "goal" => "Goal",
        "title" => "Title",
        "purpose" => "Purpose",
        "name" => "Name",
        "slug" => "Slug",
        "tier" => "Tier",
        "side" => "Side",
        "lead_id" => "Lead",
        "start_date" => "Start date",
        "target_date" => "Target date",
        "archived" => "Archived",
        "stage" => "Stage",
        "email" => "Email",
        "phone" => "Phone",
        "company" => "Company",
        "text" => "Note",
        "at" => "Date",
        "attendees" => "Attendees",
        "kind" => "Type",
        "project" => "Project",
        "contact" => "Contact",
        "scope" => "Visibility",
        "owner" => "Owner",
        "next" => "Next step",
        _ => field,
    };
    let show = |v: &serde_json::Value| -> String {
        match v {
            serde_json::Value::Null => "empty".into(),
            serde_json::Value::Bool(b) => if *b { "yes" } else { "no" }.into(),
            serde_json::Value::Array(a) => a
                .iter()
                .filter_map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            serde_json::Value::String(s) if field == "health" => Health::SET
                .into_iter()
                .find(|h| h.wire() == s)
                .unwrap_or(Health::Unknown)
                .name()
                .into(),
            serde_json::Value::String(s) if field == "stage" => Stage::ALL
                .into_iter()
                .find(|t| t.wire() == s)
                .map_or(s.as_str(), |t| t.name())
                .into(),
            serde_json::Value::String(s) if matches!(field, "start_date" | "target_date") => s
                .parse::<chrono::NaiveDate>()
                .map_or_else(|_| s.clone(), |d| d.format("%b %-d %Y").to_string()),
            serde_json::Value::String(s) if field == "at" => {
                chrono::DateTime::parse_from_rfc3339(s).map_or_else(
                    |_| s.clone(),
                    |d| {
                        d.with_timezone(&chrono::Local)
                            .format("%b %-d %Y, %H:%M")
                            .to_string()
                    },
                )
            }
            serde_json::Value::String(s) => reference(db, field, s).unwrap_or(s).to_owned(),
            _ => v.to_string(),
        }
    };
    format!("{label}: now {}, yours {}", show(now), show(mine))
}

fn conflict(s: &State, size: (f32, f32), p: &Conflict) -> El {
    let t = &s.t;
    // A sync between pointer down and pointer up can retire a question.
    // Bind both the control and the answer to the version that was drawn.
    let choice = |id: &str, kind: Kind, label: &str, act: Act| {
        let drawn = drawn_conflict(s);
        let run = on(act);
        button_press(t, kind, None, label, "", move |s, tx| {
            if drawn_conflict(s) == drawn {
                run(s, tx);
            }
        })
        .key(format!("{id}-{}", p.key))
    };
    if let Some(question) = p.delivery {
        let resend = question == DeliveryQuestion::Resend;
        let heading = if resend {
            "Was this undone?"
        } else {
            "Check the change you wanted to undo"
        };
        let reason = if resend {
            "The connection ended before Zack got an answer. If you still see it, undo it again."
        } else {
            "Zack lost the receipt and cannot undo this change automatically. Check the current version and edit it if needed."
        };
        let detail = if p.op == "event.undo" {
            p.before
                .as_ref()
                .and_then(serde_json::Value::as_str)
                .map_or_else(
                    || "Undo a previous change".to_owned(),
                    |text| format!("Undo this change\n{text}"),
                )
        } else {
            p.draft_text()
                .unwrap_or_else(|| "Check your last change in the workspace.".into())
        };
        let body = pane("delivery-text")
            .max_h(size.1 * 0.52)
            .px(20.)
            .pt(18.)
            .pb(14.)
            .gap(8.)
            .child(para(heading, SECTION, t.ink))
            .child(para(reason, BODY, t.ink3))
            .child(para(detail, SECTION, t.ink));
        let mut bar = foot(s).child(choice(
            "keep",
            Kind::Quiet,
            if resend {
                "It is already undone"
            } else {
                "Close"
            },
            Act::CloseOverlay,
        ));
        if resend {
            bar = bar.child(choice(
                "retry",
                Kind::Primary,
                "Undo again",
                Act::Retry(p.key.clone()),
            ));
        }
        return dialog(s, size, heading, 560., col().child(body).child(bar));
    }
    let patch = &p.input["patch"];
    let current =
        s.db.issues
            .iter()
            .find(|i| i.remote.as_ref().is_some_and(|r| p.input["id"] == r.id));
    let row = s.live.as_ref().and_then(|live| live.current(p));
    let name = |field: &str| {
        row.and_then(|r| r[field].as_str())
            .or_else(|| p.before.as_ref().and_then(|b| b[field].as_str()))
            .or_else(|| p.input[field].as_str())
    };
    let subject = match p.op.as_str() {
        "project.save" | "contact.save" => name("name").map(String::from),
        "page.save" => name("title").map(String::from),
        "note.save" => name("contact")
            .and_then(|id| reference(&s.db, "contact", id))
            .map(|name| format!("Note for {name}")),
        "request.answer" | "request.stop" => row.and_then(|r| {
            [
                &r["body"]["question"],
                &r["body"]["need"],
                &r["body"]["instruction"],
                &r["card"]["summary"],
            ]
            .into_iter()
            .find_map(|v| v.as_str())
            .map(String::from)
        }),
        "proposal.resolve" => row
            .and_then(|r| {
                [
                    &r["input"]["fields"]["title"],
                    &r["input"]["patch"]["title"],
                    &r["input"]["title"],
                ]
                .into_iter()
                .find_map(|v| v.as_str())
                .map(String::from)
            })
            .or_else(|| current.map(|i| i.title.clone())),
        _ => current.map(|i| format!("{}  {}", i.id, i.title)),
    };
    let missing = (p.is_save() && row.is_none()) || (p.op == "issue.update" && current.is_none());
    let archived = p.archived(s);
    let settled = p.settled(s);
    let title = if settled.is_some() {
        "Current status"
    } else if p.decision.is_some() {
        "Check your decision"
    } else {
        "Edit not saved"
    };
    let heading = subject.map_or_else(|| title.to_owned(), |name| format!("{name} · {title}"));
    let mut body = pane("conflict-text")
        .max_h(size.1 * 0.52)
        .px(20.)
        .pt(18.)
        .pb(14.)
        .gap(8.)
        .child(para(heading.as_str(), SECTION, t.ink));
    let mut bar = foot(s).child(choice(
        "keep",
        Kind::Quiet,
        if missing || archived || settled.is_some() {
            "Close"
        } else {
            "Keep current"
        },
        Act::CloseOverlay,
    ));
    if let (Some(state), Some(record)) = (settled, row) {
        let by = if p.op == "proposal.resolve" && matches!(state, "accepted" | "rejected") {
            record["reviewer"].as_str()
        } else if record["kind"] != "handoff"
            && matches!(state, "answered" | "approved" | "rejected")
        {
            record["to"].as_str()
        } else {
            None
        };
        let person = by.and_then(|id| {
            s.db.who
                .iter()
                .find(|w| w.remote.as_ref().is_some_and(|r| r.id == id))
        });
        let outcome = match state {
            "changed_target" => "The original changed. Ask for an updated proposal.",
            "accepted" | "approved" => "Approved",
            "rejected" => "Rejected",
            "answered" => "Answered",
            "expired" => "Expired",
            "released" => "Released",
            "delivered" => "Delivered",
            "withdrawn" => "Withdrawn",
            "revoked" => "Revoked",
            _ => unreachable!(),
        };
        let outcome = person.map_or_else(
            || outcome.to_owned(),
            |person| format!("{outcome} by {}", person.name),
        );
        body = body.child(para(outcome, SECTION, t.ink));
        if let Some(answer) = record["outcome"]["text"].as_str() {
            body = body.child(para(answer, SECTION, t.ink));
        }
    } else if let Some(message) = &p.decision {
        body = body.child(para(message.as_str(), BODY, t.ink3));
    }
    if p.has_command() {
        body = body.child(para("Renew the backlog deadline", SECTION, t.ink));
    }
    let draft = p.copy_text(s);
    // Also when somebody else was faster: closing would lose the own words.
    if draft.is_some() {
        bar = bar.child(choice("copy", Kind::Quiet, "Copy draft", Act::CopyDraft));
    }
    if missing {
        let why = if p.create_again(s) {
            bar = bar.child(choice(
                "retry",
                Kind::Primary,
                "Create again",
                Act::Retry(p.key.clone()),
            ));
            "The workspace was restored. Create this draft in the restored workspace?"
        } else if p.input["expected"] == "0" {
            if draft.is_some() {
                "Could not create it. Copy your draft to try again."
            } else {
                "Could not create it."
            }
        } else {
            "It is not there any more."
        };
        body = body.child(para(why, BODY, t.ink3));
        if let Some(text) = draft {
            body = body.child(para(text, SECTION, t.ink));
        }
        return dialog(s, size, &heading, 560., col().child(body).child(bar));
    }
    if p.op != "issue.update" || (patch.get("title").is_none() && patch.get("body").is_none()) {
        let changes = p.remaining(s);
        let can_retry = settled.is_none()
            && !archived
            && (!p.is_save() || changes.as_ref().is_some_and(|fields| !fields.is_empty()));
        if archived {
            let why = match p.op.as_str() {
                "project.save" => "This project was archived.",
                "contact.save" => "This contact was removed from the project.",
                _ => "This note was removed.",
            };
            body = body.child(para(why, BODY, t.ink3));
        }
        if let (Some(fields), Some(row)) = (changes, row) {
            if fields.is_empty() {
                body = body.child(para("Waiting for sync…", BODY, t.ink3));
            }
            if can_retry && p.before.is_none() {
                body = body.child(para(
                    "The original version is unavailable. Use mine applies only the differences below.",
                    BODY,
                    t.ink3,
                ));
            }
            for (key, mine) in fields {
                if key == "markdown" || key == "text" {
                    let label = if key == "text" {
                        "Current note"
                    } else {
                        "Current page"
                    };
                    body = body
                        .child(para(label, BODY, t.ink3))
                        .child(para(row[&key].as_str().unwrap_or_default(), SECTION, t.ink))
                        .child(para("Your draft", BODY, t.ink3))
                        .child(para(mine.as_str().unwrap_or_default(), SECTION, t.ink));
                } else if p.op == "contact.save" && key == "archived" && mine == true {
                    body = body.child(para("Remove from project", SECTION, t.ink));
                } else if p.op == "contact.save" && key == "scope" {
                    let action = if mine == "private" {
                        "Make private"
                    } else {
                        "Share with everyone"
                    };
                    body = body.child(para(action, SECTION, t.ink));
                } else {
                    body = body.child(para(
                        comparison(&s.db, &key, &row[&key], &mine),
                        SECTION,
                        t.ink,
                    ));
                }
            }
        } else if let Some(text) = draft {
            let label = if p.op == "request.answer" {
                "Your answer"
            } else {
                "Your draft"
            };
            body = body
                .child(para(label, BODY, t.ink3))
                .child(para(text, SECTION, t.ink));
        } else {
            // Several writes can be refused by a single restore. Give each
            // one a decision, even if it has no editable text.
            let action = match p.op.as_str() {
                "issue.transition" => format!(
                    "Change status to {}",
                    p.input["status"]
                        .as_str()
                        .and_then(Stored::parse)
                        .map_or("another status", |s| s.plain().name())
                ),
                "issue.update" if patch["priority"].is_string() => format!(
                    "Change priority to {}",
                    patch["priority"].as_str().unwrap_or_default()
                ),
                "issue.update" if patch.get("assignee").is_some() => "Change assignee".into(),
                "issue.update" if p.has_command() => String::new(),
                "issue.update" => "Change project".into(),
                "issue.relate" if p.input["relation"] == "blocks" && p.input["remove"] != true => {
                    let target = p.input["to"]
                        .as_str()
                        .and_then(|id| reference(&s.db, "next", id))
                        .unwrap_or("another issue");
                    format!("Block {target}")
                }
                "issue.relate" => "Link issues".into(),
                "event.undo" => "Undo a change".into(),
                "view.save" => "Save view".into(),
                "proposal.resolve" if p.input["decision"] == "reject" => "Reject proposal".into(),
                "proposal.resolve" => "Approve proposal".into(),
                "request.answer" => match p.input["reply"]["type"].as_str() {
                    Some("snooze") => "Snooze request",
                    Some("approve") => "Approve handoff",
                    Some("reject") => "Reject handoff",
                    Some("release_without_key") => "Release handoff without a key",
                    Some("release_with_key") => "Release handoff with a key",
                    _ => "Answer request",
                }
                .into(),
                "request.stop" => "Stop request".into(),
                "key.grant" => "Review access request".into(),
                "key.extend" => "Extend access".into(),
                "key.revoke" => "Revoke access".into(),
                _ => "Retry unsaved change".into(),
            };
            if !p.has_command() && p.decision.is_none() && p.decision_kind().is_none() {
                body = body.child(para("Workspace restored", BODY, t.ink3));
            }
            if !action.is_empty() {
                if settled.is_some() {
                    body = body.child(para("Your choice", BODY, t.ink3));
                }
                body = body.child(para(action, SECTION, t.ink));
            }
        }
        if can_retry {
            let label = if p.op == "page.save" || (p.is_save() && p.before.is_none()) {
                "Use mine"
            } else {
                "Retry"
            };
            bar = bar.child(choice(
                "retry",
                Kind::Primary,
                label,
                Act::Retry(p.key.clone()),
            ));
        }
        return dialog(s, size, &heading, 560., col().child(body).child(bar));
    }
    for (field, label) in [("title", "title"), ("body", "description")] {
        if let Some(mine) = patch[field].as_str() {
            let theirs = current.map(|i| {
                if field == "title" {
                    i.title.as_str()
                } else {
                    i.desc.as_str()
                }
            });
            body = body
                .child(para(format!("Current {label}"), BODY, t.ink3))
                .child(para(theirs.unwrap_or("Waiting for sync…"), SECTION, t.ink))
                .child(para(format!("Your {label}"), BODY, t.ink3))
                .child(para(mine, SECTION, t.ink));
        }
    }
    bar = bar.child(choice(
        "retry",
        Kind::Primary,
        "Use mine",
        Act::Retry(p.key.clone()),
    ));
    dialog(s, size, &heading, 560., col().child(body).child(bar))
}

fn evidence(s: &State, size: (f32, f32)) -> El {
    let t = &s.t;
    let source = text_input(&s.source_ref, SECTION)
        .key("proof-source")
        .label("Source")
        .placeholder("Source, e.g. Z-1 or wiki:notes", t.ink3)
        .color(t.ink)
        .autofocus()
        .on_edit(|s: &mut State| &mut s.source_ref);
    let note = text_input(&s.evidence, BODY)
        .key("proof-note")
        .label("Evidence")
        .placeholder("What supports this change?", t.ink3)
        .color(t.ink)
        .wrap()
        .on_edit(|s: &mut State| &mut s.evidence)
        .on_submit(on(Act::SubmitEvidence));
    let body = col()
        .px(20.)
        .pt(18.)
        .pb(14.)
        .gap(14.)
        .child(source)
        .child(note)
        .child(para(
            "This profile is an agent. Changes may need human review.",
            BODY,
            t.ink3,
        ));
    let bar = foot(s)
        .child(button(
            t,
            Kind::Quiet,
            None,
            "Cancel",
            "",
            Act::CloseOverlay,
        ))
        .child(button(
            t,
            Kind::Primary,
            None,
            "Send",
            "ret",
            Act::SubmitEvidence,
        ));
    dialog(s, size, "Add evidence", 560., col().child(body).child(bar))
}

fn question(s: &State, size: (f32, f32), issue: &str) -> El {
    let t = &s.t;
    let id = issue.to_string();
    let input = text_input(&s.question, SECTION)
        .key("question-input")
        .label("Question")
        .placeholder("What do you need to decide?", t.ink3)
        .color(t.ink)
        .wrap()
        .autofocus()
        .on_edit(|s: &mut State| &mut s.question)
        .on_submit(on(Act::Ask(id.clone())));
    let note = para(
        format!("{issue} waits in your inbox until you answer."),
        BODY,
        t.ink3,
    )
    .mt(6.0);
    let bar = foot(s)
        .child(button(
            t,
            Kind::Quiet,
            None,
            "Cancel",
            "",
            Act::CloseOverlay,
        ))
        .child(button(t, Kind::Primary, None, "Ask", "ret", Act::Ask(id)));
    let body = col().px(20.0).pt(18.0).pb(14.0).child(input).child(note);
    dialog(s, size, "Needs you", 560.0, col().child(body).child(bar))
}

/// For people whose workspace is not on the usual server.
fn connect(s: &State, size: (f32, f32)) -> El {
    let t = &s.t;
    let server = text_input(&s.server, BODY.lh(20.0))
        .key("server")
        .test_id("server")
        .label("Server")
        .placeholder(SERVER, t.ink3)
        .color(t.ink)
        .autofocus()
        .on_edit(|s: &mut State| &mut s.server)
        .on_submit(on(Act::SignIn));
    let body = col()
        .px(20.0)
        .pt(18.0)
        .pb(16.0)
        .gap(8.0)
        .child(
            txt("Use another server", SECTION, t.ink)
                .role("heading")
                .test_id("connect-title"),
        )
        .child(para("Your team can tell you its address.", BODY, t.ink2).test_id("connect-intro"))
        .child(field(t, server, s.server.focused));
    let bar = foot(s)
        .child(
            button(t, Kind::Quiet, None, "Cancel", "", Act::CloseOverlay).test_id("dialog-cancel"),
        )
        .child(
            button(t, Kind::Primary, None, "Sign in", "ret", Act::SignIn)
                .test_id("connect-sign-in"),
        );
    dialog(
        s,
        size,
        "Use another server",
        420.0,
        col().child(body).child(bar),
    )
}

fn shortcuts(s: &State, size: (f32, f32)) -> El {
    let t = &s.t;
    let group = |(title, rows): (&str, &[(&str, &str)])| {
        col()
            .w(0.0)
            .grow(1.0)
            .child(txt(title, MEDIUM, t.ink).mb(6.0).test_id("shortcut-group"))
            .children(rows.iter().map(|(l, k)| {
                row()
                    .h(28.0)
                    .gap(4.0)
                    .items_center()
                    .child(txt(*l, BODY, t.ink2).grow(1.0))
                    .children(caps(t, k))
                    .test_id("shortcut")
            }))
    };
    let both = |a, b| row().gap(40.0).child(group(a)).child(group(b));
    let pair = |a: usize| both(KEYS[a], KEYS[a + 1]);
    let [write, blocks] = super::wiki::KEYS;
    let wiki = (s.screen == Screen::Wiki).then(|| both(write, blocks));
    let body = pane("shortcuts")
        .shrink()
        .px(24.0)
        .py(20.0)
        .gap(20.0)
        .children(wiki)
        .child(pair(0))
        .child(pair(2));
    dialog(s, size, "Keyboard shortcuts", 680.0, body)
}

/// Who does what right now. People and agents, waiting ones first.
pub fn team(s: &State) -> El {
    let t = &s.t;
    let d = &s.db;
    let line = |who: &str, on_: &str, act: Option<Act>| {
        let what = d
            .issue(on_)
            .map(|i| format!("{} {}", i.number(), i.title))
            .unwrap_or_default();
        let e = row()
            .h(40.0)
            .px(14.0)
            .gap(10.0)
            .items_center()
            .child(badge(s, who))
            .child(txt(d.name(who), MEDIUM, t.ink).test_id(".name"))
            .child(cut(&what, num(BODY), t.ink3).grow(1.0).test_id(".what"))
            .test_id("team-line");
        match act {
            Some(a) => {
                let e = e
                    .hover_fill(t.hover)
                    .role("button")
                    .label(format!("{}, {what}", d.name(who)));
                focusable(e.on_press(on(a)), t)
            }
            None => e,
        }
    };
    let agents = |st: AgentState| {
        d.agents
            .iter()
            .filter(|a| a.state == st)
            .map(|a| {
                let act = match st {
                    _ if a.on.is_empty() => None,
                    AgentState::Waiting => Some(Act::Answer(a.on.clone())),
                    _ => Some(Act::Open(a.on.clone())),
                };
                line(&a.id, &a.on, act)
            })
            .collect::<Vec<_>>()
    };
    let mut working = agents(AgentState::Working);
    working.extend(
        d.who
            .iter()
            .filter(|w| w.human && w.id != d.me)
            .filter_map(|w| {
                let i = d
                    .issues
                    .iter()
                    .find(|i| i.who == w.id && i.st == St::Working)?;
                Some(line(&w.id, &i.id, Some(Act::Open(i.id.clone()))))
            }),
    );
    let mut e = col()
        .key("team")
        .w(320.0)
        .max_h(630.0)
        .py(6.0)
        .scroll(ScrollSpec::default())
        .role("dialog")
        .label("Team");
    for (title, rows) in [
        ("Waiting for you", agents(AgentState::Waiting)),
        ("Working", working),
        ("Handing off", agents(AgentState::HandingOff)),
        ("Idle", agents(AgentState::Idle)),
    ] {
        if !rows.is_empty() {
            e = e
                .child(
                    txt(title, META, t.ink3)
                        .px(14.0)
                        .pt(8.0)
                        .pb(4.0)
                        .test_id("team-group"),
                )
                .children(rows);
        }
    }
    let e = overlay(t, e).raise().modal_tx(true, |s: &mut State, tx| {
        if s.team {
            s.run(Act::Team, tx);
        }
    });
    grow(s, e.pin(Some(8.0), None, None, Some(58.0)))
}

pub fn toast(s: &State) -> Option<El> {
    let t = &s.t;
    let x = s.toast.as_ref()?;
    let mut e = row()
        .min_h(44.0)
        .max_w(520.0)
        .py(6.0)
        .pl(14.0)
        .pr(6.0)
        .gap(10.0)
        .items_center();
    // What it says is said once, so it wraps and is never cut.
    let words = para(&*x.text, MEDIUM, t.ink).min_w(0.0).shrink().py(6.0);
    e = e.child(words.test_id(".text"));
    e = match &x.act {
        ToastAct::None => e.pr(14.0),
        ToastAct::Undo => e.child(
            button(t, Kind::Quiet, None, "Undo", "Z", Act::Undo { sure: true }).test_id(".action"),
        ),
        ToastAct::Vault => {
            let open = micro(t, "Open Vault", "Open Vault".into(), Act::OpenVault);
            e.pr(11.0).gap(12.0).child(open.test_id(".action"))
        }
        ToastAct::Page(p) => {
            let open = micro(t, "Open page", "Open page".into(), Act::OpenPage(p.clone()));
            e.pr(11.0).gap(12.0).child(open.test_id(".action"))
        }
        ToastAct::Lost(p) => {
            let act = Act::Wiki(crate::state::wiki::Do::Lost(p.clone()));
            let open = micro(t, "Show my text", "Show my text".into(), act);
            e.pr(11.0).gap(12.0).child(open.test_id(".action"))
        }
        ToastAct::Comment(id) => e.child(
            button(
                t,
                Kind::Quiet,
                None,
                "Edit",
                "",
                Act::EditComment(id.clone()),
            )
            .test_id(".action"),
        ),
        ToastAct::Retry(k) => e.child(
            button(t, Kind::Quiet, None, "Retry", "", Act::Retry(k.clone())).test_id(".action"),
        ),
    };
    // Above the comment field and the selection bar.
    let lift = s.open.is_some() || (!s.sel.is_empty() && s.is_list() && !s.is_board());
    let e = overlay(t, e)
        .key("toast")
        .test_id("toast")
        .role("status")
        .label(&*x.text)
        .paint_order(40);
    let e = e.pin(None, None, Some(20.0), Some(if lift { 84.0 } else { 20.0 }));
    let rise = Transition::asymmetric(
        Transition::offset(0.0, 8.0).combined(Transition::opacity()),
        Transition::none(),
    );
    Some(e.transition(if s.pointer { rise } else { Transition::none() }))
}
