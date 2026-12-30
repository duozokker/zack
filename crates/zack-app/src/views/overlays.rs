//! Everything that floats: palette, peek, menus, theme, dialogs, team, toast.
use super::inspector::{empty_chip, prop_chip, stand};
use super::voice::mic;
use super::widgets::*;
use crate::actions::{self, On};
use crate::icons;
use crate::look::file::Entry;
use crate::model::*;
use crate::state::import::Found;
use crate::state::templates::Of;
use crate::state::voice::Place;
use crate::state::*;
use crate::theme::{Accent, Theme, Tokens};
use rune::{Align, El, ScrollSpec, Side as Edge, col, el, row, text_input};
use rune_headless::Slider;
use std::sync::Arc;
use zack_i18n::worded;
use zack_proto::card::spelled;

const INBOX: (&str, &[(&str, &str)]) = (
    "Inbox",
    &[
        ("Answer", "1 2 3"),
        ("Take the recommended one", "ret"),
        ("Reply", "R"),
        ("Snooze", "H"),
        ("Dismiss", "E"),
        ("Next, previous", "J K"),
    ],
);

/// From a line of the sidebar over its edge to what opens beside it.
const BESIDE: f32 = 16.0;

/// A press outside. Esc goes through `keys.rs`.
pub(super) fn close(s: &mut State, tx: &mut rune::Tx) {
    tx.instant();
    s.run(Act::CloseOverlay, tx);
}
pub(super) fn layer(size: (f32, f32), e: El) -> El {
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
pub(super) fn dialog(s: &State, size: (f32, f32), name: &str, w: f32, body: El) -> El {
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
        Overlay::Props(x) => super::props::sheet(s, size, x),
        Overlay::Plan(x) => super::plan::sheet(s, size, x),
        Overlay::Merge => super::crm_merge::sheet(s, size),
        Overlay::File(id) => super::files::large(s, size, *id)?,
        Overlay::Pad => super::pad::view(s, size),
        Overlay::Import(found) => import(s, size, found),
        Overlay::Theme => theme(s, size.1),
        Overlay::NewIssue => new_issue(s, size),
        Overlay::NewProject => new_project(s, size),
        Overlay::ViewForm => super::lists::form(s, size),
        Overlay::Keys => shortcuts(s, size),
        Overlay::Feedback => super::feedback::sheet(s, size),
        Overlay::Connect => connect(s, size),
        Overlay::Adding => super::adding::view(s, size),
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
        .font(rune::TextStyle::new(15.0, 400.0).lh(22.0).tracking(-0.09))
        .label(t!("mod.search_or_run"))
        .placeholder(clear(t!("mod.search_or_run")), t.ink3)
        .color(t.ink)
        .autofocus()
        .on_edit(|s: &mut State| &mut s.query)
        .on_input_change(|s: &mut State, _tx| s.palette_typed());
    let top = row()
        .h(48.0)
        .px(14.0)
        .gap(10.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(ic(&icons::SEARCH, 16.0, t.ink3))
        .child(input.grow(1.0).min_w(0.0))
        .children(caps(t, t!("inbox.esc"), false));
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
        Err(title) => txt(title, META, t.ink3).px(10.0).pt(8.0).pb(4.0),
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
                e = e.child(txt(&i.number, num(BODY), t.ink3));
            }
            e = e.child(cut(&i.text, BODY, t.ink).grow(1.0));
            if on_ && i.keys.is_empty() {
                let verb = if i.number.is_empty() && !i.draft {
                    t!("overlays.run")
                } else {
                    t!("actions.open")
                };
                e = e
                    .child(low(txt(verb, META, t.ink2)))
                    .children(caps(t, "ret", false));
            }
            if s.shell.anywhere && matches!(&i.act, Act::Capture) {
                e = e.children(caps(t, "anywhere", false));
            }
            e.children(caps(t, i.keys, false))
                .key(format!("pal-{id}"))
                .role("option")
                .checked(on_)
                .label(if i.number.is_empty() {
                    i.text.clone()
                } else {
                    format!("{} {}", i.number, i.text)
                })
                // Not on hover: news can put another row under a pointer that rests.
                .on_pointer_move_local({
                    let pick = id.clone();
                    move |s: &mut State, _, tx| {
                        tx.instant();
                        s.ov = Some(Overlay::Palette { pick: pick.clone() });
                    }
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
        .label(t!("overlays.results"))
        .children(rows);
    dialog(
        s,
        size,
        t!("mod.search_or_run"),
        600.0,
        col().pb(10.0).child(top).child(list),
    )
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

/// Closes the dialog and keeps what is in it, so it does not say "Cancel". It stands in the corner
/// of every dialog that has a foot, and the foot holds only what the dialog is for.
pub(super) fn leave(t: &Tokens) -> El {
    icon_button(t, &icons::X, t!("overlays.close"), Act::CloseOverlay).pin(
        None,
        Some(12.0),
        Some(12.0),
        None,
    )
}
/// For text that was kept and is back. It stands apart from the buttons somebody reaches for.
pub(super) fn discard(s: &State) -> Vec<El> {
    if !s.brought {
        return vec![];
    }
    let throw = button(
        &s.t,
        Kind::Quiet,
        None,
        t!("actions.discard_draft"),
        "",
        Act::DropDraft,
    );
    vec![throw]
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
        .child(low(txt(t!("inbox.next"), META, t.ink3)).mr(2.0))
        .children(caps(t, "J", false))
        .child(
            low(txt(t!("overlays.previous"), META, t.ink3))
                .ml(8.0)
                .mr(2.0),
        )
        .children(caps(t, "K", false))
        .child(gap())
        .child(button(
            t,
            Kind::Quiet,
            None,
            t!("overlays.close"),
            t!("actions.space"),
            Act::CloseOverlay,
        ))
        .child(
            button(
                t,
                Kind::Secondary,
                None,
                t!("actions.open"),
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
        col().child(body).child(bar).child(leave(t)),
    )
}

fn menu(s: &State, m: &Menu) -> El {
    let t = &s.t;
    let place = |i: &MenuItem| match &i.glyph {
        Glyph::Badge(who) => s.whereabouts(who),
        _ => None,
    };
    // The name of a computer is as long as a person made it, and it is what one chooses by.
    let wide = m.items.iter().any(|i| place(i).is_some());
    let e = col()
        .key("menu")
        .min_w(if wide { 340.0 } else { 200.0 })
        .max_w(if wide { 420.0 } else { 300.0 })
        .padding(4.0)
        .max_h(360.0)
        .scroll(ScrollSpec::default());
    let mut held = col();
    if !m.title.is_empty() {
        held = held.child(cut(&m.title, META, t.ink3).px(8.0).pt(6.0).pb(4.0));
    }
    held = held.children(m.items.iter().enumerate().map(|(n, i)| {
        let mut r = row().h(32.0).px(8.0).gap(10.0).items_center().radius(6.0);
        r = if n == m.sel {
            r.fill(t.selected)
        } else {
            r.hover_fill(t.hover).held(t.pressed)
        };
        let at = place(i);
        r = r
            .children(glyph(s, &i.glyph))
            .child(match at.is_some() {
                true => txt(&*i.text, BODY, t.ink),
                false => cut(&i.text, BODY, t.ink).grow(1.0),
            })
            .children(
                at.as_ref()
                    .map(|at| row().grow(1.0).justify_end().child(cut(at, META, t.ink3))),
            );
        if i.on {
            r = r.child(ic(&icons::CHECK, 14.0, t.ink3));
        } else if n < 9 {
            r = r.child(txt((n + 1).to_string(), num(KEY), t.ink3));
        }
        r.key(format!("menu-{n}"))
            .role("menuitem")
            .checked(i.on)
            .label(match at {
                Some(at) => format!("{}, {at}", i.text),
                None => i.text.clone(),
            })
            .on_press(on(Act::MenuRun(n)))
    }));
    let e = e.child(motion::pop(s.pointer, held, motion::Corner::TopLeft));
    let e = overlay(t, e).role("menu").label(if m.title.is_empty() {
        t!("context.menu").into()
    } else {
        m.title.clone()
    });
    // To the right of these stands something else, and their menu does not hang over it.
    let align = match &*m.anchor {
        "filter" | "inbox-more" => Align::End,
        _ => Align::Start,
    };
    e.modal_tx(true, close)
        .anchored(below(&m.anchor), Edge::Bottom, align, 4.0)
}

/// The app in small, drawn from the tokens it stands for.
fn preview(t: &Tokens, p: &Tokens) -> El {
    let line = |w: f32, c, o: f32| el().h(2.0).w(w).radius(1.0).fill(c).opacity(o);
    let bg = match p.ground {
        Some([a, b]) => row().gradient(a, b),
        None => row().fill(p.canvas),
    };
    let pane = col()
        .grow(1.0)
        .h_full()
        .padding(4.0)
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
    bg.size(60.0, 36.0)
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
        )
}
/// Tab stops here, Enter and Space press it.
fn stop(t: &Tokens, e: El) -> El {
    focusable(e.focusable(true).press_on_return(), t)
}
/// Edge, name and press of one choice in the popover.
fn choice(t: &Tokens, e: El, on_: bool, name: &str, act: Act) -> El {
    let e = if on_ {
        e.fill(t.selected).border(1.5, t.accent.mark)
    } else {
        e.hover_fill(t.hover)
    };
    let e = e.role("radio").checked(on_).label(name);
    stop(t, e.on_press(on(act)))
}
/// Every look besides the four themes, and the ways one gets here and to somebody else.
fn looks(s: &State) -> El {
    let t = &s.t;
    let tile = |e: &Arc<Entry>| {
        let on_ = t.file.as_ref().is_some_and(|f| f.id == e.id);
        let name = &*e.sheet.name;
        let x = col()
            .key(format!("look-{}", e.id))
            .w(62.0)
            .py(3.0)
            .gap(2.0)
            .items_center()
            .radius(7.0)
            .child(preview(t, &e.paint).size(54.0, 34.0))
            .child(cut(name, META, if on_ { t.ink } else { t.ink3 }).max_w(56.0));
        choice(t, x, on_, name, Act::Look(e.id.clone()))
    };
    let rows = t.shelf.looks.chunks(3);
    let line = |i, l: &str, a| stop(t, button(t, Kind::Quiet, Some(i), l, "", a).px(6.0));
    col()
        .gap(5.0)
        .child(
            col()
                .gap(2.0)
                .children(rows.map(|r| row().gap(1.0).children(r.iter().map(tile))))
                .children(t.shelf.broken.iter().map(|b| para(b, META, t.ink3).px(6.0))),
        )
        .child(
            col()
                .child(line(
                    &icons::PLUS,
                    t!("overlays.paste_a_look"),
                    Act::PasteLook,
                ))
                .children(
                    (t.file.as_ref())
                        .map(|_| line(&icons::COPY, t!("overlays.copy_this_look"), Act::CopyLook)),
                )
                .child(line(
                    &icons::FOLDER,
                    t!("overlays.open_folder"),
                    Act::LookFolder,
                )),
        )
}

/// Theme, accent, glass and the app icon, in the popover and in the Settings. `wide`: without the
/// digits, which only the popover takes.
pub fn look(s: &State, wide: bool) -> Vec<El> {
    let t = &s.t;
    let tile = |n: usize, th: Theme| {
        let on_ = t.file.is_none() && t.theme == th;
        let e = row()
            .key(format!("theme-{}", th.id()))
            .h(46.0)
            .px(5.0)
            .gap(9.0)
            .items_center()
            .radius(8.0)
            .child(preview(t, &Tokens::new(th, t.family)))
            .child(cut(th.name(), META_M, if on_ { t.ink } else { t.ink2 }).grow(1.0))
            .children((!wide).then(|| cap(t, [Cap::T(&(n + 1).to_string())], false)));
        choice(t, e, on_, th.name(), Act::Theme(th))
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
        stop(t, e.on_press(on(Act::Accent(a))))
    };
    let named = s.accent_over.unwrap_or(t.accent_name);
    let themes = col()
        .gap(2.0)
        .role("radiogroup")
        .label(t!("mod.theme"))
        .children(
            Theme::ALL
                .into_iter()
                .enumerate()
                .map(|(n, th)| tile(n, th)),
        );
    let accent = row()
        .px(6.0)
        .mb(4.0)
        .child(txt(t!("overlays.accent"), META, t.ink3))
        .child(gap())
        .child(txt(named.name(), META_M, t.ink));
    let swatches = row()
        .role("radiogroup")
        .label(t!("overlays.accent"))
        .children(Accent::ALL.map(swatch));
    let line = || hair(t.line).my(7.0);
    let mut all = vec![themes, line(), looks(s), line(), accent, swatches];
    all.extend(s.can_glass().then(|| glass(t, t.glass)));
    all.extend([line(), super::settings::icon(s)]);
    all
}
/// Beside the sidebar: above its button it would cut through a line there.
fn theme(s: &State, height: f32) -> El {
    let t = &s.t;
    let heard = |key: &'static str, name: &'static str, cap_: &'static str, on_: bool, act| {
        let e = row()
            .key(key)
            .h(28.0)
            .px(6.0)
            .gap(8.0)
            .items_center()
            .radius(6.0)
            .hover_fill(t.hover)
            .held(t.pressed)
            .child(checkbox(t, on_))
            .child(txt(name, META_M, t.ink2))
            .child(gap())
            .child(cap(t, [Cap::T(cap_)], false))
            .role("checkbox")
            .checked(on_)
            .label(name);
        stop(t, e.on_press(on(act)))
    };
    // It stands 90 above the lower edge, and a small or zoomed window has less room than it wants.
    let held = pane("looks")
        .max_h(height - 112.0)
        .children(look(s, false))
        .child(hair(t.line).my(7.0))
        .child(heard(
            "sounds",
            t!("overlays.sounds"),
            "S",
            s.sounds,
            Act::Sounds,
        ))
        .child(heard(
            "clicks",
            t!("first-morning.clicks"),
            "K",
            s.sounds && s.clicks,
            Act::Clicks,
        ));
    let e = col()
        .key("theme-popover")
        .w(204.0)
        .padding(7.0)
        .role("dialog")
        .label(t!("mod.theme"))
        .child(motion::pop(s.pointer, held, motion::Corner::BottomLeft));
    sheen(t, overlay(t, e))
        .raise()
        .modal_tx(true, close)
        .anchored_fit("nav-Settings", Edge::Right, Align::End, BESIDE)
}

/// How much of the desktop shines through.
fn glass(t: &Tokens, now: u8) -> El {
    const KNOB: f32 = 14.0;
    let share = f32::from(now) / 100.0;
    let bar = |c, w| el().h(3.0).radius(1.5).fill(c).w(0.0).grow(w);
    let knob = el()
        .size(KNOB, KNOB)
        .radius(KNOB / 2.0)
        .fill(t.accent.solid)
        .border(3.0, t.on);
    let track = row()
        .h(20.0)
        .items_center()
        .child(bar(t.accent.solid, share))
        .child(knob)
        .child(bar(t.line2, 1.0 - share));
    let slider = Slider::new("glass", f32::from(now))
        .range(0.0..=100.0)
        .step(5.0)
        .knob_size(KNOB)
        .label(t!("overlays.glass"))
        .on_change_tx(|s: &mut State, v, _, tx| {
            s.pointer = true;
            s.run(Act::Glass(v as u8), tx);
        })
        .content(track)
        .build();
    col()
        .child(hair(t.line).my(7.0))
        .child(txt(t!("overlays.glass"), META, t.ink3).px(6.0))
        .child(focusable(slider.mx(6.0), t))
}

fn prop(s: &State, p: Prop, g: El, l: &str) -> El {
    let (key, name) = (format!("new-{p:?}"), format!("{p:?}: {l}"));
    prop_chip(s, key, name, g, l, Act::DraftMenu(p))
}
/// A field of a dialog has no box. Tab shows where it is, like on every button beside it.
pub(super) fn typed_in(t: &Tokens, input: El) -> El {
    input
        .focus_ring(2.0, 3.0, t.accent.mark)
        .focus_ring_radius(6.0)
}
/// The thin space keeps the caret off the first letter.
pub(super) fn clear(hint: &str) -> String {
    format!("\u{2009}{hint}")
}
fn title_input(
    s: &State,
    key: &'static str,
    name: &'static str,
    hint: &'static str,
    done: Act,
) -> El {
    let t = &s.t;
    typed_in(t, text_input(&s.draft.title, SECTION))
        .key(key)
        .label(name)
        .mr(28.0)
        .placeholder(clear(hint), t.ink3)
        .color(t.ink)
        .autofocus()
        .on_edit(|s: &mut State| &mut s.draft.title)
        .on_submit(on(done))
}
fn details(s: &State, name: &'static str, hint: &'static str, high: f32) -> El {
    let t = &s.t;
    let input = typed_in(t, text_input(&s.draft.desc, CONTEXT))
        .key("new-details")
        .label(name)
        .placeholder(hint, t.ink3)
        .color(t.ink)
        .min_h(22.0 * high)
        .on_edit(|s: &mut State| &mut s.draft.desc);
    // The ring around it needs the room.
    lines(input, 240.0).padding(5.0).mx(-5.0).mt(3.0)
}
/// Somebody who left the workspace while the draft waited has no name here.
fn person<'a>(s: &'a State, id: &'a str) -> &'a str {
    match s.db.person(id) {
        None if !id.is_empty() => t!("overlays.choose_a_person"),
        _ => s.db.name(id),
    }
}
/// The key that creates it from where the person types. In the text below the title, Enter alone
/// begins a new line.
fn enter(d: &Draft) -> &'static str {
    match d.desc.focused {
        true => "cmd ret",
        false => "ret",
    }
}
/// The day the new issue is due. One that is only offered says so with a question mark.
fn due_chip(s: &State) -> El {
    let t = &s.t;
    let chip = |ink, l: &str, name: &str, act| {
        let g = ic(&icons::CALENDAR, 14.0, t.ink3);
        let (key, name) = (
            "new-Due".to_string(),
            t!("linear-edit.due_date", name = name),
        );
        match ink {
            true => prop_chip(s, key, name, g, l, act),
            false => empty_chip(s, key, name, g, l, act),
        }
    };
    let words = |d: chrono::NaiveDate| s.say_weekday(d);
    if let Some(day) = s.draft_day().1 {
        let l = words(day);
        return chip(true, &l, &l, Act::DraftMenu(Prop::Due));
    }
    match s.day_said() {
        Some(f) => {
            let l = format!("{}?", words(f.day));
            chip(false, &l, &l, Act::DraftTake)
        }
        None => chip(
            false,
            t!("actions.due_date"),
            "none",
            Act::DraftMenu(Prop::Due),
        ),
    }
}
fn label_chip(s: &State) -> El {
    let g = ic(&icons::TAG, 14.0, s.t.ink3);
    let on = |l: &&Label| s.draft.labels.contains(&l.id);
    let names: Vec<&str> = s.db.labels.iter().filter(on).map(|l| &*l.name).collect();
    let (key, all) = ("new-Labels".to_string(), names.join(", "));
    let name = t!(
        "linear-edit.labels_2",
        a = if all.is_empty() { "none" } else { &all }
    );
    match all.is_empty() {
        true => empty_chip(s, key, name, g, t!("linear-edit.labels"), Act::DraftLabels),
        false => prop_chip(s, key, name, g, &all, Act::DraftLabels),
    }
}
/// Which template fills the form, once there is one, and what the chosen one adds.
fn template(s: &State, of: Of) -> Vec<El> {
    let t = &s.t;
    let mut out = vec![];
    if !s.templates(of).is_empty() {
        let g = ic(&icons::PAGE, 14.0, t.ink3);
        let act = Act::Template(templates::Do::Choose(of));
        let key = "new-template".to_string();
        out.push(empty_chip(
            s,
            key,
            t!("linear-edit.template").into(),
            g,
            t!("linear-edit.template"),
            act,
        ));
    }
    let more = &s.draft.more;
    if !more.is_empty() {
        let g = ic(&icons::PLUS, 14.0, t.ink3);
        let names = more.subs.iter().chain(more.stones.iter().map(|x| &x.0));
        let names = names.map(String::as_str).collect::<Vec<_>>().join(", ");
        let says = more.says();
        let name = t!("linear-edit.leave_out", says = says, names = names);
        let act = Act::Template(templates::Do::Only);
        let chip = prop_chip(s, "new-more".into(), name.clone(), g, &says, act);
        out.push(chip.help(name));
    }
    out
}
fn new_issue(s: &State, size: (f32, f32)) -> El {
    let t = &s.t;
    let d = &s.draft;
    let project = match s.db.project(&d.project) {
        None if d.project.is_empty() => empty_chip(
            s,
            "new-Project".into(),
            t!("overlays.project_none").into(),
            ic(&icons::PROJECT, 14.0, t.ink3),
            t!("actions.project"),
            Act::DraftMenu(Prop::Project),
        ),
        found => prop(
            s,
            Prop::Project,
            project_bead(s, &d.project),
            found.map_or(t!("overlays.choose_a_project"), |p| &p.name),
        ),
    };
    let day = due_chip(s);
    let labels = (!s.db.labels.is_empty()).then(|| label_chip(s));
    let hidden = private(t, d.private, Act::DraftMenu(Prop::Private));
    // Only of an issue that somebody began at a customer. A press takes it away.
    let whose = s.draft_customer().map(|l| {
        let name = format!("{}: {l}", t!("customer.customer"));
        let act = Act::Props(props::Do::DraftCustomer);
        let g = ic(&icons::USERS, 14.0, t.ink3);
        let chip = prop_chip(s, "new-Customer".into(), name, g, l, act);
        chip.help(t!("customer.leave_out"))
    });
    if d.line {
        let more =
            button(t, Kind::Quiet, None, t!("contacts.more"), "", Act::Spread).key("new-more");
        // The buttons stay where they are, only the chips take a second line.
        let chips = row().flex_wrap().grow(1.0).w(0.0).min_w(0.0).gap(6.0);
        let chips = chips
            .child(hidden)
            .child(day)
            .child(project)
            .children(whose);
        let props = row()
            .mt(8.0)
            .gap(6.0)
            .child(chips.children(labels))
            .child(more)
            .child(button(
                t,
                Kind::Primary,
                None,
                t!("phone.save"),
                "ret",
                Act::Create,
            ));
        let hint = t!("linear-edit.what_is_on_your_mind_call");
        let line = title_input(
            s,
            "new-title",
            t!("linear-edit.quick_capture"),
            hint,
            Act::Create,
        );
        let body = col().px(20.0).pt(16.0).pb(12.0).child(line).child(props);
        return dialog(s, size, t!("linear-edit.quick_capture"), 560.0, body);
    }
    let props = row()
        .flex_wrap()
        .mt(8.0)
        .gap(6.0)
        .child(project)
        .children(whose)
        .child(prop(
            s,
            Prop::Priority,
            prio(t, d.prio),
            &worded(PRIORITY[d.prio as usize]),
        ))
        .child(prop(s, Prop::Who, badge(s, &d.who), person(s, &d.who)))
        .child(day)
        .children(labels)
        .child(hidden)
        .children(template(s, Of::Issue));
    let body = col()
        .px(20.0)
        .pt(18.0)
        .pb(14.0)
        .child(title_input(
            s,
            "new-title",
            t!("inspector.title"),
            t!("overlays.what_needs_to_happen"),
            Act::Create,
        ))
        .child(details(
            s,
            t!("overlays.details"),
            t!("overlays.details"),
            3.0,
        ))
        .child(props);
    let more = button(
        t,
        Kind::Quiet,
        None,
        t!("linear-edit.create_another"),
        "",
        Act::CreateMore,
    );
    let more = tip(
        more.key("new-another"),
        t!("linear-edit.create_it_and_keep_this_form"),
    );
    let bar = foot(s)
        .children(mic(s, Place::Draft).map(|e| e.ml(-7.0)))
        .children(discard(s))
        .child(gap())
        .child(more)
        .child(button(
            t,
            Kind::Primary,
            None,
            t!("overlays.create_issue"),
            enter(d),
            Act::Create,
        ));
    dialog(
        s,
        size,
        t!("actions.new_issue"),
        560.0,
        col().child(body).child(bar).child(leave(t)),
    )
}
fn new_project(s: &State, size: (f32, f32)) -> El {
    let t = &s.t;
    let d = &s.draft;
    let date = match &*d.target {
        "" => t!("state.no_date").into(),
        date => worded(date),
    };
    let props = row()
        .flex_wrap()
        .mt(8.0)
        .gap(6.0)
        .child(prop(s, Prop::Lead, badge(s, &d.lead), person(s, &d.lead)))
        .child(prop(
            s,
            Prop::Target,
            ic(&icons::CALENDAR, 14.0, t.ink3),
            &date,
        ))
        .child(prop(
            s,
            Prop::Kind,
            ic(&icons::PROJECT, 14.0, t.ink3),
            tier(&d.kind),
        ))
        .children(template(s, Of::Project));
    let body = col()
        .px(20.0)
        .pt(18.0)
        .pb(14.0)
        .child(title_input(
            s,
            "newp-title",
            t!("contacts.name_2"),
            t!("overlays.project_name"),
            Act::CreateProject,
        ))
        .child(details(
            s,
            t!("inspector.goal"),
            t!("overlays.what_is_true_when_it"),
            2.0,
        ))
        .child(props);
    let bar = foot(s).children(discard(s)).child(gap()).child(button(
        t,
        Kind::Primary,
        None,
        t!("overlays.create_project"),
        enter(d),
        Act::CreateProject,
    ));
    dialog(
        s,
        size,
        t!("actions.new_project"),
        560.0,
        col().child(body).child(bar).child(leave(t)),
    )
}
fn reference<'a>(db: &'a Db, field: &str, id: &str) -> Option<&'a str> {
    let matches = |r: &Option<Remote>| r.as_ref().is_some_and(|r| r.id == id);
    match field {
        "owner" | "lead_id" | "assignee" => Some(
            db.who
                .iter()
                .find(|p| matches(&p.remote))
                .map_or(t!("overlays.somebody_you_cannot_see"), |p| p.name.as_str()),
        ),
        "project" => Some(
            db.projects
                .iter()
                .find(|p| matches(&p.remote))
                .map_or(t!("overlays.a_project_you_cannot_see"), |p| p.name.as_str()),
        ),
        "contact" => Some(
            db.contact(id)
                .map_or(t!("overlays.a_contact_you_cannot_see"), |c| c.name.as_str()),
        ),
        // The last one waits only where version 1.0 left it.
        "issue" | "parent" | "next" => Some(
            db.issues
                .iter()
                .find(|i| matches(&i.remote))
                .map_or(t!("overlays.a_step_you_cannot_see"), |i| i.title.as_str()),
        ),
        _ => None,
    }
}

