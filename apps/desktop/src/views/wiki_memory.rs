//! The wiki's memory on screen, in the web's order and words: above the body the kind, the
//! draft and review banners, agents' suggestions, the Stand, the agent notes and a playbook
//! (`DocMemoryTop`); below it the Verlauf (`DocMemoryBottom`); and behind the page tree the
//! quiet views "Ruhend & Verblasst" (`MemoryArchive`, `MemoryPeriods`) and "Import-Prüfung"
//! (`ImportReview`).

use crate::i18n::messages;
use super::*;
use crate::wiki::Page;
use crate::wiki::memory::{self, Batch, Memory, View};

// ── Small pieces ─────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Plain,
    Warn,
    Draft,
    Ok,
    Gold,
}

fn pill(text: impl AsRef<str>, tone: Tone) -> El {
    let (fill, border, color) = match tone {
        Tone::Plain => (fill_1(), line(), text_2()),
        Tone::Warn => (bernstein().alpha(0.14), bernstein().alpha(0.42), text_1()),
        Tone::Draft => (fill_1(), line_strong(), text_1()),
        Tone::Ok => (minze().alpha(0.14), minze().alpha(0.4), text_1()),
        Tone::Gold => (bernstein().alpha(0.1), bernstein().alpha(0.3), text_2()),
    };
    row().h(24.0).px(9.0).center_y().radius(999.0).fill(fill).border(1.0, border).child(label(text, META, color))
}

/// A small button: `primary` is the one action that matters in its row.
fn button(key: &str, caption: &str, primary: bool, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let face = row()
        .key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .press_on_return()
        .h(30.0)
        .px(12.0)
        .center_y()
        .radius(999.0)
        .press_scale(0.965)
        .motion(rune::tok::motion::SNAPPY)
        .focus_ring(2.0, 2.0, strom().alpha(0.7))
        .on_press_tx(press);
    let face = if primary {
        face.fill(strom().alpha(0.2)).border(1.0, strom().alpha(0.55)).hover_fill(strom().alpha(0.3))
    } else {
        face.fill(fill_1()).border(1.0, line()).hover_fill(fill_2())
    };
    face.child(label(caption, META_STRONG, text_1()))
}

fn danger(key: &str, caption: &str, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    button(key, caption, false, press).fill(glut().alpha(0.12)).border(1.0, glut().alpha(0.45))
}

/// A page or project named in a list: it opens on a press.
fn title_link(key: &str, caption: &str, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    row()
        .key(key)
        .role("link")
        .label(caption)
        .focusable(true)
        .press_on_return()
        .radius(6.0)
        .focus_ring(2.0, 2.0, strom().alpha(0.7))
        .on_press_tx(press)
        .child(label(caption, STRONG, text_1()).wrap())
}

/// A quiet text link.
fn link(key: &str, caption: &str, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    row()
        .key(key)
        .role("link")
        .label(caption)
        .focusable(true)
        .press_on_return()
        .px(10.0)
        .py(4.0)
        .radius(8.0)
        .hover_fill(fill_1())
        .focus_ring(2.0, 2.0, strom().alpha(0.7))
        .on_press_tx(press)
        .child(label(caption, META, text_3()))
}

fn eyebrow(text: impl AsRef<str>) -> El {
    label(text, EYEBROW, text_2())
}

fn name_of(state: &State, handle: &str) -> String {
    state
        .model
        .data
        .as_ref()
        .and_then(|d| d.actor(None, Some(handle)))
        .map_or_else(|| handle.to_string(), |a| a.name.clone())
}

fn count(n: usize) -> String {
    n.to_string()
}

fn chars(text: &str) -> usize {
    text.chars().count()
}

fn card(key: &str) -> El {
    tile(col().key(key).w_full().padding(16.0).gap(8.0).radius(18.0))
}

fn quote(text: &str) -> El {
    row()
        .w_full()
        .pl(10.0)
        .border_sides([0.0, 0.0, 0.0, 2.0], line_strong())
        .child(label(messages::common_quoted(text), META, text_2()).wrap())
}

fn boxed(caption: &str, body: El) -> El {
    col().w_full().mt(6.0).padding(10.0).gap(4.0).radius(10.0).fill(ink().alpha(0.18)).child(label(caption, EYEBROW, text_3())).child(body)
}

// Fields edited in place. Each falls back to the wiki's spare field when what it edits closed.

fn stand_field(s: &mut State) -> &mut TextEdit {
    if s.wiki.page.as_ref().is_some_and(|p| p.mem.stand.is_some()) {
        return s.wiki.page.as_mut().and_then(|p| p.mem.stand.as_mut()).expect("checked");
    }
    &mut s.wiki.spare
}

fn notes_field(s: &mut State) -> &mut TextEdit {
    if s.wiki.page.as_ref().is_some_and(|p| p.mem.notes.is_some()) {
        return s.wiki.page.as_mut().and_then(|p| p.mem.notes.as_mut()).expect("checked");
    }
    &mut s.wiki.spare
}

fn source_field(s: &mut State) -> &mut TextEdit {
    if s.wiki.page.as_ref().is_some_and(|p| p.mem.entry.is_some()) {
        return &mut s.wiki.page.as_mut().and_then(|p| p.mem.entry.as_mut()).expect("checked").source;
    }
    &mut s.wiki.spare
}

fn entry_field(s: &mut State) -> &mut TextEdit {
    if s.wiki.page.as_ref().is_some_and(|p| p.mem.entry.is_some()) {
        return &mut s.wiki.page.as_mut().and_then(|p| p.mem.entry.as_mut()).expect("checked").text;
    }
    &mut s.wiki.spare
}

fn imported_field(s: &mut State) -> &mut TextEdit {
    if s.wiki.views.editing.is_some() {
        return &mut s.wiki.views.editing.as_mut().expect("checked").2;
    }
    &mut s.wiki.spare
}

/// A person's Stand, agent notes and facts have no length cap on the server
/// (packages/core/src/text-limits.ts), so these fields do not cap them either.
fn area(value: &TextEdit, key: &str, caption: &str, hint: &str, mono: bool) -> rune::El {
    well(
        text_input(value, if mono { MONO } else { BODY })
            .key(key)
            .label(caption)
            .w_full()
            .min_h(92.0)
            .padding(12.0)
            .radius(12.0)
            .color(text_1())
            .return_inserts_newline(true),
    )
    .placeholder(hint, text_3())
}

fn counter(text: &str) -> El {
    label(messages::desktop_wiki_memory_characters(chars(text) as i64), META, text_3())
}

