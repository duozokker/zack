//! Agents & Vault. Every security action asks once, in place, and has no undo.
use super::widgets::*;
use crate::icons;
use crate::model::*;
use crate::state::{Act, State, left};
use crate::theme::Tokens;
use rune::{El, col, el, row};

pub fn view(s: &State) -> El {
    let t = &s.t;
    let tab = |l: &str, v| (l.to_string(), s.vault_tab == v, Act::VaultTab(v));
    col()
        .grow(1.0)
        .min_h(0.0)
        .child(header(
            t,
            "Agents & Vault",
            vec![tab("Agents", false), tab("Vault", true)],
            vec![],
        ))
        .child(if s.vault_tab { vault(s) } else { agents(s) })
}

fn state_dot(s: &State, a: AgentState) -> El {
    let t = &s.t;
    let g = match a {
        AgentState::HandingOff => ic(&icons::RIGHT, 12.0, t.ink2),
        AgentState::Idle => el().size(8.0, 8.0).radius(4.0).border(1.5, t.idle),
        AgentState::Working => dot(8.0, t.working.glyph),
        AgentState::Waiting => dot(8.0, t.needs.glyph),
    };
    row().w(12.0).justify_center().items_center().child(g)
}

/// "Keep" takes the spot of "Revoke", so a double click never revokes.
fn revoke(s: &State, id: String, what: &str, act: Act) -> Vec<El> {
    let t = &s.t;
    if s.sure.as_ref() == Some(&id) {
        vec![
            ghost(t, "Revoke now", t.needs.ink, act)
                .key("revoke-now")
                .test_id(".revoke-now"),
            ghost(t, "Keep", t.ink2, Act::Sure(None))
                .key("keep")
                .test_id(".keep"),
        ]
    } else {
        vec![
            ghost(t, "Revoke", t.ink2, Act::Sure(Some(id.clone())))
                .label(format!("Revoke {what}"))
                .key(format!("revoke-{id}"))
                .test_id(".revoke"),
        ]
    }
}

fn agents(s: &State) -> El {
    let t = &s.t;
    let live = s.live.is_some();
    let note = match s.conn {
        0 => "Paste one prompt into Claude Code, Codex, OpenCode or Hermes. It connects itself.",
        1 if live => {
            "Copied. Your agent runs zack connect and asks you once in the browser to approve."
        }
        1 => {
            "Copied. Paste it into your agent, it appears below. The code works once, for 10 minutes."
        }
        _ => "claude-studio connected in 14 seconds.",
    };
    let copy = |k, l: &str| {
        button(t, k, Some(&icons::COPY), l, "", Act::CopyPrompt)
            .key("copy-prompt")
            .test_id("copy-prompt")
    };
    // One line above the roster, not a panel: the agents below are the page.
    let connect = table_title(t, "Connect an agent")
        .key("connect")
        .h(44.0)
        .child(cut(note, BODY, t.ink2).test_id("connect-note"))
        .child(gap())
        .child(if s.conn == 1 {
            copy(Kind::Secondary, "Copy again")
        } else {
            copy(Kind::Primary, "Copy connect prompt")
        });
    let heads = [
        ("Agent", 0.25),
        ("State", 0.23),
        ("Machine", 0.15),
        ("Wake", 0.18),
        ("Access", 0.19),
        ("", 126.0),
    ];
    let rows = s.db.agents.iter().map(|a| {
        let mut state = row()
            .child(state_dot(s, a.state))
            .child(txt(a.state.name(), BODY, t.ink).test_id(".state"));
        if !a.on.is_empty() {
            state = state.child(link(t, &a.on, t.ink2, Act::Open(a.on.clone())).test_id(".on"));
        }
        let what = if live {
            format!("all key access of {}", a.id)
        } else {
            a.id.clone()
        };
        table_row(t)
            .key(format!("agent-{}", a.id))
            .test_id("agent")
            .child(cell(
                0.25,
                row()
                    .child(badge(s, &a.id))
                    .child(cut(&a.id, MEDIUM, t.ink).test_id(".name")),
            ))
            .child(cell(0.23, state))
            .child(cell(
                0.15,
                row().child(cut(&a.machine, BODY, t.ink2).test_id(".machine")),
            ))
            .child(cell(
                0.18,
                row().child(cut(&a.wake, BODY, t.ink2).test_id(".wake")),
            ))
            .child(cell(
                0.19,
                row().child(cut(&a.access, BODY, t.ink3).test_id(".access")),
            ))
            .child(row().w(126.0).gap(8.0).justify_end().children(revoke(
                s,
                format!("a:{}", a.id),
                &what,
                Act::RevokeAgent(a.id.clone()),
            )))
    });
    let (outer, inner) = tables("agents");
    let mut inner = inner
        .child(connect)
        .child(table_head(t, &heads))
        .children(rows);
    if s.db.agents.is_empty() {
        inner = inner.child(
            txt("No agent is connected yet.", BODY, t.ink3)
                .test_id("no-agents")
                .px(8.0)
                .py(12.0),
        );
    } else {
        inner = inner.child(window_note(t));
    }
    outer.child(inner)
}

/// Only Claude Code tells what it asks in its own window. Silence about the others would look like
/// good news.
fn window_note(t: &Tokens) -> El {
    let note = "When Claude Code asks something in its own window, a card appears here. Codex and OpenCode do not tell Zack, so look there yourself.";
    para(note, BODY, t.ink3)
        .px(8.0)
        .py(12.0)
        .test_id("window-note")
}