/// How a field of a contact, a company or a deal is called where two versions of it stand.
fn field_of_record<'a>(db: &'a Db, op: &str, field: &'a str) -> Option<&'a str> {
    if let Some(key) = field.strip_prefix("fields.") {
        let of = match op {
            "company.save" => CrmKind::Company,
            "deal.save" => CrmKind::Deal,
            _ => CrmKind::Contact,
        };
        let own = db.fields.iter().find(|f| f.of == of && f.key == key);
        return Some(own.map_or(key, |f| &f.name));
    }
    Some(match field {
        "about" if op == "note.save" => t!("crm_app.field_with"),
        "about" => t!("customer.customer"),
        "address" => t!("crm_app.field_address"),
        "cents" => t!("crm_app.field_amount"),
        "city" => t!("crm_app.field_city"),
        "close_on" => t!("crm_app.field_close"),
        "companies" => t!("crm_app.companies"),
        "contacts" => t!("crm_app.contacts"),
        "country" => t!("crm_app.field_country"),
        "domain" => t!("crm_app.field_domain"),
        "domains" => t!("crm_app.field_domains"),
        "emails" => t!("crm_app.field_emails"),
        "from" => t!("crm_app.field_from"),
        "labels" => t!("crm_app.field_labels"),
        "lead" => t!("crm_app.field_lead"),
        "lifecycle" => t!("crm_app.field_lifecycle"),
        "minutes" => t!("crm_app.field_minutes"),
        "mobile" => t!("crm_app.field_mobile"),
        "no_mail" => t!("crm_app.field_no_mail"),
        "outcome" => t!("crm_app.field_outcome"),
        "pipeline" => t!("crm_app.field_pipeline"),
        "priority" => t!("actions.priority"),
        "probability" => t!("crm_app.field_probability"),
        "reason" => t!("crm_app.field_reason"),
        "stages" => t!("crm_app.field_stages"),
        "to" => t!("crm_app.field_to"),
        "zip" => t!("crm_app.field_zip"),
        _ => return None,
    })
}
/// The names behind the IDs in such a field. `None` if there are none in it.
fn names_in_record(db: &Db, op: &str, field: &str, v: &serde_json::Value) -> Option<String> {
    use serde_json::Value;
    let name = |id: &str| -> Option<String> {
        let of = |kind| db.record_name(&RecordId::new(kind, id)).map(String::from);
        match field {
            "companies" => of(CrmKind::Company),
            "contacts" => of(CrmKind::Contact),
            "labels" => {
                let all = db.labels.iter();
                let is = |l: &&Label| l.remote.as_ref().is_some_and(|r| r.id == id);
                all.clone().find(is).map(|l| l.name.clone())
            }
            "pipeline" => db.pipelines.by_id(id).map(|p| p.name.clone()),
            "stage" if op == "deal.save" => {
                let mut all = db.pipelines.iter().flat_map(|p| &p.stages);
                all.find(|s| s.id.to_string() == id)
                    .map(|s| s.name.to_string())
            }
            _ => None,
        }
    };
    let gone = || t!("crm_app.not_here").to_string();
    let ids = matches!(field, "companies" | "contacts" | "labels" | "pipeline")
        || field == "stage" && op == "deal.save";
    match v {
        Value::String(id) if ids => Some(name(id).unwrap_or_else(gone)),
        Value::Array(all) if ids && !all.is_empty() => {
            let all = all.iter().filter_map(Value::as_str);
            let all: Vec<_> = all.map(|id| name(id).unwrap_or_else(gone)).collect();
            Some(all.join(", "))
        }
        Value::Array(all) if field == "stages" => {
            let all = all.iter().filter_map(|s| s["name"].as_str());
            Some(all.collect::<Vec<_>>().join(", "))
        }
        Value::Object(_) if field == "about" => {
            let all = read_about(v);
            let all = all
                .iter()
                .map(|r| db.record_name(r).map_or_else(gone, String::from));
            Some(all.collect::<Vec<_>>().join(", "))
        }
        Value::Number(n) if field == "cents" => {
            let cents = n.as_f64().unwrap_or_default() / 100.0;
            Some(crate::state::files::decimal(format!("{cents:.2}")))
        }
        _ => None,
    }
}