// ── Above the body ───────────────────────────────────────────────────────────────────────────

/// Kind, banners, suggestions, Stand, agent notes and playbook (`DocMemoryTop`).
pub fn top(state: &State, page: &Page) -> El {
    let m = &page.mem.data;
    let mut out = col().key("wiki-memory").w_full().gap(12.0).pb(20.0).child(chips(page, m));
    if m.draft {
        out = out.child(
            row()
                .key("wiki-agent-draft")
                .role("status")
                .w_full()
                .px(16.0)
                .py(12.0)
                .gap(12.0)
                .center_y()
                .flex_wrap()
                .radius(16.0)
                .fill(fill_1())
                .border(1.0, line_strong())
                .child(
                    label(messages::desktop_wiki_memory_draft_hint(), META, text_1())
                        .wrap()
                        .grow(1.0)
                        .min_w(220.0)
                        .shrink(),
                )
                .child(
                    row()
                        .gap(6.0)
                        .child(button("wiki-approve", messages::desktop_wiki_memory_approve(), true, |s, tx| s.memory_verify("approve", tx)))
                        .child(button("wiki-reject", messages::desktop_wiki_memory_discard(), false, |s, tx| s.memory_reject_draft(tx))),
                ),
        );
    }
    if (m.stale || m.faded) && !m.draft {
        let text = if m.faded {
            messages::desktop_wiki_memory_hidden_hint()
        } else {
            messages::desktop_wiki_memory_review_expired()
        };
        out = out.child(
            row()
                .key("wiki-due")
                .role("status")
                .w_full()
                .px(16.0)
                .py(12.0)
                .gap(12.0)
                .center_y()
                .flex_wrap()
                .radius(16.0)
                .fill(bernstein().alpha(0.1))
                .border(1.0, bernstein().alpha(0.36))
                .child(label(text, META, text_1()).wrap().grow(1.0).min_w(220.0).shrink())
                .child(button("wiki-verify", if m.faded { messages::desktop_wiki_memory_unhide() } else { messages::desktop_wiki_memory_verify() }, true, |s, tx| {
                    s.memory_verify("verify", tx)
                })),
        );
    }
    if !m.suggestions_waiting().is_empty() {
        let mut waiting = row().key("wiki-suggestions-waiting").w_full().gap(12.0).flex_wrap();
        for w in m.suggestions_waiting() {
            waiting = waiting.child(label(messages::desktop_wiki_memory_suggestions_waiting_for(w.count, &w.recipient), META, text_3()));
        }
        out = out.child(waiting);
    }
    if !m.suggestions().is_empty() {
        let mut list = col().key("wiki-suggestions").label(messages::desktop_wiki_memory_pending_suggestions()).w_full().gap(8.0);
        for sug in m.suggestions() {
            list = list.child(suggestion(state, page, sug));
        }
        out = out.child(list);
    }
    if m.structured() || page.mem.stand.is_some() {
        out = out.child(stand(page));
    }
    if m.agent_notes.is_some() || page.mem.notes.is_some() || m.structured() {
        out = out.child(notes(page));
    }
    if m.kind() == "playbook" {
        if let Some(playbook) = &m.playbook {
            out = out.child(playbook_card(state, playbook));
        }
    }
    out
}

fn chips(page: &Page, m: &Memory) -> El {
    let mut row_ = row().key("wiki-memory-chips").w_full().gap(8.0).center_y().flex_wrap().child(pill(memory::doc_kind_label(m.kind()), Tone::Plain));
    if let Some(entity) = m.entity_type.as_deref().filter(|e| !e.is_empty()) {
        row_ = row_.child(pill(entity, Tone::Plain));
    }
    if m.draft {
        row_ = row_.child(pill(messages::labels_status_draft(), Tone::Draft));
    }
    if m.faded {
        row_ = row_.child(pill(messages::desktop_wiki_memory_hidden(), Tone::Warn));
    }
    if !m.faded && m.stale {
        row_ = row_.child(pill(messages::desktop_wiki_memory_review(), Tone::Warn));
    }
    if let Some(at) = m.verified_at.as_deref().filter(|_| !m.stale && !m.faded) {
        row_ = row_.child(
            row()
                .key("wiki-verified")
                .h(24.0)
                .px(9.0)
                .gap(5.0)
                .center_y()
                .radius(999.0)
                .fill(minze().alpha(0.14))
                .border(1.0, minze().alpha(0.4))
                .child(icon(&icons::CHECK, 12.0, minze()))
                .child(label(messages::desktop_wiki_memory_verified_on(memory::short_date(at)), META, text_1())),
        );
    }
    if let Some(aliases) = m.aliases.as_ref().filter(|a| !a.is_empty()) {
        row_ = row_.child(label(messages::desktop_wiki_memory_aliases(aliases.join(", ")), META, text_3()));
    }
    if m.fixed {
        row_ = row_.child(pill(messages::desktop_wiki_memory_lock_status(), Tone::Gold).key("wiki-fixed"));
    }
    if !m.draft {
        // A person marks the page fixed: agents then only propose (`personApproves`).
        let (caption, help) = if m.fixed {
            (messages::desktop_wiki_memory_unlock(), messages::desktop_wiki_memory_unlock_hint())
        } else {
            (messages::desktop_wiki_memory_lock(), messages::desktop_wiki_memory_lock_hint())
        };
        row_ = row_.child(el().grow(1.0)).child(
            row()
                .key("wiki-fixed-toggle")
                .role("button")
                .label(caption)
                .help(help)
                .focusable(true)
                .press_on_return()
                .h(26.0)
                .px(9.0)
                .center_y()
                .radius(999.0)
                .hover_fill(fill_2())
                .focus_ring(2.0, 2.0, strom().alpha(0.7))
                .disabled(page.mem.busy.is_some())
                .on_press_tx(|s: &mut State, tx: &mut Tx| s.memory_toggle_fixed(tx))
                .child(label(caption, META, text_3())),
        );
    }
    row_
}

