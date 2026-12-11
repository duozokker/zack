use crate::i18n::messages;
use super::*;
use crate::{Pick, Picker, transcripts::Form};
use rune::ScrollSpec;

pub fn scene(state: &mut State) {
    state.open_transcripts(&mut Tx::default());
}

pub fn paste_scene(state: &mut State) {
    scene(state);
    if let Some(form) = &mut state.capture.form {
        form.paste = true;
        form.text.text =
            messages::desktop_capture_mock_transcript().into();
        form.title.text = messages::desktop_capture_mock_desktop_meeting().into();
    }
}

pub fn button() -> El {
    ghost(
        "open-transcript",
        messages::desktop_capture_transcript_or_audio(),
        None,
        State::open_transcripts,
    )
}

fn close(state: &mut State, tx: &mut Tx) {
    state.capture.visible = false;
    state.capture.form = None;
    tx.blur();
}

pub fn dialog(state: &State, form: &Form, look: Look, _: &Cx<State>) -> El {
    let mut fields = col().w_full().gap(12.0);
    if let Some(file) = &form.file {
        fields = fields.child(
            tile(
                row()
                    .w_full()
                    .radius(16.0)
                    .padding(10.0)
                    .gap(8.0)
                    .center_y(),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(label(file, META_STRONG, text_1()).truncate())
                    .child(label(
                        messages::desktop_capture_word_count(form.text.text.split_whitespace().count() as i64),
                        META,
                        text_2(),
                    )),
            )
            .child(ghost(
                "transcript-file",
                messages::desktop_capture_other_file(),
                None,
                State::choose_source_file,
            )),
        );
    } else {
        fields = fields.child(
            row()
                .gap(8.0)
                .child(ghost(
                    "transcript-file",
                    messages::desktop_capture_pick_file(),
                    None,
                    State::choose_source_file,
                ))
                .child(ghost(
                    "transcript-paste",
                    if form.paste {
                        messages::desktop_capture_close_text_input()
                    } else {
                        messages::desktop_capture_paste_text()
                    },
                    None,
                    |state, tx| {
                        if let Some(form) = &mut state.capture.form {
                            form.paste = !form.paste;
                            form.error = None;
                            if form.paste {
                                tx.focus("transcript-text", true);
                            }
                        }
                    },
                )),
        );
    }
    if form.paste && form.file.is_none() {
        fields = fields.child(
            col()
                .w_full()
                .gap(5.0)
                .child(label(messages::desktop_capture_transcript(), META_STRONG, text_2()))
                .child(well(
                    text_input(&form.text, BODY)
                        .key("transcript-text")
                        .label(messages::desktop_capture_transcript())
                        .w_full()
                        .h(104.0)
                        .padding(12.0)
                        .radius(12.0)
                        .color(text_1())
                        .return_inserts_newline(true)
                        .on_edit(|state: &mut State| {
                            &mut state.capture.form.as_mut().unwrap().text
                        }),
                )),
        );
    }
    let editing = form.file.is_some() || form.paste;
    if editing {
        let project = state
            .model
            .data
            .as_ref()
            .and_then(|data| {
                data.projects
                    .iter()
                    .find(|p| Some(&p.slug) == form.project.as_ref())
            })
            .map_or(messages::desktop_capture_no_project(), |p| p.name.as_str());
        fields = fields
            .child(
                col()
                    .w_full()
                    .gap(5.0)
                    .child(label(messages::errors_field_timeline_title(), META_STRONG, text_2()))
                    .child(
                        input(&form.title, "transcript-title", messages::errors_field_timeline_title(), &form.fallback_title(state.workspace_language()))
                            .on_edit(|state: &mut State| {
                                &mut state.capture.form.as_mut().unwrap().title
                            }),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(12.0)
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(5.0)
                            .child(label(messages::desktop_capture_optional_project(), META_STRONG, text_2()))
                            .child(ghost("transcript-project", project, None, |state, tx| {
                                state.picker = Some(Picker {
                                    pick: Pick::TranscriptProject,
                                    selected: 0,
                                });
                                tx.blur();
                            })),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(5.0)
                            .child(label(messages::desktop_capture_meeting_date(), META_STRONG, text_2()))
                            .child(
                                input(
                                    &form.date,
                                    "transcript-date",
                                    messages::desktop_capture_optional_meeting_date(),
                                    messages::desktop_capture_iso_date(),
                                )
                                .max_len(10)
                                .on_edit(|state: &mut State| {
                                    &mut state.capture.form.as_mut().unwrap().date
                                }),
                            ),
                    ),
            )
            .children((!state.area_on("meetings")).then(|| {
                col()
                    .w_full()
                    .gap(5.0)
                    .child(label(messages::desktop_capture_optional_prompt(), META_STRONG, text_2()))
                    .child(
                        input(
                            &form.instruction,
                            "transcript-instruction",
                            messages::desktop_capture_prompt(),
                            messages::desktop_capture_prompt_example(),
                        )
                        .max_len(crate::text_limits::SOURCE_INSTRUCTION)
                        .on_edit(|state: &mut State| {
                            &mut state.capture.form.as_mut().unwrap().instruction
                        }),
                    )
            }));
    }
    if let Some(error) = &form.error {
        fields = fields.child(label(error, META, glut()).wrap().role("status"));
    }
    if editing {
        fields = fields.child(
            row()
                .w_full()
                .justify_end()
                .child(if state.pending.is_some() {
                    label(messages::desktop_capture_sending(), META, text_2()).role("status")
                } else {
                    primary(
                        state,
                        "transcript-submit",
                        messages::desktop_capture_analyse(),
                        124.0,
                        State::send_transcript,
                    )
                }),
        );
    }
    fields = fields.child(recent(state));
    let sheet = theme::overlay_sheet(
        col().key("transcript-dialog").role("dialog").label(messages::desktop_capture_file_transcript_or_audio())
            .w(540.0).max_h(640.0).min_h(0.0).padding(20.0).radius(26.0).gap(12.0),
    )
    .child(row().w_full().gap(8.0).center_y()
        .child(label(messages::desktop_capture_file_transcript_or_audio(), PANEL, text_1()).grow(1.0))
        .child(ghost("close-transcript", messages::common_close(), None, close)))
    .child(label(if state.area_on("meetings") {
        messages::desktop_capture_meeting_import_hint()
    } else {
        messages::desktop_capture_import_hint()
    }, META, text_2()).wrap())
    .child(col().key("transcript-scroll").w_full().min_h(0.0).shrink()
        .scroll(ScrollSpec { stick_bottom: false }).child(fields))
;
    sheets::dismissible_scrim("transcript-overlay", |s: &mut State, tx| {
        if s.capture.form.as_ref().is_some_and(Form::has_text) { tx.blur(); } else { close(s, tx); }
    }).child(
        col()
            .pin(Some(16.0), Some(18.0), Some(16.0), Some(18.0))
            .center()
            .child(sheets::rise(super::file_drop::Place::Transcript.target(sheet), look, 22.0)),
    )
}