/// Columns of the vault. What a key may do starts exactly under "Where".
const KEY_W: f32 = 0.32;
const AGENT_W: f32 = 0.38;
const WHERE_W: f32 = 0.3;
const ENDS_W: f32 = 100.0;
const ACTS_W: f32 = 250.0;

/// Name side of a collection row, as wide as "Key" and "Agent" together. Padding counts toward a
/// share, so it carries the padding of both cells and anything inside is indented by a spacer.
fn named() -> El {
    row()
        .grow((KEY_W + AGENT_W) * 10.0)
        .w(0.0)
        .min_w(0.0)
        .pr(24.0)
        .gap(8.0)
        .items_center()
}
/// What is said about a key or a collection. It starts at "Where" and may run on under "Ends in".
fn about(t: &Tokens, words: &str) -> [El; 2] {
    [
        row()
            .grow(WHERE_W * 10.0)
            .w(0.0)
            .min_w(0.0)
            .pr(12.0)
            .child(txt(words, BODY, t.ink3).test_id(".about")),
        el().w(ENDS_W + ACTS_W),
    ]
}

fn vault(s: &State) -> El {
    let t = &s.t;
    let heads = [
        ("Key", KEY_W),
        ("Agent", AGENT_W),
        ("Where", WHERE_W),
        ("Ends in", ENDS_W),
        ("", ACTS_W),
    ];
    let rows = s.db.leases.iter().map(|l| {
        let id = format!("l:{}", l.id);
        let place = if l.all {
            format!("{}, all agents", l.machine)
        } else {
            l.machine.clone()
        };
        let ends = if l.min < 10 { t.needs.ink } else { t.ink };
        let acts = row().w(ACTS_W).items_center().gap(8.0).justify_end();
        table_row(t)
            .key(format!("lease-{}", l.id))
            .test_id("lease")
            .child(cell(
                KEY_W,
                row().child(cut(&l.key, MONO, t.ink).test_id(".name")),
            ))
            .child(cell(
                AGENT_W,
                row()
                    .child(badge(s, &l.who))
                    .child(cut(&l.who, BODY, t.ink).test_id(".who")),
            ))
            .child(cell(
                WHERE_W,
                row().child(cut(place, BODY, t.ink2).test_id(".where")),
            ))
            .child(cell(
                ENDS_W,
                row().child(txt(left(l.min), num(BODY), ends).test_id(".ends")),
            ))
            .child(acts.children(revoke(
                s,
                id,
                &format!("{} for {}", l.key, l.who),
                Act::Revoke(l.id.clone()),
            )))
    });
    let mut access = col()
        .child(table_title(t, "Active access"))
        .child(table_head(t, &heads))
        .children(rows);
    if s.db.leases.is_empty() {
        let why = if s.vault_unavailable {
            "Access unavailable. Reopen the Vault to retry."
        } else {
            "No agent can read a key right now."
        };
        access = access.child(table_row(t).child(txt(why, BODY, t.ink3).test_id("no-access")));
    }
    let cols = s.db.vault.iter().map(|c| {
        let open = s.cols.contains(&c.name);
        let n = c.keys.len();
        let used = if c.last.is_empty() {
            "Never used".to_string()
        } else {
            format!("Last used by {}", c.last)
        };
        let name = named()
            .child(ic(
                if open { &icons::DOWN } else { &icons::CHEV },
                14.0,
                t.ink3,
            ))
            .child(txt(&c.name, MEDIUM, t.ink).test_id(".name"))
            .child(
                txt(
                    if n == 1 {
                        "1 key".into()
                    } else {
                        format!("{n} keys")
                    },
                    num(BODY),
                    t.ink3,
                )
                .test_id(".count"),
            );
        let mut head = row()
            .h(44.0)
            .px(8.0)
            .items_center()
            .hover_fill(t.hover)
            .child(name);
        if s.live.is_none() {
            head = head.children(about(t, &used));
        }
        let head = head
            .test_id("collection")
            .role("button")
            .label(format!("{}, {n} keys", c.name))
            .expanded(open);
        let mut e = col()
            .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
            .child(focusable(
                head.on_press(on(Act::Collection(c.name.clone()))),
                t,
            ));
        if open {
            e = e.child(
                col()
                    .px(8.0)
                    .pb(10.0)
                    .children(c.keys.iter().map(|(k, right)| {
                        row()
                            .h(32.0)
                            .items_center()
                            .child(
                                named()
                                    .child(el().w(14.0))
                                    .child(ic(&icons::LOCK, 12.0, t.ink3))
                                    .child(cut(k, MONO, t.ink).test_id(".name")),
                            )
                            .children(about(t, right))
                            .test_id("collection-key")
                    })),
            );
        }
        e
    });
    let cols = col()
        .mt(28.0)
        .child(
            table_title(t, "Collections").child(gap()).child(
                button(
                    t,
                    Kind::Secondary,
                    Some(&icons::PLUS),
                    "Add key in browser",
                    "",
                    Act::AddKey,
                )
                .key("add-key")
                .test_id("add-key"),
            ),
        )
        .child(
            col()
                .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
                .children(cols),
        );
    let (outer, inner) = tables("vault");
    outer.child(inner.child(access).child(cols))
}
