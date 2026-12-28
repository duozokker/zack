//! Everything that floats: palette, peek, menus, theme, dialogs, team, toast.
use super::inspector::stand;
use super::widgets::*;
use super::{capture, new_issue, palette, plan, props};
use crate::icons;
use crate::model::*;
use crate::state::*;
use crate::theme::{Accent, Theme, Tokens};
use rune::{Align, El, ScrollSpec, Side as Edge, col, el, row, secret_input, text_input};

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

/// A press outside. Esc goes through `keys.rs`.
pub(super) fn close(s: &mut State, tx: &mut rune::Tx) {
    tx.instant();
    s.run(Act::CloseOverlay, tx);
}
fn layer(size: (f32, f32), e: El) -> El {
    el().key("layer")
        .absolute(0.0, 0.0)
        .size(size.0, size.1)
        .raise()
        .child(e)
}
/// Centered dialog over the scrim, 14 % from the top.
pub(super) fn dialog(s: &State, size: (f32, f32), name: &str, w: f32, body: El) -> El {
    let t = &s.t;
    // The clip sits inside the shell, so it never cuts the shell's top edge.
    let body = col()
        .key("dialog")
        .w(w.min(size.0 - 32.0))
        .child(body.max_h((size.1 * 0.72).round()).clip_rounded(12.0))
        .role("dialog")
        .label(name.to_string())
        .modal_tx(true, close);
    let scrim = col()
        .absolute(0.0, 0.0)
        .size(size.0, size.1)
        .pt((size.1 * 0.14).round())
        .items_center()
        .fill(t.scrim)
        .child(sheen(t, overlay(t, body)));
    layer(size, scrim)
}

/// What floats, from the bottom up. A menu hangs on a chip of the dialog it was opened from, so that
/// dialog stays underneath.
pub fn view(s: &State, size: (f32, f32)) -> Vec<El> {
    match &s.ov {
        Some(Overlay::Menu(m)) => match m.back.as_deref().and_then(|b| sheet(s, size, b)) {
            Some(under) => vec![under, menu(s, m).raise()],
            None => vec![menu(s, m)],
        },
        Some(o) => sheet(s, size, o).into_iter().collect(),
        None => vec![],
    }
}
fn sheet(s: &State, size: (f32, f32), ov: &Overlay) -> Option<El> {
    Some(match ov {
        Overlay::Palette { .. } => palette::view(s, size),
        Overlay::Peek { id } => peek(s, size, s.db.issue(id)?),
        Overlay::Menu(m) => menu(s, m),
        Overlay::Theme => theme(s),
        Overlay::NewIssue => dialog(s, size, "New issue", 560.0, new_issue::view(s)),
        Overlay::Capture => dialog(s, size, "Quick capture", 560.0, capture::view(s)),
        Overlay::Props(x) => props::sheet(s, size, x),
        Overlay::Plan(x) => plan::sheet(s, x),
        Overlay::NewProject => new_project(s, size),
        Overlay::AddKey { col } => add_key(s, size, col),
        Overlay::Keys => shortcuts(s, size),
        Overlay::Connect => connect(s, size),
        Overlay::Conflict(p) => conflict(s, size, p),
        Overlay::Evidence => evidence(s, size),
        Overlay::Question { issue } => question(s, size, issue),
    })
}