fn suggestion(state: &State, page: &Page, sug: &memory::Suggestion) -> El {
    let who = if sug.author.is_empty() { messages::labels_weight_easy_hint().to_string() } else { name_of(state, &sug.author) };
    // Who suggests it on the first line, beside the decision; why under it, wrapped in full.
    let mut title = col()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(2.0)
        .child(label(messages::desktop_wiki_memory_suggested_by(who), META_STRONG, text_1()).w_full().wrap());
    if let Some(reason) = sug.reason.as_deref().filter(|r| !r.is_empty()) {
        title = title.child(label(reason, META, text_2()).w_full().wrap().key(format!("wiki-suggestion-reason-{}", sug.id)));
    }
    let (apply, dismiss) = (sug.id.clone(), sug.id.clone());
    let head = row()
        .w_full()
        .gap(12.0)
        .items_start()
        .child(title)
        .child(
            row()
                .gap(6.0)
                .child(button(&format!("wiki-suggestion-apply-{}", sug.id), messages::desktop_wiki_memory_accept(), true, move |s, tx| s.memory_resolve(&apply, true, tx)))
                .child(button(&format!("wiki-suggestion-dismiss-{}", sug.id), messages::desktop_wiki_memory_discard(), false, move |s, tx| s.memory_resolve(&dismiss, false, tx))),
        );
    let mut card = col()
        .key(format!("wiki-suggestion-{}", sug.id))
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(2.0)
        .radius(16.0)
        .fill(if theme::plain() { fill_1() } else { glut().alpha(0.08) })
        .border(1.0, if theme::plain() { line_strong() } else { glut().alpha(0.34) })
        .child(head);
    if let Some(title) = sug.title.as_deref().filter(|t| *t != page.doc.title) {
        card = card.child(boxed(messages::desktop_wiki_memory_proposed_title(), label(title, BODY, text_1()).wrap()));
    }
    if let Some(stand) = &sug.stand_md {
        card = card.child(boxed(messages::desktop_wiki_memory_proposed_status(), label(stand, BODY, text_1()).wrap().key(format!("wiki-suggestion-stand-{}", sug.id))));
    }
    if let Some(notes) = &sug.agent_notes {
        card = card.child(boxed(messages::desktop_wiki_memory_proposed_agent_notes(), label(notes, MONO, text_2()).wrap()));
    }
    if let Some(body) = &sug.body_md {
        // What the body change would do, line by line, so it is decided knowingly.
        let (gone, came) = memory::changed_lines(&page.saved_body, body);
        let mut lines = col().w_full().gap(2.0);
        for line in gone.iter().take(12) {
            lines = lines.child(label(format!("− {line}"), MONO, glut()).wrap());
        }
        for line in came.iter().take(12) {
            lines = lines.child(label(format!("+ {line}"), MONO, minze()).wrap());
        }
        if gone.is_empty() && came.is_empty() {
            lines = lines.child(label(messages::desktop_wiki_memory_no_text_change(), META, text_3()));
        }
        card = card.child(boxed(messages::desktop_wiki_memory_proposed_text(), lines.key(format!("wiki-suggestion-body-{}", sug.id))));
    }
    if let Some(playbook) = &sug.playbook {
        card = card.child(
            row()
                .w_full()
                .mt(6.0)
                .padding(10.0)
                .radius(10.0)
                .fill(ink().alpha(0.18))
                .child(label(messages::desktop_wiki_memory_playbook_proposed(&playbook.purpose, playbook.steps.len() as i64), META, text_2()).wrap()),
        );
    }
    card
}

fn stand(page: &Page) -> El {
    let m = &page.mem.data;
    let sources = m.stand_sources.as_ref().map_or(0, Vec::len);
    let mut meta = row().gap(8.0).center_y().flex_wrap().child(eyebrow(messages::desktop_wiki_memory_status()));
    if let Some(at) = &m.stand_updated_at {
        meta = meta.child(label(messages::desktop_wiki_memory_updated_at(memory::short_date(at)), META, text_3()));
    }
    if sources > 0 {
        meta = meta.child(label(messages::desktop_wiki_memory_source_count(sources as i64), META, text_3()));
    }
    let mut actions = row().gap(6.0);
    if !m.stale && !m.faded {
        actions = actions.child(button("wiki-stand-verify", messages::desktop_wiki_memory_verify(), false, |s, tx| s.memory_verify("verify-inline", tx)));
    }
    if page.mem.stand.is_none() {
        actions = actions.child(button("wiki-stand-edit", messages::desktop_wiki_memory_edit(), false, |s, tx| {
            s.memory_edit_stand();
            tx.focus("wiki-stand-input", true);
        }));
    }
    let mut out = card("wiki-stand")
        .label(messages::desktop_wiki_memory_current_status())
        .child(row().w_full().gap(8.0).center_y().flex_wrap().child(meta.grow(1.0).min_w(0.0).shrink()).child(actions));
    out = match (&page.mem.stand, m.stand_md.as_deref().filter(|s| !s.is_empty())) {
        (Some(edit), _) => out.child(
            col()
                .w_full()
                .gap(8.0)
                .pt(4.0)
                .child(
                    area(edit, "wiki-stand-input", messages::desktop_wiki_memory_status(), messages::desktop_wiki_memory_current_status_placeholder(), false)
                        .on_edit(stand_field),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .center_y()
                        .child(counter(&edit.text).grow(1.0))
                        .child(button("wiki-stand-cancel", messages::desktop_wiki_memory_cancel(), false, |s, _| {
                            if let Some(page) = s.wiki.page.as_mut() {
                                page.mem.stand = None;
                            }
                        }))
                        .child(button("wiki-stand-save", messages::settings_save(), true, |s, tx| s.memory_save_stand(tx))),
                ),
        ),
        (None, Some(text)) => out.child(label(text, LEDE, text_1()).key("wiki-stand-text").wrap().w_full()),
        (None, None) => out.child(label(messages::desktop_wiki_memory_no_status(), META, text_3())),
    };
    out
}