fn comparison(
    db: &Db,
    op: &str,
    field: &str,
    now: &serde_json::Value,
    mine: &serde_json::Value,
) -> String {
    let label = match field {
        "health" => t!("actions.status"),
        "goal" => t!("inspector.goal"),
        "title" => t!("inspector.title"),
        "purpose" => t!("overlays.purpose"),
        "name" => t!("contacts.name_2"),
        "slug" => t!("overlays.slug"),
        "tier" => t!("state.kind"),
        "side" => t!("overlays.side"),
        "lead_id" => t!("linear-edit.lead"),
        "start_date" => t!("overlays.start_date"),
        "target_date" => t!("state.target_date"),
        "archived" => t!("overlays.archived"),
        // A person has these two only in what version 1.0 left in the queue.
        "stage" => t!("actions.stage"),
        "next" => t!("contacts.next_step"),
        "email" => t!("contacts.email"),
        "phone" => t!("contacts.phone"),
        "role" => t!("contacts.role"),
        "website" => t!("contacts.website"),
        "company" => t!("model.company"),
        "text" => t!("contacts.note"),
        "at" => t!("overlays.date"),
        "attendees" => t!("overlays.attendees"),
        "kind" => t!("overlays.type"),
        "project" => t!("actions.project"),
        "contact" => t!("contacts.contact_2"),
        "scope" => t!("overlays.visibility"),
        "owner" => t!("actions.owner"),
        "issue" => t!("time.issue"),
        "parent" => t!("linear-lists.parent_issue"),
        "start" => t!("time.start"),
        "end" => t!("time.end"),
        "note" => t!("time.description"),
        "billable" => t!("time.billable"),
        "rate_cents" => t!("time.hourly_rate"),
        "currency" => t!("time.currency"),
        "budget_minutes" => t!("time.budget"),
        _ => field,
    };
    let label = field_of_record(db, op, field).unwrap_or(label);
    let show = |v: &serde_json::Value| -> String {
        if let Some(names) = names_in_record(db, op, field, v) {
            return names;
        }
        match v {
            serde_json::Value::Null => t!("overlays.empty").into(),
            serde_json::Value::Bool(b) => if *b {
                t!("overlays.yes")
            } else {
                t!("overlays.no")
            }
            .into(),
            serde_json::Value::Array(a) => a
                .iter()
                .filter_map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            serde_json::Value::String(s) if field == "tier" => tier(s).into(),
            serde_json::Value::String(s) if field == "health" => Health::SET
                .into_iter()
                .find(|h| h.wire() == s)
                .unwrap_or(Health::Unknown)
                .name()
                .into(),
            serde_json::Value::String(s) if field == "stage" => match s.as_str() {
                "lead" => t!("model.lead"),
                "talking" => t!("model.talking"),
                "offer" => t!("model.offer"),
                "won" => t!("model.won"),
                "lost" => t!("model.lost"),
                other => other,
            }
            .into(),
            serde_json::Value::String(s) if matches!(field, "start_date" | "target_date") => {
                s.parse::<chrono::NaiveDate>().map_or_else(
                    |_| s.clone(),
                    |d| worded(&d.format("%b %-d %Y").to_string()).into(),
                )
            }
            serde_json::Value::Number(n) if field == "rate_cents" => crate::state::files::decimal(
                format!("{:.2}", n.as_f64().unwrap_or_default() / 100.0),
            ),
            serde_json::Value::Number(n) if field == "budget_minutes" => {
                zack_proto::phrase::hours(n.as_i64().unwrap_or_default())
            }
            serde_json::Value::String(s) if matches!(field, "at" | "start" | "end") => {
                chrono::DateTime::parse_from_rfc3339(s).map_or_else(
                    |_| s.clone(),
                    |d| {
                        let d = d.with_timezone(&chrono::Local);
                        let day = d.format("%b %-d %Y").to_string();
                        format!("{}, {}", worded(&day), d.format("%H:%M"))
                    },
                )
            }
            serde_json::Value::String(s) => reference(db, field, s).unwrap_or(s).to_owned(),
            _ => v.to_string(),
        }
    };
    t!(
        "overlays.now_yours",
        label = label,
        now = show(now),
        mine = show(mine)
    )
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
            t!("overlays.was_this_undone")
        } else {
            t!("overlays.check_the_change_you_wanted")
        };
        let reason = if resend {
            t!("overlays.the_connection_ended_before_zack")
        } else {
            t!("overlays.zack_lost_the_receipt_and")
        };
        let detail = if p.op == "event.undo" {
            p.before
                .as_ref()
                .and_then(serde_json::Value::as_str)
                .map_or_else(
                    || t!("overlays.undo_a_previous_change").to_owned(),
                    |text| t!("overlays.undo_this_change_n", text = text),
                )
        } else {
            p.draft_text()
                .unwrap_or_else(|| t!("overlays.check_your_last_change_in").into())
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
                t!("overlays.it_is_already_undone")
            } else {
                t!("overlays.close")
            },
            Act::CloseOverlay,
        ));
        if resend {
            bar = bar.child(choice(
                "retry",
                Kind::Primary,
                t!("overlays.undo_again"),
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
        "project.save" | "contact.save" | "company.save" | "deal.save" => {
            name("name").map(String::from)
        }
        "crm.field" | "crm.pipeline" => name("name").map(String::from),
        "crm.settings" => Some(t!("crm_app.setup").into()),
        "page.save" => name("title").map(String::from),
        "time.save" => name("issue")
            .and_then(|id| reference(&s.db, "issue", id))
            .or_else(|| name("project").and_then(|id| reference(&s.db, "project", id)))
            .map(|name| t!("time.time_for", name = name)),
        "time.worth" => name("id")
            .and_then(|id| reference(&s.db, "project", id))
            .map(String::from),
        "comment.edit" => Some(t!("inspector.comment").into()),
        "note.save" => name("contact")
            .and_then(|id| reference(&s.db, "contact", id))
            .or_else(|| {
                let about = row.or(p.before.as_ref()).unwrap_or(&p.input);
                s.db.record_name(read_about(&about["about"]).first()?)
            })
            .map(|name| t!("overlays.note_for", name = name)),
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
        _ => current.map(|i| format!("{}  {}", i.number(), i.title)),
    };
    let missing = (p.is_save() && row.is_none()) || (p.op == "issue.update" && current.is_none());
    let archived = p.archived(s);
    let settled = p.settled(s);
    let snoozed = p.snoozed(s).filter(|_| settled.is_none());
    let title = if settled.is_some() {
        t!("overlays.current_status")
    } else if p.decision.is_some() {
        t!("overlays.check_your_decision")
    } else {
        t!("overlays.edit_not_saved")
    };
    let heading = subject.map_or_else(
        || title.to_owned(),
        |name| format!("{} · {title}", spelled(&name)),
    );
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
        if missing || archived || settled.is_some() || snoozed.is_some() {
            t!("overlays.close")
        } else {
            t!("overlays.keep_current")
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
            "changed_target" => t!("overlays.the_original_changed_ask_for"),
            "accepted" | "approved" => t!("state.approved"),
            "rejected" => t!("state.rejected"),
            "answered" => t!("overlays.answered"),
            "expired" => t!("overlays.expired"),
            "released" => t!("overlays.released"),
            "delivered" => t!("overlays.delivered"),
            "withdrawn" => t!("overlays.withdrawn"),
            "revoked" => t!("overlays.revoked"),
            _ => unreachable!(),
        };
        let outcome = person.map_or_else(
            || outcome.to_owned(),
            |person| t!("overlays.by", outcome = outcome, name = person.name),
        );
        body = body.child(para(outcome, SECTION, t.ink));
        if let Some(answer) = record["outcome"]["text"].as_str() {
            body = body.child(para(spelled(answer), SECTION, t.ink));
        }
    } else if let Some(until) = &snoozed {
        let why = t!("overlays.your_decision_did_not_count", until = until);
        body = body.child(para(why, BODY, t.ink3));
    } else if let Some(message) = &p.decision {
        body = body.child(para(message.as_str(), BODY, t.ink3));
    }
    if p.has_command() {
        body = body.child(para(
            t!("overlays.renew_the_backlog_deadline"),
            SECTION,
            t.ink,
        ));
    }
    let draft = p.copy_text(s);
    // Also when somebody else was faster: closing would lose the own words.
    if draft.is_some() {
        bar = bar.child(choice(
            "copy",
            Kind::Quiet,
            t!("overlays.copy_draft"),
            Act::CopyDraft,
        ));
    }
    if missing {
        let why = if p.create_again(s) {
            bar = bar.child(choice(
                "retry",
                Kind::Primary,
                t!("overlays.create_again"),
                Act::Retry(p.key.clone()),
            ));
            t!("overlays.the_workspace_was_restored_create")
        } else if p.input["expected"] == "0" {
            if draft.is_some() {
                t!("overlays.could_not_create_it_copy")
            } else {
                t!("overlays.could_not_create_it")
            }
        } else {
            t!("overlays.it_is_not_there_any")
        };
        body = body.child(para(why, BODY, t.ink3));
        if let Some(text) = draft {
            body = body.child(para(text, SECTION, t.ink));
        }
        return dialog(s, size, &heading, 560., col().child(body).child(bar));
    }
    let has_project = name("project").is_some();
    if p.op != "issue.update" || (patch.get("title").is_none() && patch.get("body").is_none()) {
        let changes = p.remaining(s);
        let can_retry = settled.is_none()
            && snoozed.is_none()
            && !archived
            && (!p.is_save() || changes.as_ref().is_some_and(|fields| !fields.is_empty()));
        if archived {
            let why = match p.op.as_str() {
                "project.save" => t!("overlays.this_project_was_archived"),
                "contact.save" if has_project => t!("overlays.this_contact_was_removed_from"),
                "contact.save" | "company.save" | "deal.save" | "crm.field" | "crm.pipeline" => {
                    t!("crm_app.it_is_gone")
                }
                "time.save" => t!("time.this_time_was_removed"),
                _ => t!("overlays.this_note_was_removed"),
            };
            body = body.child(para(why, BODY, t.ink3));
        }
        if let (Some(fields), Some(row)) = (changes, row) {
            if fields.is_empty() {
                body = body.child(para(t!("overlays.waiting_for_sync"), BODY, t.ink3));
            }
            if can_retry && p.before.is_none() {
                body = body.child(para(
                    t!("overlays.the_original_version_is_unavailable"),
                    BODY,
                    t.ink3,
                ));
            }
            for (key, mine) in fields {
                if matches!(key.as_str(), "markdown" | "text" | "body") {
                    let label = match key.as_str() {
                        "body" => t!("edit.current_comment"),
                        "text" => t!("overlays.current_note"),
                        _ => t!("overlays.current_page"),
                    };
                    body = body
                        .child(para(label, BODY, t.ink3))
                        .child(para(
                            crate::store::field(row, &key).as_str().unwrap_or_default(),
                            SECTION,
                            t.ink,
                        ))
                        .child(para(t!("overlays.your_draft"), BODY, t.ink3))
                        .child(para(mine.as_str().unwrap_or_default(), SECTION, t.ink));
                } else if p.op == "contact.save" && key == "archived" && mine == true {
                    let away = match has_project {
                        true => t!("actions.remove_from_project"),
                        false => t!("contacts.remove"),
                    };
                    body = body.child(para(away, SECTION, t.ink));
                } else if p.op == "contact.save" && key == "scope" {
                    let action = if mine == "private" {
                        t!("actions.make_private")
                    } else {
                        t!("actions.share_with_everyone")
                    };
                    body = body.child(para(action, SECTION, t.ink));
                } else {
                    body = body.child(para(
                        comparison(&s.db, &p.op, &key, crate::store::field(row, &key), &mine),
                        SECTION,
                        t.ink,
                    ));
                }
            }
        } else if let Some(text) = draft {
            let label = if p.op == "request.answer" {
                t!("overlays.your_answer")
            } else {
                t!("overlays.your_draft")
            };
            body =
                body.child(para(label, BODY, t.ink3))
                    .child(para(spelled(&text), SECTION, t.ink));
        } else {
            // Several writes can be refused by a single restore. Give each
            // one a decision, even if it has no editable text.
            let action = match p.op.as_str() {
                "issue.transition" => t!(
                    "overlays.change_status_to",
                    name = p.input["status"]
                        .as_str()
                        .and_then(Stored::parse)
                        .map_or(t!("overlays.another_status"), |s| s.plain().name())
                ),
                "issue.update" if patch["priority"].is_string() => t!(
                    "overlays.change_priority_to",
                    patch = priority(patch["priority"].as_str().unwrap_or_default())
                ),
                "issue.update" if patch.get("assignee").is_some() => {
                    t!("overlays.change_assignee").into()
                }
                "issue.update" if p.has_command() => String::new(),
                "issue.update" => t!("overlays.change_project").into(),
                "issue.relate" if p.input["relation"] == "blocks" && p.input["remove"] != true => {
                    let target = p.input["to"]
                        .as_str()
                        .and_then(|id| reference(&s.db, "issue", id))
                        .unwrap_or(t!("overlays.another_issue"));
                    t!("overlays.block", target = target)
                }
                "issue.relate" => t!("overlays.link_issues").into(),
                "event.undo" => t!("overlays.undo_a_change").into(),
                "view.save" => t!("issues.save_view").into(),
                "time.save" if p.input["archived"] == true => t!("time.remove_time").into(),
                "time.save" if p.input["start"].is_string() => t!("time.add_time").into(),
                "time.save" => t!("time.change_time").into(),
                "time.worth" => t!("time.change_rate_and_budget").into(),
                "time.import" => t!("time.import_time").into(),
                "time.lock" if p.input["archived"] == true => t!("time.open_days_again").into(),
                "time.lock" => match p.input["state"].as_str() {
                    Some("handed_in") => t!("time.hand_in_a_week"),
                    Some("returned") => t!("time.send_a_week_back"),
                    _ => t!("time.settle_days"),
                }
                .into(),
                "proposal.resolve" if p.input["decision"] == "reject" => {
                    t!("overlays.reject_proposal").into()
                }
                "proposal.resolve" => t!("overlays.approve_proposal").into(),
                "request.answer" => match p.input["reply"]["type"].as_str() {
                    Some("snooze") => t!("overlays.snooze_request"),
                    Some("approve") => t!("overlays.approve_handoff"),
                    Some("reject") => t!("overlays.reject_handoff"),
                    Some("release_without_key") => t!("overlays.release_handoff_without_a_key"),
                    Some("release_with_key") => t!("overlays.release_handoff_with_a_key"),
                    _ => t!("overlays.answer_request"),
                }
                .into(),
                "request.stop" => t!("overlays.stop_request").into(),
                "key.grant" => t!("overlays.review_access_request").into(),
                "key.extend" => t!("overlays.extend_access").into(),
                "key.revoke" => t!("overlays.revoke_access").into(),
                _ => t!("overlays.retry_unsaved_change").into(),
            };
            if !p.has_command() && p.decision.is_none() && p.decision_kind().is_none() {
                body = body.child(para(t!("overlays.workspace_restored"), BODY, t.ink3));
            }
            if !action.is_empty() {
                if settled.is_some() {
                    body = body.child(para(t!("overlays.your_choice"), BODY, t.ink3));
                }
                body = body.child(para(action, SECTION, t.ink));
            }
        }
        if can_retry {
            let label = if p.agrees() {
                t!("overlays.read_it_again")
            } else if p.op == "page.save" || (p.is_save() && p.before.is_none()) {
                t!("overlays.use_mine")
            } else {
                t!("overlays.retry")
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
    for (field, label) in [
        (t!("overlays.title"), t!("overlays.title")),
        ("body", t!("overlays.description")),
    ] {
        if let Some(mine) = patch[field].as_str() {
            let theirs = current.map(|i| {
                if field == "title" {
                    i.title.as_str()
                } else {
                    i.desc.as_str()
                }
            });
            body = body
                .child(para(t!("overlays.current", label = label), BODY, t.ink3))
                .child(para(
                    theirs.unwrap_or(t!("overlays.waiting_for_sync")),
                    SECTION,
                    t.ink,
                ))
                .child(para(t!("overlays.your", label = label), BODY, t.ink3))
                .child(para(mine, SECTION, t.ink));
        }
    }
    bar = bar.child(choice(
        "retry",
        Kind::Primary,
        t!("overlays.use_mine"),
        Act::Retry(p.key.clone()),
    ));
    dialog(s, size, &heading, 560., col().child(body).child(bar))
}

fn evidence(s: &State, size: (f32, f32)) -> El {
    let t = &s.t;
    let source = text_input(&s.source_ref, SECTION)
        .key("proof-source")
        .label(t!("inspector.source"))
        .placeholder(t!("overlays.source_e_g_z_1"), t.ink3)
        .color(t.ink)
        .autofocus()
        .on_edit(|s: &mut State| &mut s.source_ref)
        .on_submit(on(Act::SubmitEvidence));
    let note = text_input(&s.evidence, BODY)
        .key("proof-note")
        .label(t!("overlays.evidence"))
        .placeholder(t!("overlays.what_supports_this_change"), t.ink3)
        .color(t.ink)
        .on_edit(|s: &mut State| &mut s.evidence)
        .on_submit(on(Act::SubmitEvidence));
    let body = col()
        .px(20.)
        .pt(18.)
        .pb(14.)
        .gap(14.)
        .child(source.mr(28.0))
        .child(lines(note, 240.0))
        .child(para(t!("overlays.this_profile_is_an_agent"), BODY, t.ink3));
    let bar = foot(s).children(discard(s)).child(gap()).child(button(
        t,
        Kind::Primary,
        None,
        t!("overlays.send"),
        "cmd ret",
        Act::SubmitEvidence,
    ));
    dialog(
        s,
        size,
        t!("overlays.add_evidence"),
        560.,
        col().child(body).child(bar).child(leave(t)),
    )
}

/// Rows of the look before an import. Enough to see that it is the right file.
const SHOWN: usize = 100;

/// What is in a file of another program, and one press that takes it over.
fn import(s: &State, size: (f32, f32), found: &Found) -> El {
    let t = &s.t;
    let new = found.new.len();
    let title = match new {
        0 => t!("linear-edit.nothing_new_in_this_file").to_string(),
        n => tn!("linear-edit.become_private", n),
    };
    // What there is none of is not named.
    let some = |n: usize, say: fn(usize) -> String| (n > 0).then(|| say(n));
    let left = [
        some(found.here, |n| tn!("linear-edit.are_here", n)),
        some(found.done, |n| tn!("linear-edit.are_done", n)),
        some(found.notes, |n| tn!("linear-edit.are_notes", n)),
        some(found.later, |n| tn!("linear-edit.wait_for_later", n)),
    ];
    let left: Vec<String> = left.into_iter().flatten().collect();
    let mut head = col().pl(20.0).pr(48.0).pt(18.0).pb(10.0).gap(4.0);
    head = head.child(para(title, SECTION, t.ink).role("heading"));
    if !left.is_empty() {
        let words = t!("linear-edit.left_out", a = left.join(", "));
        head = head.child(para(words, BODY, t.ink3));
    }
    if let Some(words) = some(found.repeats, |n| tn!("linear-edit.repeat", n)) {
        head = head.child(para(words, BODY, t.ink3));
    }
    if let Some(words) = some(found.cut, |n| tn!("linear-edit.are_cut", n)) {
        head = head.child(para(words, BODY, t.needs.ink));
    }
    let mut list = pane("import-list").px(20.0).pb(12.0).gap(2.0);
    for x in found.new.iter().take(SHOWN) {
        let day = x.due.map(|d| s.say_day(d)).unwrap_or_default();
        let line = row().h(28.0).gap(10.0).items_center();
        let name = cut(x.title.clone(), BODY, t.ink).grow(1.0);
        let line = line.child(name).child(txt(x.list.clone(), META, t.ink3));
        // One width for every day, so the names of the lists end in one line.
        let day = row().w(72.0).justify_end().child(txt(day, META, t.ink2));
        list = list.child(line.child(day));
    }
    if new > SHOWN {
        list = list.child(txt(
            t!("linear-edit.and_more", a = new - SHOWN),
            META,
            t.ink3,
        ));
    }
    let mut bar = foot(s);
    if new > 0 {
        let name = if new == 1 {
            t!("linear-edit.add_it")
        } else {
            t!("linear-edit.add_them")
        };
        bar = bar.child(button(t, Kind::Primary, None, name, "ret", Act::Import).key("import"));
    }
    let body = col().child(head).child(list).child(bar).child(leave(t));
    dialog(s, size, t!("linear-edit.import_from_ticktick"), 560.0, body)
}

/// The name of a priority as the server writes it.
fn priority(wire: &str) -> String {
    let name = PRIORITY.iter().find(|p| p.eq_ignore_ascii_case(wire));
    zack_i18n::lower(&worded(name.copied().unwrap_or(wire)))
}
fn question(s: &State, size: (f32, f32), issue: &str) -> El {
    let t = &s.t;
    let id = issue.to_string();
    let input = text_input(&s.question, SECTION)
        .key("question-input")
        .label(t!("overlays.question"))
        .placeholder(t!("overlays.what_do_you_need_to"), t.ink3)
        .color(t.ink)
        .autofocus()
        .on_edit(|s: &mut State| &mut s.question)
        .on_submit(on(Act::Ask(id.clone())));
    let note = match s.db.issue(issue) {
        Some(i) => t!("overlays.waits_in_your_inbox_until", called = i.called()),
        None => t!("state.your_question_is_kept", why = worded(GONE)),
    };
    let note = para(note, BODY, t.ink3).mt(6.0);
    let bar = foot(s).children(discard(s)).child(gap()).child(button(
        t,
        Kind::Primary,
        None,
        t!("overlays.ask"),
        "cmd ret",
        Act::Ask(id),
    ));
    let body = col().px(20.0).pt(18.0).pb(14.0);
    let body = body.child(lines(input, 240.0).mr(28.0)).child(note);
    dialog(
        s,
        size,
        t!("model.needs_you"),
        560.0,
        col().child(body).child(bar).child(leave(t)),
    )
}

/// For people whose workspace is not on the usual server.
fn connect(s: &State, size: (f32, f32)) -> El {
    let t = &s.t;
    let server = text_input(&s.server, BODY.lh(20.0))
        .key("server")
        .label(t!("overlays.server"))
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
        .child(txt(t!("overlays.use_another_server"), SECTION, t.ink).role("heading"))
        .child(para(t!("overlays.your_team_can_tell_you"), BODY, t.ink2))
        .child(field(t, server, s.server.focused));
    let bar = foot(s)
        .child(button(
            t,
            Kind::Quiet,
            None,
            t!("overlays.cancel"),
            "",
            Act::CloseOverlay,
        ))
        .child(button(
            t,
            Kind::Primary,
            None,
            t!("actions.sign_in"),
            "ret",
            Act::SignIn,
        ));
    dialog(
        s,
        size,
        t!("overlays.use_another_server"),
        420.0,
        col().child(body).child(bar),
    )
}

fn shortcuts(s: &State, size: (f32, f32)) -> El {
    let t = &s.t;
    // The first issue stands for all when none is meant.
    let app = actions::rows(s, &On::App);
    let any = s.db.issues.iter().find(|i| !i.draft);
    let issue = match actions::current(s) {
        on @ (On::Issues(_) | On::Customers(_)) => on,
        _ => On::Issues(any.map(|i| i.id.clone()).into_iter().collect()),
    };
    let here = actions::rows(s, &issue);
    let all = |rows: &'_ [actions::Row]| -> Vec<_> {
        let rows = rows.iter().filter(|r| !r.keys.is_empty());
        rows.map(|r| (r.name.clone(), r.keys)).collect()
    };
    let (mut go, mut every): (Vec<_>, Vec<_>) =
        all(&app).into_iter().partition(|r| r.1.starts_with("G "));
    go.iter_mut().for_each(|r| r.1 = &r.1[2..]);
    every.insert(0, (t!("mod.search_or_run").into(), "cmd K"));
    if s.shell.anywhere {
        every.insert(
            1,
            (
                t!("linear-edit.quick_capture_from_any_program").into(),
                "anywhere",
            ),
        );
    }
    every.insert(
        1,
        (t!("linear-lists.new_issue_while_you_type").into(), "cmd T"),
    );
    if s.speech.works() {
        // As the caps name them: "cmd" is Ctrl or Strg there.
        let keys = match cfg!(target_os = "macos") {
            true => crate::state::voice::KEYS,
            false => "cmd Space",
        };
        every.push((t!("voice.speak_instead_of_typing").into(), keys));
    }
    every.push((t!("overlays.close").into(), t!("inbox.esc")));
    let fixed = |(title, rows): (&'static str, &[(&str, &'static str)])| {
        let rows = rows.iter().map(|r| (worded(r.0).into(), r.1));
        (title, rows.collect())
    };
    let group = |(title, rows): (&str, Vec<(String, &str)>)| {
        col()
            .w(0.0)
            .grow(1.0)
            .child(txt(worded(title), MEDIUM, t.ink).mb(6.0))
            .children(rows.into_iter().map(|(l, k)| {
                row()
                    .h(28.0)
                    .gap(4.0)
                    .items_center()
                    .child(txt(l, BODY, t.ink2).grow(1.0))
                    .children(caps(t, k, false))
            }))
    };
    let both = |a, b| row().gap(40.0).child(a).child(b);
    let [write, blocks] = super::wiki::KEYS.map(fixed);
    let wiki = (s.screen == Screen::Wiki).then(|| both(group(write), group(blocks)));
    let version = concat!("Zack ", env!("CARGO_PKG_VERSION"));
    let inbox = group(fixed(INBOX)).child(txt(version, META, t.ink3).mt(20.0));
    let body = pane("shortcuts")
        .shrink()
        .px(24.0)
        .py(20.0)
        .gap(20.0)
        .children(wiki)
        .child(both(
            group((t!("overlays.everywhere"), every)),
            group((t!("overlays.press_g_first"), go)),
        ))
        .child(both(inbox, group((issue.title(), all(&here)))));
    dialog(s, size, t!("actions.keyboard_shortcuts"), 680.0, body)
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
        let about = match d.is_human(who) {
            true => On::Person(who.into()),
            false => On::Agent(who.into()),
        };
        let e = actions::menu(e, about);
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
    let agents = |st: AgentState, mine: bool| {
        d.agents
            .iter()
            .filter(|a| a.state == st && (st != AgentState::Waiting || d.waits_for_me(a) == mine))
            .map(|a| {
                let act = match st {
                    _ if a.on.is_empty() => None,
                    AgentState::Waiting if mine => Some(Act::Answer(a.on.clone())),
                    _ => Some(Act::Open(a.on.clone())),
                };
                let e = line(&a.id, &a.on, act);
                match s.agent_line(a).filter(|_| st == AgentState::Working) {
                    // Below the name, so a long line takes nothing from the title.
                    Some(does) if !s.lives.is_empty() => col()
                        .child(e)
                        .child(life(t, &does).pl(42.0).pr(14.0).mt(-8.0).pb(8.0)),
                    Some(quiet) => e.child(txt(quiet.words, META, t.ink3)),
                    None => e,
                }
            })
            .collect::<Vec<_>>()
    };
    let mut working = agents(AgentState::Working, true);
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
        (t!("model.needs_you"), agents(AgentState::Waiting, true)),
        (t!("model.working"), working),
        (
            t!("model.handing_off"),
            agents(AgentState::HandingOff, true),
        ),
        (t!("model.waiting"), agents(AgentState::Waiting, false)),
        (t!("model.idle"), agents(AgentState::Idle, true)),
        (
            t!("now.no_answer_from_the_server"),
            agents(AgentState::Unknown, true),
        ),
    ] {
        if !rows.is_empty() {
            held = held
                .child(txt(title, META, t.ink3).px(14.0).pt(8.0).pb(4.0))
                .children(rows);
        }
    }
    if d.agents.is_empty() {
        // Without this a new workspace opens an empty strip.
        let connect = row()
            .key("team-connect")
            .h(40.0)
            .px(14.0)
            .items_center()
            .role("button")
            .label(t!("agents.connect_an_agent"))
            .hover_fill(t.hover)
            .child(txt(t!("agents.connect_an_agent"), MEDIUM, t.ink))
            .on_press(|s: &mut State, tx: &mut rune::Tx| {
                // The other half of that screen shows keys.
                on(Act::AgentTab(AgentTab::Agents))(s, tx);
                on(Act::Go(Screen::Agents))(s, tx);
            });
        held = held
            .child(
                txt(t!("agents.no_agent_is_connected_yet"), BODY, t.ink3)
                    .px(14.0)
                    .pt(8.0)
                    .pb(4.0),
            )
            .child(focusable(connect, t));
    }
    if !s.lives.is_empty() {
        let large = row()
            .key("team-wall")
            .h(40.0)
            .px(14.0)
            .gap(10.0)
            .items_center()
            .role("button")
            .label(t!("now.show_large"))
            .hover_fill(t.hover)
            .child(txt(t!("now.show_large"), MEDIUM, t.ink))
            .on_press(on(Act::Wall));
        held = held.child(hair(t.line)).child(focusable(large, t));
    }
    let e = col()
        .key("team")
        .w(320.0)
        .max_h(630.0)
        .py(6.0)
        .scroll(ScrollSpec::default())
        .role("dialog")
        .label(t!("overlays.team"))
        .child(motion::pop(s.pointer, held, motion::Corner::BottomLeft));
    let e = overlay(t, e).raise().modal_tx(true, |s: &mut State, tx| {
        tx.instant();
        if s.team {
            s.run(Act::Team, tx);
        }
    });
    e.anchored_fit("presence", Edge::Right, Align::End, BESIDE)
}