pub(super) fn foot(s: &State) -> El {
    row()
        .px(20.0)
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
        .child(number(t, i, BODY, t.ink3))
        .child(txt(
            i.st.name(),
            MEDIUM,
            status(t, i.st).map_or(t.ink2, |s| s.ink),
        ))
        .child(gap());
    if let Some(p) = s.db.project(&i.project) {
        top = top.child(bead(t, p.bead)).child(txt(&p.name, BODY, t.ink3));
    }
    let top = top.child(prio(t, i.prio)).child(badge(s, &i.who));
    let mut body = pane("peek")
        .shrink()
        .px(20.0)
        .pt(18.0)
        .pb(20.0)
        .child(top)
        .child(para(&i.title, SECTION, t.ink).mt(8.0).role("heading"));
    if let Some(x) = &i.stand {
        body = body.child(stand(s, x, false).mt(16.0));
    }
    body = body.child(para(&i.desc, BODY, t.ink2).mt(14.0));
    if let Some(a) = i.act.iter().find(|a| a.say) {
        body = body.child(
            row()
                .mt(12.0)
                .py(6.0)
                .gap(10.0)
                .items_start()
                .child(row().h(20.0).items_center().child(badge(s, &a.who)))
                .child(para(&a.text, BODY, t.ink2).grow(1.0).w(0.0).min_w(0.0)),
        );
    }
    let bar = foot(s)
        .py(8.0)
        .children(caps(t, "J"))
        .child(low(txt("Next", META, t.ink3)).ml(2.0))
        .child(el().w(8.0))
        .children(caps(t, "K"))
        .child(low(txt("Previous", META, t.ink3)).ml(2.0))
        .child(gap())
        .child(button(
            t,
            Kind::Quiet,
            None,
            "Close",
            "Space",
            Act::CloseOverlay,
        ))
        .child(
            button(
                t,
                Kind::Secondary,
                None,
                "Open",
                "ret",
                Act::Open(i.id.clone()),
            )
            .key("peek-open"),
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
    let e = col()
        .key("menu")
        .min_w(200.0)
        .max_w(300.0)
        .padding(4.0)
        .max_h(440.0)
        .scroll(ScrollSpec::default());
    let mut held = col();
    if !m.title.is_empty() {
        held = held.child(txt(&m.title, META, t.ink3).px(8.0).pt(6.0).pb(4.0));
    }
    held = held.children(m.items.iter().enumerate().map(|(n, i)| {
        let mut r = row().h(32.0).px(8.0).gap(10.0).items_center().radius(6.0);
        r = if n == m.sel {
            r.fill(t.selected)
        } else {
            r.hover_fill(t.hover).held(t.pressed)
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
    let e = e.child(motion::pop(s.pointer, held, motion::Corner::TopLeft));
    let e = overlay(t, e).role("menu").label(if m.title.is_empty() {
        "Menu".into()
    } else {
        m.title.clone()
    });
    e.modal_tx(true, close)
        .anchored(m.anchor.clone(), Edge::Bottom, Align::Start, 4.0)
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
            .on_hover_change(move |s: &mut State, over, tx| {
                tx.instant();
                if over {
                    s.accent_over = Some(a);
                } else if s.accent_over == Some(a) {
                    s.accent_over = None;
                }
            });
        focusable(e.on_press(on(Act::Accent(a))), t)
    };
    let named = s.accent_over.unwrap_or(t.accent_name);
    let held = col()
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
        )
        .child(hair(t.line).my(7.0))
        .child(focusable(
            row()
                .key("sounds")
                .h(28.0)
                .px(6.0)
                .gap(8.0)
                .items_center()
                .radius(6.0)
                .hover_fill(t.hover)
                .held(t.pressed)
                .child(checkbox(t, s.sounds))
                .child(txt("Sounds", META_M, t.ink2))
                .child(gap())
                .child(cap(t, Cap::T("S"), false))
                .role("checkbox")
                .checked(s.sounds)
                .label("Sounds")
                .on_press(on(Act::Sounds)),
            t,
        ));
    let e = col()
        .key("theme-popover")
        .w(204.0)
        .padding(7.0)
        .role("dialog")
        .label("Theme")
        .child(motion::pop(s.pointer, held, motion::Corner::BottomLeft));
    sheen(t, overlay(t, e))
        .raise()
        .modal_tx(true, close)
        .pin(Some(8.0), None, None, Some(90.0))
}

pub(super) fn prop(s: &State, p: Prop, g: El, l: &str) -> El {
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
        .child(txt(l, META_M, t.ink2))
        .key(format!("new-{p:?}"))
        .role("button")
        .label(format!("{p:?}: {l}"));
    focusable(e.on_press(on(Act::DraftMenu(p))), t)
}
pub(super) fn title_input(
    s: &State,
    key: &'static str,
    name: &'static str,
    hint: &'static str,
    done: Act,
) -> El {
    let t = &s.t;
    text_input(&s.draft.title, SECTION)
        .key(key)
        .label(name)
        .placeholder(hint, t.ink3)
        .color(t.ink)
        .autofocus()
        .on_edit(|s: &mut State| &mut s.draft.title)
        .on_submit(on(done))
}
pub(super) fn details(s: &State, name: &'static str, hint: &'static str, lines: f32) -> El {
    let t = &s.t;
    text_input(&s.draft.desc, CONTEXT)
        .key("new-details")
        .label(name)
        .placeholder(hint, t.ink3)
        .color(t.ink)
        .wrap()
        .return_inserts_newline(true)
        .min_h(22.0 * lines)
        .mt(8.0)
        .on_edit(|s: &mut State| &mut s.draft.desc)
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
            "Create project",
            "ret",
            Act::CreateProject,
        ));
    dialog(s, size, "New project", 560.0, col().child(body).child(bar))
}
fn conflict(s: &State, size: (f32, f32), p: &crate::store::Pending) -> El {
    let t = &s.t;
    let patch = &p.input["patch"];
    let current =
        s.db.issues
            .iter()
            .find(|i| i.remote.as_ref().is_some_and(|r| p.input["id"] == r.id));
    let heading = if current
        .and_then(|i| i.remote.as_ref())
        .is_some_and(|r| r.rev != p.base_rev)
    {
        "This issue changed"
    } else {
        "Edit not saved"
    };
    let mut body = pane("conflict-text")
        .max_h(size.1 * 0.52)
        .px(20.)
        .pt(18.)
        .pb(14.)
        .gap(8.)
        .child(para(heading, SECTION, t.ink));
    let mut bar = foot(s).child(button(
        t,
        Kind::Quiet,
        None,
        "Keep current",
        "",
        Act::CloseOverlay,
    ));
    let draft = p.draft_text();
    if draft.is_some() {
        bar = bar.child(button(
            t,
            Kind::Quiet,
            None,
            "Copy draft",
            "",
            Act::CopyDraft,
        ));
    }
    if p.op != "issue.update" || (patch.get("title").is_none() && patch.get("body").is_none()) {
        if let Some(text) = draft {
            body = body
                .child(para("Your draft", BODY, t.ink3))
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
                "issue.update" => "Change project".into(),
                "issue.relate" => "Link issues".into(),
                "event.undo" => "Undo a change".into(),
                "view.save" => "Save view".into(),
                "proposal.resolve" => "Resolve proposal".into(),
                "request.answer" => "Answer request".into(),
                "key.grant" => "Review access request".into(),
                "key.extend" => "Extend access".into(),
                "key.revoke" => "Revoke access".into(),
                _ => "Retry unsaved change".into(),
            };
            body = body
                .child(para("Workspace restored", BODY, t.ink3))
                .child(para(action, SECTION, t.ink));
            if let Some(i) =
                s.db.issues
                    .iter()
                    .find(|i| i.remote.as_ref().is_some_and(|r| p.input["id"] == r.id))
            {
                body = body.child(para(format!("{}  {}", i.id, i.title), BODY, t.ink));
            }
        }
        if p.op == "page.save"
            && let Some(page) =
                s.db.pages
                    .iter()
                    .find(|page| page.remote.as_ref().is_some_and(|r| p.input["id"] == r.id))
        {
            body = body.child(para("Current page", BODY, t.ink3)).child(para(
                markdown(page),
                SECTION,
                t.ink,
            ));
        }
        bar = bar.child(button(
            t,
            Kind::Primary,
            None,
            if p.op == "page.save" {
                "Use mine"
            } else {
                "Retry"
            },
            "",
            Act::Retry(p.key.clone()),
        ));
        return dialog(
            s,
            size,
            "Edit not saved",
            560.,
            col().child(body).child(bar),
        );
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
    if current.is_some() {
        bar = bar.child(button(
            t,
            Kind::Primary,
            None,
            "Use mine",
            "",
            Act::Retry(p.key.clone()),
        ));
    }
    dialog(s, size, heading, 560., col().child(body).child(bar))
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

/// One line for a terminal, with its Copy button.
fn command(t: &Tokens, line: String, copy: Act) -> El {
    row()
        .h(36.0)
        .pl(12.0)
        .pr(4.0)
        .gap(8.0)
        .items_center()
        .radius(8.0)
        .fill(t.recess)
        .border(1.0, t.line)
        .child(cut(line, MONO, t.ink).grow(1.0))
        .child(button(t, Kind::Quiet, Some(&icons::COPY), "Copy", "", copy))
}

/// From the sample data to a real workspace. The CLI signs in, the next start finds its profile.
fn connect(s: &State, size: (f32, f32)) -> El {
    let t = &s.t;
    let server = text_input(&s.server, BODY.lh(20.0))
        .key("server")
        .label("Server")
        .placeholder(SERVER, t.ink3)
        .color(t.ink)
        .autofocus()
        .on_edit(|s: &mut State| &mut s.server)
        .on_submit(on(Act::CopyConnect));
    let body = col()
        .px(20.0)
        .pt(18.0)
        .pb(16.0)
        .gap(8.0)
        .child(txt("Connect a workspace", SECTION, t.ink).role("heading"))
        .child(para(
            "This is sample data. To see your own workspace, run this in a terminal and approve it in the browser.",
            BODY,
            t.ink2,
        ))
        .child(field(t, server, s.server.focused))
        .child(command(t, s.connect_command(), Act::CopyConnect).key("connect-command"))
        .child(para(
            "Then open Zack again. It finds your workspace by itself.",
            META,
            t.ink3,
        ));
    let bar = foot(s).child(button(t, Kind::Quiet, None, "Close", "", Act::CloseOverlay));
    dialog(
        s,
        size,
        "Connect a workspace",
        520.0,
        col().child(body).child(bar),
    )
}

/// The value goes from the field to the vault. It is never shown, logged or kept.
fn add_key(s: &State, size: (f32, f32), now: &str) -> El {
    let t = &s.t;
    let parts =
        s.db.vault
            .iter()
            .map(|c| {
                (
                    None,
                    c.name.clone(),
                    c.name == now,
                    Act::KeyCollection(c.name.clone()),
                )
            })
            .collect();
    let more = crate::state::capture::key_rows(s)
        .into_iter()
        .map(|r| button(t, Kind::Quiet, None, &r.name, "", r.act).key(r.id));
    let cols = row()
        .py(4.0)
        .child(segment(t, "Collection", parts))
        .children(more);
    let command = command(t, s.key_command(), Act::CopyCommand);
    let state = if s.bound {
        "Verified device"
    } else {
        "Device not verified"
    };
    let top = row()
        .gap(5.0)
        .mb(4.0)
        .items_center()
        .child(txt("Add key", SECTION, t.ink).role("heading"))
        .child(gap())
        .child(ic(
            if s.bound { &icons::LOCK } else { &icons::OFF },
            12.0,
            t.ink3,
        ))
        .child(txt(state, META, t.ink3));
    let mut body = col().px(20.0).pt(18.0).pb(16.0).gap(8.0).child(top);
    if s.bound {
        let name = text_input(&s.key_name, MONO.lh(20.0))
            .key("key-name")
            .label("Name")
            .placeholder("Name, for example MAIL_API_KEY", t.ink3)
            .color(t.ink)
            .autofocus()
            .on_edit(|s: &mut State| &mut s.key_name)
            .on_submit(|_: &mut State, tx| {
                tx.instant();
                tx.focus("key-value", false);
            });
        let value = secret_input(&s.key_value, BODY)
            .key("key-value")
            .label("Value")
            .placeholder("Value", t.ink3)
            .color(t.ink)
            .on_secret_edit(|s: &mut State| &mut s.key_value)
            .on_submit(on(Act::SaveKey));
        body = body
            .child(field(t, name, s.key_name.focused))
            .child(field(t, value, false))
            .child(cols)
            .children(capture::collection(s))
            .child(para(
                "Goes straight to the vault, signed by this device. Nobody can read it back here, agents ask you first.",
                META,
                t.ink3,
            ))
            .child(txt("Or type the value in a terminal:", META, t.ink3).mt(8.0));
    } else {
        body = body
            .child(para(
                "This window may not send key values. Run this in a connected terminal, it asks for the value there.",
                BODY,
                t.ink2,
            ))
            .child(cols)
            .children(capture::collection(s));
    }
    let mut bar = foot(s).child(button(
        t,
        Kind::Quiet,
        None,
        if s.bound { "Cancel" } else { "Close" },
        "",
        Act::CloseOverlay,
    ));
    if s.bound {
        bar = bar.child(button(
            t,
            Kind::Primary,
            None,
            "Save key",
            "ret",
            Act::SaveKey,
        ));
    }
    dialog(
        s,
        size,
        "Add key",
        440.0,
        col().child(body.child(command)).child(bar),
    )
}

fn shortcuts(s: &State, size: (f32, f32)) -> El {
    let t = &s.t;
    let group = |(title, rows): (&str, &[(&str, &str)])| {
        col()
            .w(0.0)
            .grow(1.0)
            .child(txt(title, MEDIUM, t.ink).mb(6.0))
            .children(rows.iter().map(|(l, k)| {
                row()
                    .h(28.0)
                    .gap(4.0)
                    .items_center()
                    .child(txt(*l, BODY, t.ink2).grow(1.0))
                    .children(caps(t, k))
            }))
    };
    let pair = |a: usize| {
        row()
            .gap(40.0)
            .child(group(KEYS[a]))
            .child(group(KEYS[a + 1]))
    };
    let body = pane("shortcuts")
        .shrink()
        .px(24.0)
        .py(20.0)
        .gap(20.0)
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
            .child(txt(d.name(who), MEDIUM, t.ink))
            .child(cut(&what, num(BODY), t.ink3).grow(1.0));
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
    let mut held = col();
    for (title, rows) in [
        ("Waiting for you", agents(AgentState::Waiting)),
        ("Working", working),
        ("Handing off", agents(AgentState::HandingOff)),
        ("Idle", agents(AgentState::Idle)),
    ] {
        if !rows.is_empty() {
            held = held
                .child(txt(title, META, t.ink3).px(14.0).pt(8.0).pb(4.0))
                .children(rows);
        }
    }
    let e = col()
        .key("team")
        .w(320.0)
        .max_h(630.0)
        .py(6.0)
        .scroll(ScrollSpec::default())
        .role("dialog")
        .label("Team")
        .child(motion::pop(s.pointer, held, motion::Corner::BottomLeft));
    let e = overlay(t, e).raise().modal_tx(true, |s: &mut State, tx| {
        tx.instant();
        if s.team {
            s.run(Act::Team, tx);
        }
    });
    e.pin(Some(8.0), None, None, Some(58.0))
}

pub fn toast(s: &State) -> Option<El> {
    let t = &s.t;
    let x = s.toast.as_ref()?;
    let mut e = row()
        .h(44.0)
        .max_w(520.0)
        .pl(14.0)
        .pr(6.0)
        .gap(10.0)
        .items_center();
    e = e.child(cut(&x.text, MEDIUM, t.ink));
    e = match &x.act {
        ToastAct::None => e.pr(14.0),
        ToastAct::Undo => e.child(button(
            t,
            Kind::Quiet,
            None,
            "Undo",
            "Z",
            Act::Undo { sure: true },
        )),
        ToastAct::Vault => {
            let open = micro(t, "Open Vault", "Open Vault".into(), Act::OpenVault);
            e.pr(11.0).gap(12.0).child(open)
        }
        ToastAct::Comment(id) => e.child(button(
            t,
            Kind::Quiet,
            None,
            "Edit",
            "",
            Act::EditComment(id.clone()),
        )),
        ToastAct::Retry(k) => e.child(button(
            t,
            Kind::Quiet,
            None,
            "Retry",
            "",
            Act::Retry(k.clone()),
        )),
    };
    // Above the comment field and the selection bar.
    let lift = s.open.is_some() || (!s.sel.is_empty() && s.is_list() && !s.is_board());
    let e = e.key("toast").role("status").label(&*x.text);
    // The shell has a name of its own, or the next toast would grow out of this one.
    let e = overlay(t, col().child(motion::rise(s.pointer, e)))
        .key(format!("toast-{}", x.id))
        .paint_order(40);
    Some(e.pin(None, None, Some(20.0), Some(if lift { 84.0 } else { 20.0 })))
}