fn notes(page: &Page) -> El {
    let m = &page.mem.data;
    let size = m.agent_notes.as_deref().filter(|n| !n.is_empty()).map_or(messages::desktop_wiki_memory_empty().to_string(), |n| messages::desktop_wiki_memory_characters(chars(n) as i64));
    let open = page.mem.notes_open;
    let head = row()
        .key("wiki-notes-toggle")
        .role("button")
        .label(messages::desktop_wiki_memory_agent_notes())
        .focusable(true)
        .press_on_return()
        .w_full()
        .gap(8.0)
        .center_y()
        .focus_ring(2.0, 2.0, strom().alpha(0.7))
        .on_press_tx(|s: &mut State, _| {
            if let Some(page) = s.wiki.page.as_mut() {
                page.mem.notes_open = !page.mem.notes_open;
            }
        })
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .gap(6.0)
                .child(label(messages::desktop_wiki_memory_agent_notes(), META_STRONG, text_2()))
                .child(label(messages::desktop_wiki_memory_technical_context(size), META, text_3()).truncate().shrink().min_w(0.0)),
        )
        .child(label(if open { messages::desktop_wiki_memory_collapse() } else { messages::desktop_wiki_memory_expand() }, META, text_3()));
    let mut out = col().key("wiki-notes").w_full().px(16.0).py(12.0).gap(10.0).radius(16.0).fill(fill_1()).border(1.0, line()).child(head);
    if !open {
        return out;
    }
    let mut inner = col().w_full().gap(8.0).pt(10.0).border_sides([1.0, 0.0, 0.0, 0.0], line());
    inner = match &page.mem.notes {
        Some(edit) => inner
            .child(area(edit, "wiki-notes-input", messages::desktop_wiki_memory_agent_notes(), messages::desktop_wiki_memory_agent_notes_placeholder(), true).on_edit(notes_field))
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(counter(&edit.text).grow(1.0))
                    .child(button("wiki-notes-cancel", messages::desktop_wiki_memory_cancel(), false, |s, _| {
                        if let Some(page) = s.wiki.page.as_mut() {
                            page.mem.notes = None;
                        }
                    }))
                    .child(button("wiki-notes-save", messages::settings_save(), true, |s, tx| s.memory_save_notes(tx))),
            ),
        None => inner
            .child(match m.agent_notes.as_deref().filter(|n| !n.is_empty()) {
                Some(text) => label(text, MONO, text_2()).key("wiki-notes-text").wrap().w_full(),
                None => label(messages::desktop_wiki_memory_no_agent_notes(), META, text_3()),
            })
            .child(row().w_full().justify_end().child(button("wiki-notes-edit", messages::desktop_wiki_memory_edit(), false, |s, tx| {
                s.memory_edit_notes();
                tx.focus("wiki-notes-input", true);
            }))),
    };
    out = out.child(inner);
    out
}

fn playbook_card(state: &State, playbook: &memory::Playbook) -> El {
    let page_mem = state.wiki.page.as_ref().map(|p| &p.mem);
    let mut head = row().w_full().gap(12.0).flex_wrap().child(
        col()
            .grow(1.0)
            .min_w(240.0)
            .shrink()
            .gap(4.0)
            .child(eyebrow(messages::desktop_wiki_memory_playbook_flow()))
            .child(label(&playbook.purpose, STRONG, text_1()).wrap())
            .child(label(messages::desktop_wiki_memory_when_to_use(&playbook.when_to_use), META, text_2()).wrap()),
    );
    if let Some((_, name)) = state.memory_run_project() {
        head = head.child(
            row()
                .gap(6.0)
                .center_y()
                .child(
                    button("wiki-playbook-project", &name, false, |s, _| {
                        if let Some(page) = s.wiki.page.as_mut() {
                            page.mem.project_menu = !page.mem.project_menu;
                        }
                    })
                    .label(messages::desktop_wiki_memory_choose_playbook_project())
                    .gap(6.0)
                    .child(icon(&icons::CHEVRON, 12.0, text_3()).rotate(std::f32::consts::FRAC_PI_2)),
                )
                .child(button("wiki-playbook-run", messages::desktop_wiki_memory_playbook_start(), true, |s, tx| s.memory_run_playbook(tx))),
        );
    }
    let mut out = card("wiki-playbook").label(messages::desktop_wiki_memory_playbook()).child(head);
    if page_mem.is_some_and(|m| m.project_menu) {
        let mut options = row().key("wiki-playbook-projects").label(messages::desktop_wiki_memory_choose_playbook_project()).w_full().gap(6.0).flex_wrap();
        for project in state.model.data.iter().flat_map(|d| &d.projects).filter(|p| p.archived_at.is_none()) {
            let slug = project.slug.clone();
            options = options.child(button(&format!("wiki-playbook-project-{}", project.slug), &project.name, false, move |s, _| {
                if let Some(page) = s.wiki.page.as_mut() {
                    page.mem.run_project = Some(slug.clone());
                    page.mem.project_menu = false;
                }
            }));
        }
        out = out.child(options);
    }
    if !playbook.requires.is_empty() {
        let mut needs = row().w_full().gap(6.0).center_y().flex_wrap().child(label(messages::desktop_wiki_memory_requirements(), META, text_3()));
        for need in &playbook.requires {
            needs = needs.child(pill(need, Tone::Plain));
        }
        out = out.child(needs);
    }
    let mut steps = col().key("wiki-playbook-steps").w_full().gap(8.0).pt(10.0).border_sides([1.0, 0.0, 0.0, 0.0], line());
    for (index, step) in playbook.steps.iter().enumerate() {
        let mut line_ = row().w_full().gap(8.0).center_y().flex_wrap().child(label(&step.title, STRONG, text_1()).wrap());
        if step.requires_approval == Some(true) {
            line_ = line_.child(pill(messages::desktop_wiki_memory_needs_approval(), Tone::Gold));
        }
        if let Some(day) = step.day_offset {
            line_ = line_.child(label(messages::desktop_wiki_memory_offset_day(day), META, text_3()));
        }
        let mut body = col().grow(1.0).min_w(0.0).shrink().gap(2.0).child(line_);
        if let Some(text) = step.body.as_deref().filter(|b| !b.is_empty()) {
            body = body.child(label(text, META, text_2()).wrap());
        }
        steps = steps.child(
            row()
                .key(format!("wiki-playbook-step-{index}"))
                .w_full()
                .px(12.0)
                .py(8.0)
                .gap(10.0)
                .radius(12.0)
                .fill(fill_1())
                .child(el().size(20.0, 20.0).radius(999.0).fill(fill_2()).center().child(label(count(index + 1), KEY, text_2())))
                .child(body),
        );
    }
    out.child(steps)
}

// ── Below the body ───────────────────────────────────────────────────────────────────────────