fn recent(state: &State) -> El {
    let mut list = col().w_full().gap(6.0);
    let Some(result) = &state.capture.recent else {
        return list;
    };
    let sources = match result {
        Ok(sources) if !sources.is_empty() => sources,
        Ok(_) => return list,
        Err(error) => return list.child(label(error.one_line(), META, glut()).wrap()),
    };
    let owner = state
        .model
        .data
        .as_ref()
        .is_some_and(|data| data.me.role == "owner");
    list = list.child(section(messages::desktop_capture_recent_imports(), None));
    for source in sources {
        let id = source.id.clone();
        let watch = source.kind != "voice";
        let failed = source.status == "failed";
        let mut status = if failed {
            source.reason(owner)
        } else {
            source.status_label()
        }
        .to_string();
        if source.status == "ready" && watch && source.drafts.total > 0 {
            status.push_str(&messages::desktop_capture_import_counts(source.drafts.total, source.drafts.pending));
        }
        if let Some(date) = crate::api::parse_time(&source.occurred_at) {
            status.push_str(&format!(" · {}", super::formatted_due_date(date.date_naive())));
        }
        let color = match source.status.as_str() {
            "ready" => minze(),
            "processing" => strom(),
            "failed" => glut(),
            _ => bernstein(),
        };
        list = list.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(bead(color, 7.0))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(label(&source.title, META_STRONG, text_1()).truncate())
                        .child(label(status, META, text_2()).wrap()),
                )
                .children(failed.then(|| {
                    ghost(
                        &format!("source-retry-{id}"),
                        messages::desktop_capture_retry(),
                        None,
                        move |state, tx| {
                            state.retry_source(id.clone(), watch, tx);
                        },
                    )
                })),
        );
    }
    list
}

pub fn toasts(state: &State) -> El {
    let mut list = col().gap(6.0).items_end();
    for watch in &state.capture.watches {
        let mut notice = floating_overlay(
            row()
                .key(format!("source-toast-{}", watch.id))
                .role("status")
                .max_w(440.0)
                .padding(10.0)
                .gap(8.0)
                .center_y()
                .radius(16.0),
        );
        let (caption, color) = match &watch.result {
            Some(source) => (
                source.result_label(),
                if source.status == "failed" {
                    glut()
                } else {
                    minze()
                },
            ),
            None => (messages::desktop_capture_analysing_transcript().into(), strom()),
        };
        notice = notice
            .child(bead(color, 7.0))
            .child(label(caption, META, text_1()).wrap().min_w(0.0));
        if let Some(source) = &watch.result {
            if source.status == "failed" {
                let id = watch.id.clone();
                notice = notice.child(ghost(
                    &format!("toast-retry-{id}"),
                    messages::desktop_capture_retry(),
                    None,
                    move |state, tx| state.retry_source(id.clone(), true, tx),
                ));
            } else if source.drafts.pending > 0 {
                notice = notice.child(ghost(
                    &format!("toast-inbox-{}", watch.id),
                    messages::desktop_capture_view(),
                    None,
                    |state, tx| state.show(Screen::Inbox, tx),
                ));
            }
        }
        list = list.child(notice);
    }
    list
}