/// What Zack has to say, and the button that belongs to it.
fn message(s: &State, x: &Toast, words: El) -> El {
    let t = &s.t;
    let e = row().gap(10.0).items_center();
    let e = if x.warning {
        e.child(ic(&icons::WARN, 14.0, t.needs.glyph))
    } else {
        e
    };
    let e = e.child(words.min_w(0.0).shrink());
    let quiet = |label, keys, act| button(t, Kind::Quiet, None, label, keys, act);
    let e = match &x.act {
        ToastAct::None => e.pr(14.0),
        ToastAct::Undo => e
            .pr(6.0)
            .child(quiet(t!("actions.undo"), "Z", Act::Undo { sure: true })),
        ToastAct::Continue => {
            let act = Act::Resume(usize::MAX);
            e.pr(6.0).child(quiet(t!("overlays.continue"), "", act))
        }
        ToastAct::Vault => {
            let open = micro(
                t,
                t!("access.open_access"),
                t!("access.open_access").into(),
                Act::AccessTab(AccessTab::List),
            );
            e.pr(11.0).gap(12.0).child(open)
        }
        ToastAct::Comment(id) => {
            e.pr(6.0)
                .child(quiet(t!("contacts.edit"), "", Act::EditComment(id.clone())))
        }
        ToastAct::Unmerge(event) => {
            let act = crm_merge::does(crm_merge::Do::Undo(*event));
            e.pr(6.0).child(quiet(t!("actions.undo"), "", act))
        }
        ToastAct::Copy(words) => {
            let act = Act::Voice(crate::state::voice::Voice::Copy(words.clone()));
            e.pr(6.0).child(quiet(t!("voice.copy"), "", act))
        }
        ToastAct::Retry(k) => {
            e.pr(6.0)
                .child(quiet(t!("overlays.retry"), "", Act::Retry(k.clone())))
        }
        ToastAct::Page(p) => {
            let open = micro(
                t,
                t!("overlays.open_page"),
                t!("overlays.open_page").into(),
                Act::OpenPage(p.clone()),
            );
            e.pr(11.0).gap(12.0).child(open)
        }
        ToastAct::Always(words) => {
            let act = Act::Always(words.clone());
            e.pr(6.0).child(quiet(t!("asks.always_so"), "", act))
        }
        ToastAct::Move => e.pr(6.0).child(move_button(t, Kind::Secondary)),
        ToastAct::Lost(p) => {
            let act = Act::Wiki(crate::state::wiki::Do::Lost(p.clone()));
            let open = micro(
                t,
                t!("overlays.show_my_text"),
                t!("overlays.show_my_text").into(),
                act,
            );
            e.pr(11.0).gap(12.0).child(open)
        }
    };
    let e = e
        .pl(14.0)
        .key("toast")
        .role("status")
        .label(spelled(&worded(&x.text)));
    s.lies_over(solid(e))
}
/// For a copy that is not in its place.
pub(super) fn move_button(t: &Tokens, kind: Kind) -> El {
    let go = crate::platform::moving::go;
    button_press(t, kind, None, t!("overlays.move_to_applications"), "", go)
}
/// The message where it floats above everything.
pub fn toast(s: &State) -> Option<El> {
    let t = &s.t;
    let x = s.toast.as_ref().filter(|_| !s.has_foot())?;
    // What it says is said once, so it wraps and is never cut.
    let words = para(spelled(&worded(&x.text)), MEDIUM, t.ink).py(6.0);
    let e = message(s, x, words).min_h(44.0).max_w(520.0).py(6.0);
    // Above the field for a comment, and above the selection bar.
    let bar = !s.sel.is_empty() && s.is_list() && !s.is_board();
    let up = match () {
        // The box below a customer has a line more.
        () if s.open.is_some() || bar => 84.0,
        () => 20.0,
    };
    // The shell has a name of its own, or the next toast would grow out of this one. A press on it is
    // none outside the dialog below, so it closes nothing.
    let mut e = overlay(t, col().child(motion::rise(s.pointer, e)))
        .key(format!("toast-{}", x.id))
        .paint_order(40)
        .modal_exempt(true);
    if x.warning {
        e = e.border(1.0, t.needs.glyph);
    }
    Some(e.pin(None, None, Some(20.0), Some(up)))
}
/// The message in the place that the Inbox keeps for it.
pub fn seated(s: &State) -> Option<El> {
    let t = &s.t;
    let x = s.toast.as_ref().filter(|_| s.has_foot())?;
    // Two lines hold every reason. What a person chose can be longer, and it stands under Handled.
    let words = para(spelled(&worded(&x.text)), MEDIUM, t.ink)
        .max_lines(2)
        .elide_middle();
    let e = message(s, x, words).min_h(32.0).max_h(44.0);
    let line = if x.warning { t.needs.glyph } else { t.line2 };
    let e = e.fill(t.panel).border(1.0, line).radius(8.0);
    Some(motion::rise(s.pointer, e.min_w(0.0).shrink()))
}