/// The Verlauf, newest first, and a new entry with a source (`DocMemoryBottom`).
pub fn bottom(state: &State, page: &Page) -> El {
    let m = &page.mem.data;
    let entries = m.verlauf();
    let total = entries.len() + m.older_verlauf_count.max(0) as usize;
    let mut out = col()
        .key("wiki-verlauf")
        .label(messages::nav_history())
        .w_full()
        .mt(36.0)
        .pt(22.0)
        .gap(10.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], line())
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(eyebrow(messages::desktop_wiki_memory_history_count(total)).grow(1.0))
                .children((!state.wiki.locked).then(|| {
                    ghost("wiki-verlauf-add", messages::desktop_wiki_memory_add_entry(), Some(&icons::PLUS), |s, tx| {
                        s.memory_open_entry();
                        tx.focus("wiki-entry-source", true);
                    })
                })),
        );
    if let Some(form) = &page.mem.entry {
        out = out.child(entry_form(form));
    }
    if entries.is_empty() {
        out = out.child(label(messages::desktop_wiki_memory_no_history_entries(), META, text_3()));
    }
    for entry in entries {
        out = out.child(entry_row(state, entry));
    }
    if m.older_verlauf_count > 0 {
        let n = m.older_verlauf_count;
        let caption = if page.mem.busy.as_deref() == Some("older") {
            messages::desktop_wiki_memory_loading_short().to_string()
        } else {
            messages::desktop_wiki_memory_show_older(n as i64)
        };
        out = out.child(row().child(button("wiki-verlauf-older", &caption, false, |s, tx| s.memory_all_verlauf(tx))));
    }
    out
}

fn entry_form(form: &memory::EntryForm) -> El {
    let mut kinds = row().key("wiki-entry-kind").label(messages::desktop_wiki_memory_entry_type()).gap(4.0).flex_wrap();
    for (index, (_, caption)) in memory::entry_kinds().iter().enumerate() {
        let selected = form.kind == index;
        let mut face = row()
            .key(format!("wiki-entry-kind-{index}"))
            .role("radio")
            .label(*caption)
            .focusable(true)
            .press_on_return()
            .h(30.0)
            .px(11.0)
            .center_y()
            .radius(999.0)
            .focus_ring(2.0, 2.0, strom().alpha(0.7))
            .on_press_tx(move |s: &mut State, _| {
                if let Some(form) = s.wiki.page.as_mut().and_then(|p| p.mem.entry.as_mut()) {
                    form.kind = index;
                }
            })
            .child(label(*caption, META_STRONG, if selected { text_1() } else { text_2() }));
        face = if selected { face.fill(fill_2()).border(1.0, line_strong()) } else { face.hover_fill(fill_1()) };
        kinds = kinds.child(face);
    }
    let ready = !form.text.text.trim().is_empty() && !form.source.text.trim().is_empty();
    col()
        .key("wiki-entry-form")
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .radius(16.0)
        .fill(fill_1())
        .border(1.0, line())
        .child(
            row().w_full().gap(8.0).center_y().flex_wrap().child(kinds).child(
                el().grow(1.0).min_w(200.0).child(
                    input(&form.source, "wiki-entry-source", messages::desktop_wiki_memory_source(), messages::desktop_wiki_memory_source_example()).max_len(crate::text_limits::FACT_SOURCE).on_edit(source_field),
                ),
            ),
        )
        .child(area(&form.text, "wiki-entry-text", messages::desktop_wiki_memory_entry(), messages::desktop_wiki_memory_entry_prompt(), false).min_h(64.0).on_edit(entry_field))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .justify_end()
                .child(button("wiki-entry-cancel", messages::desktop_wiki_memory_cancel(), false, |s, _| {
                    if let Some(page) = s.wiki.page.as_mut() {
                        page.mem.entry = None;
                    }
                }))
                .child(button("wiki-entry-save", messages::settings_save(), ready, |s, tx| s.memory_save_entry(tx)).opacity(if ready { 1.0 } else { 0.5 })),
        )
}

fn entry_row(state: &State, entry: &memory::Entry) -> El {
    let mut meta = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .flex_wrap()
        .child(label(memory::short_date(&entry.at), META, text_3()).help(crate::wiki::model::edited_at(&entry.at)))
        .child(label("·", META, text_3()))
        .child(label(memory::entry_kind_label(&entry.kind), META_STRONG, text_2()))
        .child(label("·", META, text_3()))
        .child(label(messages::desktop_wiki_memory_source_name(&entry.source), META, text_3()).wrap().shrink().min_w(0.0));
    if let Some(said) = entry.said_by.as_deref().filter(|s| !s.is_empty()) {
        meta = meta.child(label(format!("· {said}"), META, text_3()));
    }
    // Who wrote it: an agent's entry is labelled with its author (docs/memory.md).
    if let Some(actor) = entry.actor.as_deref() {
        let who = name_of(state, actor);
        let caption = if entry.actor_kind.as_deref() == Some("agent") { messages::desktop_wiki_memory_entry_by_agent(who) } else { messages::desktop_wiki_memory_entry_by(who) };
        meta = meta.child(label(caption, META, text_3()));
    }
    if let Some(status) = entry.status.as_deref().filter(|s| !s.is_empty()) {
        meta = meta.child(pill(status, Tone::Plain));
    }
    let mut out = col()
        .key(format!("wiki-entry-{}", entry.id))
        .w_full()
        .px(14.0)
        .py(10.0)
        .gap(4.0)
        .radius(14.0)
        .fill(fill_1())
        .border(1.0, line())
        .child(meta)
        .child(label(&entry.text, BODY, text_1()).wrap().w_full());
    if let Some(text) = entry.quote.as_deref().filter(|q| !q.is_empty()) {
        out = out.child(quote(text));
    }
    out
}

// ── Behind the page tree ─────────────────────────────────────────────────────────────────────

/// Quiet links at the foot of the tree; the import link shows only when a batch exists.
pub fn links(state: &State) -> El {
    let mut out = row()
        .key("wiki-memory-links")
        .label(messages::desktop_wiki_memory_other_wiki_views())
        .w_full()
        .pt(4.0)
        .pl(4.0)
        .gap(4.0)
        .flex_wrap()
        .child(link("wiki-view-archive", messages::desktop_wiki_memory_dormant_faded(), |s, tx| s.memory_show(View::Archive, tx)));
    if let Some(pending) = state.wiki.views.pending_imports() {
        let caption = if pending > 0 { messages::desktop_wiki_memory_import_review_count(pending) } else { messages::desktop_wiki_memory_import_review().to_string() };
        out = out.child(link("wiki-view-import", &caption, |s, tx| s.memory_show(View::Import, tx)));
    }
    out
}

/// One of the quiet views, with a way back to the pages.
pub fn view(state: &State, view: View) -> El {
    let back = row().child(link("wiki-view-back", messages::desktop_wiki_memory_back_to_pages(), |s, tx| s.wiki_show(tx)));
    let body = match view {
        View::Archive => archive(state),
        View::Import => imports(state),
    };
    col().key(if view == View::Archive { "wiki-archive-view" } else { "wiki-import-view" }).w_full().pt(16.0).gap(16.0).child(back).child(body)
}

