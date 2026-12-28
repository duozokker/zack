//! The first screen: one button from nothing to an open workspace with the agents connected. The
//! same screen brings a person back whose sign-in has ended.
use super::widgets::*;
use crate::icons;
use crate::signin::Step;
use crate::state::{Act, SERVER, State};
use crate::theme::Tokens;
use rune::{Align, El, col, el, row, text_input};

const WIDTH: f32 = 360.0;

fn words(t: &Tokens, title: &str, body: &str) -> El {
    col()
        .gap(6.0)
        .items_center()
        .child(
            para(title, TITLE, t.ink)
                .align(Align::Center)
                .role("heading"),
        )
        .children((!body.is_empty()).then(|| {
            para(body, CONTEXT, t.ink2)
                .align(Align::Center)
                .max_w(WIDTH)
        }))
}
/// The one filled button of this screen, larger than those inside the workspace.
fn main_button(t: &Tokens, label: &str, act: Act) -> El {
    let e = row()
        .key("sign-in")
        .h(40.0)
        .w(240.0)
        .items_center()
        .justify_center()
        .radius(8.0)
        .press_scale(0.98)
        .fill(t.accent.solid)
        .hover_fill(t.accent.hover)
        .child(txt(label, LEAD, t.on));
    focusable(e.role("button").label(label).on_press(on(act)), t)
}
fn quiet(t: &Tokens, label: &str, act: Act) -> El {
    button(t, Kind::Quiet, None, label, "", act)
}

pub fn view(s: &State, size: (f32, f32)) -> El {
    let t = &s.t;
    let Some(w) = &s.welcome else { return el() };
    let again =
        |title: &str, why: &str| (words(t, title, why), main_button(t, "Sign in", Act::SignIn));
    let (text, action) = match &w.step {
        Step::Ready => match &w.problem {
            Some(why) => again("Sign in again", why),
            None if w.ask => again(
                "Welcome to Zack",
                "Enter the address of your team's server, then sign in once in your browser.",
            ),
            None => again(
                "Welcome to Zack",
                "Sign in once in your browser. It connects this app and every agent on this computer.",
            ),
        },
        Step::Asking => (
            words(t, "Opening your browser", ""),
            quiet(t, "Cancel", Act::SignInCancel),
        ),
        Step::Approve { link, code } => (
            words(
                t,
                "Approve in your browser",
                "Zack opens by itself afterwards. If the page asks for a code, type this one.",
            )
            .child(
                txt(code.clone(), PAGE.mono(), t.ink)
                    .key("sign-in-code")
                    .label(format!("Code {code}"))
                    .mt(14.0),
            ),
            col()
                .gap(6.0)
                .items_center()
                .child(button(
                    t,
                    Kind::Secondary,
                    None,
                    "Open the page again",
                    "",
                    Act::OpenUrl(link.clone()),
                ))
                .child(quiet(t, "Cancel", Act::SignInCancel)),
        ),
        Step::Agents(found, note) => (
            words(
                t,
                "Connecting your agents",
                note.as_deref().unwrap_or_default(),
            ),
            col().gap(6.0).min_h(132.0).children(found.iter().map(|a| {
                row()
                    .w(WIDTH)
                    .gap(8.0)
                    .items_center()
                    .child(ic(
                        if a.ok { &icons::CHECK } else { &icons::OFF },
                        14.0,
                        t.ink2,
                    ))
                    .child(txt(a.name.clone(), MEDIUM, t.ink))
                    .child(cut(a.text.clone(), BODY, t.ink2))
            })),
        ),
        Step::Failed(why) => (
            words(t, "Not signed in yet", why),
            main_button(t, "Try again", Act::SignIn),
        ),
    };
    let choices = matches!(w.step, Step::Ready | Step::Failed(_));
    let mut links = row().h(28.0).gap(4.0).items_center();
    if choices {
        if !w.returning {
            links = links.child(quiet(t, "Look around with sample data", Act::Sample));
        }
        if s.live.is_some() {
            links = links.child(quiet(t, "Back to the workspace", Act::SignInCancel));
        }
        if !w.ask {
            links = links.child(quiet(t, "Use another server", Act::Connect));
        }
    }
    let address = (choices && w.ask).then(|| {
        let input = text_input(&s.server, BODY.lh(20.0))
            .key("server")
            .label("Address of your Zack server")
            .placeholder(SERVER, t.ink3)
            .color(t.ink)
            // `autofocus` is for dialogs only.
            .on_mount(|_: &mut State, tx| tx.focus("server", false))
            .on_edit(|s: &mut State| &mut s.server)
            .on_submit(on(Act::SignIn));
        field(t, input, s.server.focused).w(WIDTH)
    });
    col()
        .key("welcome")
        .size(size.0, size.1)
        // The window has no other handle here.
        .child(el().w_full().h(52.0).window_drag())
        .child(
            col()
                .grow(1.0)
                .w_full()
                .pb(52.0)
                .gap(28.0)
                .items_center()
                .justify_center()
                .child(super::wordmark(t, 40.0, false))
                .child(text.role("status"))
                .children(address)
                .child(action)
                .child(links),
        )
}