fn section_head(key: &str, title: String, note: Option<&str>) -> El {
    row()
        .key(key)
        .w_full()
        .gap(10.0)
        .items_end()
        .flex_wrap()
        .child(label(title, TITLE, text_1()))
        .children(note.map(|n| label(n, META, text_3())))
}

fn empty_state(key: &str, text: &str) -> El {
    col().key(key).w_full().py(40.0).items_center().child(label(text, LEDE, text_2()).wrap())
}

fn archive(state: &State) -> El {
    let views = &state.wiki.views;
    let Some(data) = &views.archive else {
        return label(messages::desktop_wiki_memory_loading(), LEDE, text_3());
    };
    let dormant: Vec<&memory::ProjectRow> = data.projects.iter().filter(|p| p.dormant_at.is_some() && p.archived_at.is_none()).collect();
    let archived: Vec<&memory::ProjectRow> = data.projects.iter().filter(|p| p.archived_at.is_some()).collect();
    let fading = views.fading();
    let owner = state.model.data.as_ref().is_some_and(|d| d.me.role == "owner");
    if dormant.is_empty() && archived.is_empty() && fading.is_empty() {
        let mut out = col().w_full().gap(16.0).child(empty_state("wiki-archive-empty", messages::desktop_wiki_memory_nothing_dormant()));
        if owner {
            out = out.child(periods(state));
        }
        return out;
    }
    let mut out = col().w_full().gap(24.0);

    let mut sleeping = col().key("wiki-dormant").label(messages::desktop_wiki_memory_dormant_projects()).w_full().gap(8.0).child(section_head(
        "wiki-dormant-head",
        messages::desktop_wiki_memory_dormant_project_count(dormant.len()),
        Some(messages::desktop_wiki_memory_dormant_hint()),
    ));
    if dormant.is_empty() {
        sleeping = sleeping.child(label(messages::desktop_wiki_memory_no_dormant_projects(), META, text_3()));
    }
    for project in dormant {
        let since = project.dormant_at.as_deref().and_then(|at| ago(Some(at))).unwrap_or_else(|| messages::desktop_wiki_memory_some_time().into());
        let mut line_ = messages::desktop_wiki_memory_dormant_since(since);
        if let Some(status) = project.status_text.as_deref().filter(|s| !s.is_empty()) {
            line_.push_str(&format!(" · {status}"));
        }
        let (slug, name) = (project.slug.clone(), project.name.clone());
        let open = project.slug.clone();
        sleeping = sleeping.child(
            tile(row().key(format!("wiki-dormant-{}", project.slug)).w_full().px(14.0).py(10.0).gap(10.0).center_y().flex_wrap().radius(14.0))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(200.0)
                        .shrink()
                        .gap(2.0)
                        .child(title_link(&format!("wiki-dormant-open-{}", project.slug), &project.name, move |s, tx| s.show_project(&open, tx)))
                        .child(label(line_, META, text_3()).wrap()),
                )
                .child(pill(messages::desktop_wiki_memory_dormant(), Tone::Plain))
                .child(button(&format!("wiki-wake-{}", project.slug), messages::desktop_wiki_memory_wake(), true, move |s, tx| s.memory_wake(&slug, &name, tx))),
        );
    }
    out = out.child(sleeping);

    let mut pages = col().key("wiki-fading").label(messages::desktop_wiki_memory_fading_pages()).w_full().gap(8.0).child(section_head(
        "wiki-fading-head",
        messages::desktop_wiki_memory_fading_page_count(fading.len()),
        Some(messages::desktop_wiki_memory_still_searchable()),
    ));
    if fading.is_empty() {
        pages = pages.child(label(messages::desktop_wiki_memory_all_pages_current(), META, text_3()));
    }
    for doc in fading {
        let mut title = row()
            .gap(8.0)
            .center_y()
            .flex_wrap()
            .child({
                let slug = doc.slug.clone();
                title_link(&format!("wiki-fading-open-{}", doc.slug), &doc.title, move |s, tx| s.wiki_open(&slug, tx))
            });
        if doc.draft {
            title = title.child(pill(messages::labels_status_draft(), Tone::Draft));
        }
        if doc.faded {
            title = title.child(pill(messages::desktop_wiki_memory_hidden(), Tone::Warn));
        }
        if !doc.faded && doc.stale {
            title = title.child(pill(messages::desktop_wiki_memory_review(), Tone::Warn));
        }
        let when = ago(Some(&doc.updated_at)).unwrap_or_default();
        let meta = messages::desktop_wiki_memory_last_changed(doc.project.as_deref().unwrap_or(messages::desktop_wiki_memory_general()), when);
        let mut actions = row().gap(6.0);
        if doc.draft {
            let (a, b) = (doc.slug.clone(), doc.slug.clone());
            actions = actions
                .child(button(&format!("wiki-approve-{}", doc.slug), messages::desktop_wiki_memory_approve(), true, move |s, tx| s.memory_verify_listed(&a, tx)))
                .child(button(&format!("wiki-reject-{}", doc.slug), messages::desktop_wiki_memory_discard(), false, move |s, tx| s.memory_reject_listed(&b, tx)));
        } else {
            let slug = doc.slug.clone();
            let caption = if doc.faded { messages::desktop_wiki_memory_unhide() } else { messages::desktop_wiki_memory_verify() };
            actions = actions.child(button(&format!("wiki-verify-{}", doc.slug), caption, true, move |s, tx| s.memory_verify_listed(&slug, tx)));
        }
        pages = pages.child(
            tile(row().key(format!("wiki-fading-{}", doc.slug)).w_full().px(14.0).py(10.0).gap(10.0).center_y().flex_wrap().radius(14.0))
                .child(col().grow(1.0).min_w(200.0).shrink().gap(2.0).child(title).child(label(meta, META, text_3()).wrap()))
                .child(actions),
        );
    }
    out = out.child(pages);

    if !archived.is_empty() {
        let mut list = col().key("wiki-archived-projects").w_full().gap(6.0).child(section_head(
            "wiki-archived-projects-head",
            messages::desktop_wiki_memory_archived_project_count(archived.len()),
            None,
        ));
        for project in archived {
            let open = project.slug.clone();
            list = list.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(link(&format!("wiki-archived-project-{}", project.slug), &project.name, move |s, tx| s.show_project(&open, tx)))
                    .child(pill(messages::desktop_wiki_memory_archived(), Tone::Plain)),
            );
        }
        out = out.child(list);
    }
    if owner {
        out = out.child(periods(state));
    }
    out
}

/// The owner's fade and sleep periods for the whole workspace.
fn periods(state: &State) -> El {
    let views = &state.wiki.views;
    if views.periods.is_none() {
        return el();
    }
    let [dormant, pages, playbooks] = &views.period_fields;
    let field = |edit: &TextEdit, key: &str, caption: &str, on: fn(&mut State) -> &mut TextEdit| {
        col()
            .grow(1.0)
            .min_w(150.0)
            .gap(5.0)
            .child(label(caption, META_STRONG, text_2()))
            .child(input(edit, key, caption, "").max_len(3).on_edit(on))
    };
    let busy = views.busy.as_deref() == Some("periods");
    tile(col().key("wiki-periods").label(messages::desktop_wiki_memory_workspace_intervals()).w_full().padding(16.0).gap(12.0).radius(18.0))
        .child(label(messages::desktop_wiki_memory_workspace_intervals(), TITLE, text_1()))
        .child(
            row()
                .w_full()
                .gap(12.0)
                .flex_wrap()
                .child(field(dormant, "wiki-period-dormant", messages::desktop_wiki_memory_project_dormant_days(), |s| &mut s.wiki.views.period_fields[0]))
                .child(field(pages, "wiki-period-pages", messages::desktop_wiki_memory_page_review_days(), |s| &mut s.wiki.views.period_fields[1]))
                .child(field(playbooks, "wiki-period-playbooks", messages::desktop_wiki_memory_playbook_review_days(), |s| &mut s.wiki.views.period_fields[2])),
        )
        .child(row().w_full().justify_end().child(button(
            "wiki-periods-save",
            if busy { messages::settings_saving() } else { messages::desktop_wiki_memory_save_intervals() },
            false,
            |s, tx| s.memory_save_periods(tx),
        )))
}

fn imports(state: &State) -> El {
    let views = &state.wiki.views;
    let Some(batches) = &views.imports else {
        return label(messages::desktop_wiki_memory_loading_imports(), LEDE, text_3());
    };
    let Some(active) = views.active_batch() else {
        return empty_state(
            "wiki-import-empty",
            messages::desktop_wiki_memory_no_imports(),
        );
    };
    let mut out = col().w_full().gap(18.0);
    if batches.len() > 1 {
        let mut pick = row().key("wiki-import-batches").w_full().gap(6.0).flex_wrap();
        for batch in batches {
            let id = batch.id.clone();
            pick = pick.child(button(
                &format!("wiki-import-batch-{}", batch.id),
                &messages::desktop_wiki_memory_batch_open_count(&batch.label, batch.pending_total),
                batch.id == active.id,
                move |s, _| s.memory_pick_batch(&id),
            ));
        }
        out = out.child(pick);
    }
    out = out.child(batch_head(active));
    for page in &active.pages {
        out = out.child(import_page(state, active, page));
    }
    if !active.tasks.is_empty() {
        let mut tasks = col().key("wiki-import-tasks").w_full().gap(6.0).child(label(messages::desktop_wiki_memory_suggested_task_count(active.tasks.len()), META_STRONG, text_2()));
        for task in &active.tasks {
            tasks = tasks.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(label(format!("Z-{}", task.num), MONO, text_3()))
                    .child(label(&task.title, BODY, text_1()).wrap().grow(1.0).shrink().min_w(0.0))
                    .child(match task.status.as_str() {
                        "draft" => pill(messages::labels_status_draft(), Tone::Draft),
                        "backlog" => pill(messages::labels_status_backlog(), Tone::Ok),
                        "todo" => pill(messages::labels_status_todo(), Tone::Ok),
                        "doing" => pill(messages::labels_status_doing(), Tone::Ok),
                        "review" => pill(messages::labels_status_review(), Tone::Ok),
                        "done" => pill(messages::labels_status_done(), Tone::Ok),
                        "trash" => pill(messages::labels_status_trash(), Tone::Ok),
                        _ => pill(&task.status, Tone::Ok),
                    }),
            );
        }
        out = out.child(tasks);
    }
    if !active.sidecar.is_empty() {
        let open = views.sidecar_open;
        let mut sidecar = col().key("wiki-import-sidecar").w_full().gap(6.0).child(
            row()
                .key("wiki-import-sidecar-toggle")
                .role("button")
                .label(messages::desktop_wiki_memory_uncertain_matches())
                .focusable(true)
                .press_on_return()
                .w_full()
                .on_press_tx(|s: &mut State, _| s.wiki.views.sidecar_open = !s.wiki.views.sidecar_open)
                .child(label(
                    messages::desktop_wiki_memory_uncertain_match_count(active.sidecar.len()),
                    META_STRONG,
                    text_2(),
                )),
        );
        if open {
            for item in active.sidecar.iter().take(30) {
                let page = item.title.as_deref().or(item.doc.as_deref()).unwrap_or(messages::desktop_wiki_memory_no_page());
                sidecar = sidecar.child(
                    label(format!("{page} ({} % · {}): {}", (item.confidence * 100.0).round() as i64, item.source, item.text), META, text_2()).wrap(),
                );
            }
        }
        out = out.child(sidecar);
    }
    out
}

fn batch_head(batch: &Batch) -> El {
    let when = ago(Some(&batch.created_at)).unwrap_or_default();
    let stats = messages::desktop_wiki_memory_batch_stats(&batch.actor, batch.stats.dropped_duplicates, batch.stats.filed, batch.stats.low_confidence, when);
    let mut head = row().key("wiki-import-head").w_full().gap(12.0).center_y().flex_wrap().child(
        col()
            .grow(1.0)
            .min_w(240.0)
            .shrink()
            .gap(4.0)
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .flex_wrap()
                    .child(label(&batch.label, CARD, text_1()).wrap())
                    .child(pill(messages::desktop_wiki_memory_open_count(batch.pending_total), if batch.pending_total > 0 { Tone::Gold } else { Tone::Ok })),
            )
            .child(label(stats, META, text_2()).wrap()),
    );
    if batch.event_id.is_some() {
        head = head.child(danger("wiki-import-revert", messages::desktop_wiki_memory_undo_import(), |s, tx| s.memory_revert_batch(tx)));
    }
    tile(col().w_full().padding(16.0).radius(18.0)).child(head)
}

fn import_page(state: &State, batch: &Batch, page: &memory::ImportPage) -> El {
    let pending = page.entries.iter().filter(|e| e.review_state == "pending").count();
    let slug = page.slug.clone();
    let mut title = row()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(title_link(&format!("wiki-import-open-{}", page.slug), &page.title, move |s, tx| s.wiki_open(&slug, tx)));
    if page.draft {
        title = title.child(pill(messages::desktop_wiki_memory_new_draft(), Tone::Draft));
    }
    title = title.child(pill(messages::desktop_wiki_memory_pending_source_count(pending, page.entries.len()), Tone::Plain));
    let mut head = row().w_full().gap(8.0).center_y().flex_wrap().child(title.grow(1.0).min_w(0.0).shrink());
    if pending > 0 {
        let (a, b) = (page.slug.clone(), page.slug.clone());
        head = head.child(
            row()
                .gap(6.0)
                .child(button(&format!("wiki-import-accept-all-{}", page.slug), messages::desktop_wiki_memory_accept_for_page(), true, move |s, tx| {
                    s.memory_review(&a, "accept_all", None, tx)
                }))
                .child(button(&format!("wiki-import-reject-all-{}", page.slug), messages::desktop_wiki_memory_discard_all(), false, move |s, tx| {
                    s.memory_review(&b, "reject_all", None, tx)
                })),
        );
    }
    let mut out = tile(col().key(format!("wiki-import-page-{}", page.slug)).w_full().padding(16.0).gap(10.0).radius(18.0)).child(head);
    for sug in page.suggestions.iter().filter(|s| s.resolved_at.is_none()) {
        let (a, b) = (sug.id.clone(), sug.id.clone());
        let caption = match sug.reason.as_deref().filter(|r| !r.is_empty()) {
            Some(reason) => messages::desktop_wiki_memory_stand_suggestion_reason(reason),
            None => messages::desktop_wiki_memory_stand_suggestion().to_string(),
        };
        let mut card = col()
            .key(format!("wiki-import-suggestion-{}", sug.id))
            .w_full()
            .padding(12.0)
            .gap(6.0)
            .radius(12.0)
            .fill(glut().alpha(0.08))
            .border(1.0, glut().alpha(0.3))
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .flex_wrap()
                    .child(label(caption, META_STRONG, text_1()).wrap().grow(1.0).min_w(0.0).shrink())
                    .child(
                        row()
                            .gap(6.0)
                            .child(button(&format!("wiki-import-suggestion-apply-{}", sug.id), messages::desktop_wiki_memory_accept(), true, move |s, tx| {
                                s.memory_resolve_imported(&a, true, tx)
                            }))
                            .child(button(&format!("wiki-import-suggestion-dismiss-{}", sug.id), messages::desktop_wiki_memory_discard(), false, move |s, tx| {
                                s.memory_resolve_imported(&b, false, tx)
                            })),
                    ),
            );
        if let Some(stand) = &sug.stand_md {
            card = card.child(label(stand, BODY, text_1()).wrap());
        }
        out = out.child(card);
    }
    let editing = state.wiki.views.editing.as_ref();
    for entry in &page.entries {
        let mut meta = messages::desktop_wiki_memory_source_name(&entry.source);
        if let Some(said) = entry.said_by.as_deref().filter(|s| !s.is_empty()) {
            meta.push_str(&format!(" · {said}"));
        }
        if let Some(confidence) = entry.confidence {
            meta.push_str(&messages::desktop_wiki_memory_confidence_suffix((confidence * 100.0).round() as i64));
        }
        let is_editing = editing.is_some_and(|(id, ..)| *id == entry.id);
        let mut text_col = col().grow(1.0).min_w(220.0).shrink().gap(4.0).child(label(meta, META, text_3()).wrap());
        if let (true, Some((_, _, edit))) = (is_editing, editing) {
            let (id, slug) = (entry.id.clone(), page.slug.clone());
            text_col = text_col
                .child(area(edit, &format!("wiki-import-edit-{}", entry.id), messages::desktop_wiki_memory_entry(), "", false).min_h(64.0).on_edit(imported_field))
                .child(
                    row()
                        .gap(6.0)
                        .child(button(&format!("wiki-import-edit-save-{}", entry.id), messages::desktop_wiki_memory_save_and_accept(), true, move |s, tx| {
                            s.memory_review(&slug, "edit", Some(&id), tx)
                        }))
                        .child(button(&format!("wiki-import-edit-cancel-{}", entry.id), messages::desktop_wiki_memory_cancel(), false, |s, _| s.wiki.views.editing = None)),
                );
        } else {
            text_col = text_col.child(label(&entry.text, BODY, text_1()).wrap().w_full());
        }
        if let Some(text) = entry.quote.as_deref().filter(|q| !q.is_empty()) {
            text_col = text_col.child(quote(text));
        }
        let state_el = if entry.review_state == "pending" {
            if is_editing {
                el()
            } else {
                let (a, b, c, slug_a, slug_b, slug_c) =
                    (entry.id.clone(), entry.id.clone(), entry.id.clone(), page.slug.clone(), page.slug.clone(), page.slug.clone());
                row()
                    .gap(6.0)
                    .child(button(&format!("wiki-import-accept-{}", entry.id), messages::desktop_wiki_memory_accept(), true, move |s, tx| {
                        s.memory_review(&slug_a, "accept", Some(&a), tx)
                    }))
                    .child(button(&format!("wiki-import-edit-open-{}", entry.id), messages::desktop_wiki_memory_edit(), false, move |s, tx| {
                        s.memory_edit_imported(&b, &slug_b);
                        tx.focus(&format!("wiki-import-edit-{b}"), true);
                    }))
                    .child(button(&format!("wiki-import-reject-{}", entry.id), messages::desktop_wiki_memory_discard(), false, move |s, tx| {
                        s.memory_review(&slug_c, "reject", Some(&c), tx)
                    }))
            }
        } else if entry.review_state == "accepted" {
            row().gap(5.0).center_y().child(icon(&icons::CHECK, 14.0, minze())).child(label(messages::desktop_wiki_memory_accepted(), META_STRONG, minze()))
        } else {
            label(messages::desktop_wiki_memory_discarded(), META, text_3())
        };
        out = out.child(
            row()
                .key(format!("wiki-import-entry-{}", entry.id))
                .w_full()
                .px(12.0)
                .py(10.0)
                .gap(10.0)
                .flex_wrap()
                .radius(12.0)
                .fill(fill_1())
                .child(text_col)
                .child(state_el),
        );
    }
    let _ = batch;
    out
}
