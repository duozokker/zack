use crate::i18n::messages;
use super::asse::*;
use super::*;
use crate::api::asse::{AsseEdit, Win, format_day, win_kind_label};
use serde_json::json;

impl State {
    fn save_win_form(&mut self, tx: &mut Tx) {
        let Some(form) = &mut self.asse.win_capture else {
            return;
        };
        let sentence = form.sentence.text.trim().to_string();
        if sentence.is_empty() {
            form.error = Some(messages::desktop_asse_win_description_required().into());
            return;
        }
        let at_text = form.at.text.trim().to_string();
        if !at_text.is_empty() && !super::asse_detail::is_iso_date(&at_text) {
            form.error = Some(messages::desktop_asse_iso_date_required().into());
            return;
        }
        let mut payload = json!({
            "sentence": sentence,
            "kind": form.kind,
            "of": form.of,
            "contactId": form.contact_id,
        });
        if !at_text.is_empty() {
            payload["at"] = json!(at_text);
        }
        form.error = None;
        let rev = form.rev();
        let (edit, action) = if let Some(id) = &form.id {
            payload["id"] = json!(id);
            (AsseEdit::UpdateWin(payload), Action::WinUpdated(Some((rev, form.values().map(str::to_owned)))))
        } else {
            (AsseEdit::AddWin(payload), Action::WinAdded(rev, form.values().map(str::to_owned)))
        };
        self.submit_asse(edit, action, tx);
    }
}

pub fn win_card(
    state: &State,
    win: &Win,
    hero: bool,
    belongs: Option<&str>,
    actions: Option<El>,
) -> El {
    let quote = win.kind == "lob";
    let body_text = if quote {
        let trimmed = win
            .sentence
            .trim()
            .trim_start_matches(['„', '“', '"', '»'])
            .trim_end_matches(['“', '”', '"', '«']);
        messages::common_quoted(trimmed)
    } else {
        win.sentence.clone()
    };
    let long = win.sentence.chars().count() > 165;
    let body_font = if hero {
        if long {
            TextStyle::new(24.0, 550.0).lh(29.0).tracking(-0.5)
        } else {
            TextStyle::new(30.0, 550.0).lh(34.0).tracking(-0.9)
        }
    } else {
        TextStyle::new(17.5, 550.0).lh(23.0).tracking(-0.2)
    };

    let mut kicker_left = row().gap(6.0).center_y();
    if win.pinned {
        kicker_left = kicker_left.child(icon(&icons::PIN, 13.0, strom()));
    }
    kicker_left = kicker_left.child(label(win_kind_label(&win.kind), META_STRONG, text_2()));

    let mut byline_parts: Vec<El> = Vec::new();
    let push_sep = |parts: &mut Vec<El>| {
        if !parts.is_empty() {
            parts.push(label("·", META, text_3()));
        }
    };
    if let Some(contact) = win.contact.as_deref().filter(|s| !s.is_empty()) {
        byline_parts.push(label(contact, META_STRONG, text_2()));
    }
    if let Some(belongs) = belongs.filter(|s| !s.is_empty()) {
        push_sep(&mut byline_parts);
        byline_parts.push(label(belongs, META, text_3()));
    }
    push_sep(&mut byline_parts);
    byline_parts.push(label(format_day(&win.at), META, text_3()));
    if win.agent_written {
        byline_parts.push(agent_mark(messages::labels_weight_easy_hint()));
    }

    let mut card = tile(
        col()
            .key(format!("asse-win-{}", win.id))
            .w_full()
            .padding(if hero { 24.0 } else { 18.0 })
            .gap(if hero { 16.0 } else { 12.0 })
            .radius(if hero { 26.0 } else { 22.0 }),
    )
    .child(
        row()
            .w_full()
            .gap(10.0)
            .center_y()
            .child(kicker_left.grow(1.0))
            .children(actions),
    )
    .child(label(body_text, body_font, text_1()).w_full().wrap())
    .child(
        row()
            .w_full()
            .gap(7.0)
            .center_y()
            .flex_wrap()
            .children(byline_parts),
    );

    if let Some(ev) = win.evidence.as_deref().filter(|s| !s.is_empty() && !hero) {
        let wid = win.id.clone();
        let open = state.asse.expanded_evidence.contains(&wid);
        let toggle = row()
            .key(format!("asse-win-ev-{}", win.id))
            .role("button")
            .label(messages::desktop_asse_transcript_evidence())
            .focusable(true)
            .press_on_return()
            .gap(6.0)
            .center_y()
            .py(4.0)
            .on_press_tx(win_actions(&wid,hero).handler(messages::desktop_asse_transcript_evidence()))
            .child(icon(&icons::CHEVRON, 12.0, text_2()))
            .child(label(messages::desktop_asse_transcript_evidence(), META, text_2()));
        card = card.child(toggle);
        if open {
            card = card.child(label(ev, META, text_2()).w_full().wrap());
        }
    }

    win_actions(&win.id, hero).menu(card.focusable(true))
}

fn win_actions(id: &str, hero: bool) -> super::context::Actions {
    let id = id.to_owned();
    super::context::Actions::new(move |s| {
        let win = if s.asse.detail_id.is_some() {
            s.asse
                .detail
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .and_then(|d| d.wins.iter().find(|w| w.id == id))
        } else if s.asse.tab == Tab::Erfolge {
            s.asse
                .wins
                .as_ref()
                .and_then(|(_, r)| r.as_ref().ok())
                .and_then(|wins| wins.iter().find(|w| w.id == id))
        } else {
            s.asse
                .overview
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .and_then(|o| o.latest_wins.iter().chain(&o.pinned_wins).find(|w| w.id == id))
        };
        let Some(win) = win else {
            return vec![];
        };
        let edit = win.clone();
        let mut items = vec![super::context::Item::new(
            messages::desktop_asse_edit(),
            move |s, tx| s.open_win_capture(Some(edit.clone()), None, tx),
        )];
        if s.pending.is_none() {
            let id = win.id.clone();
            let pinned = win.pinned;
            items.push(super::context::Item::new(
                if pinned {
                    messages::desktop_asse_unpin_win()
                } else {
                    messages::desktop_asse_pin_win()
                },
                move |s, tx| {
                    s.submit_asse(
                        AsseEdit::UpdateWin(json!({"id":id,"pinned":!pinned})),
                        Action::WinUpdated(None),
                        tx,
                    );
                },
            ));
        }
        if !hero && win.evidence.as_ref().is_some_and(|ev| !ev.is_empty()) {
            let id = win.id.clone();
            items.push(super::context::Item::new(
                messages::desktop_asse_transcript_evidence(),
                move |s, _| {
                    if !s.asse.expanded_evidence.remove(&id) {
                        s.asse.expanded_evidence.insert(id.clone());
                    }
                },
            ));
        }
        let remove = win.clone();
        items.push(
            super::context::Item::new(messages::desktop_asse_remove(), move |s, tx| {
                s.open_win_capture(Some(remove.clone()), None, tx);
                tx.focus_when_shown("asse-win-remove", true);
            })
            .disabled(s.pending.is_some())
            .danger(),
        );
        items
    })
}

pub fn wall_view(state: &State, wide: bool) -> El {
    let map = state.asse.map.as_ref();
    let kind_caption = state
        .asse
        .win_kind_filter
        .as_deref()
        .map(win_kind_label)
        .unwrap_or(messages::desktop_asse_all_kinds());
    let of_caption = node_title(map, state.asse.win_of_filter.as_deref())
        .unwrap_or_else(|| messages::desktop_asse_all_aces().into());

    let filters = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .flex_wrap()
        .child(
            ghost("asse-wins-filter-kind", kind_caption, None, |s, _| {
                s.asse.pick = Some(AssePick::WinFilterKind);
            })
            .h(38.0),
        )
        .child(
            ghost("asse-wins-filter-of", &of_caption, None, |s, _| {
                s.asse.pick = Some(AssePick::WinFilterOf);
            })
            .h(38.0),
        );

    let root = col().key("asse-wins-wall").w_full().gap(14.0).child(filters);

    let wins = match state.visible_wins() {
        Some(Ok(list)) => list,
        Some(Err(_)) => {
            return root
                .child(
                    label(
                        messages::desktop_asse_wins_failed(),
                        BODY,
                        glut(),
                    )
                    .role("alert")
                    .wrap(),
                )
                .child(row().child(ghost("asse-wins-retry", messages::desktop_asse_retry(), None, |s, _| {
                    s.load_asse_wins();
                })));
        }
        None => {
            return root.child(label(messages::desktop_asse_wins_loading(), BODY, text_2()).role("status"));
        }
    };

    let has_filter = state.asse.win_kind_filter.is_some() || state.asse.win_of_filter.is_some();
    if wins.is_empty() {
        let action = if has_filter {
            ghost("asse-wins-reset", messages::desktop_asse_reset_filters(), None, |s, _| {
                s.asse.win_kind_filter = None;
                s.asse.win_of_filter = None;
                s.load_asse_wins();
            })
        } else {
            ghost(
                "asse-wins-first",
                messages::desktop_asse_record_win(),
                Some(&icons::PLUS),
                |s, tx| s.open_win_capture(None, None, tx),
            )
        };
        return root.child(empty_tile(
            "asse-wins-empty",
            if has_filter {
                messages::desktop_asse_wins_filtered_empty()
            } else {
                messages::desktop_asse_win_empty_hint()
            },
            Some(action),
        ));
    }

    let mut cards: Vec<El> = Vec::with_capacity(wins.len());
    for win in wins {
        let belongs = node_title(map, win.of.as_deref());
        let commands = win_actions(&win.id, false);
        let pin = if win.pinned { messages::desktop_asse_unpin_win() } else { messages::desktop_asse_pin_win() };
        let focused = state.asse.win_focus.as_deref() == Some(win.id.as_str());
        let actions = row().gap(4.0).center_y()
            .child(round(&format!("asse-win-pin-{}", win.id), pin, &icons::PIN, commands.handler(pin)).disabled(!commands.available(state,pin)))
            .child(commands.button(state, &format!("asse-win-edit-{}", win.id), messages::desktop_asse_edit(), None));
        let mut card = win_card(state, win, false, belongs.as_deref(), Some(actions));
        if focused {
            card = card.border(1.5, strom());
        }
        cards.push(card);
    }

    if wide && cards.len() > 1 {
        let mut left = col().grow(1.0).w(0.0).min_w(0.0).gap(12.0);
        let mut right = col().grow(1.0).w(0.0).min_w(0.0).gap(12.0);
        for (idx, card) in cards.into_iter().enumerate() {
            if idx % 2 == 0 {
                left = left.child(card);
            } else {
                right = right.child(card);
            }
        }
        root.child(row().w_full().gap(12.0).items_start().child(left).child(right))
    } else {
        let mut stack = col().w_full().gap(12.0);
        for card in cards {
            stack = stack.child(card);
        }
        root.child(stack)
    }
}

pub fn capture_dialog(state: &State, look: Look) -> El {
    let Some(form) = &state.asse.win_capture else {
        return el();
    };
    let map = state.asse.map.as_ref();
    let title = if form.id.is_some() {
        messages::desktop_asse_edit_win()
    } else {
        messages::desktop_asse_record_win()
    };
    let of_label = form
        .of
        .as_deref()
        .map(|id| node_title(map, Some(id)).unwrap_or_else(|| messages::desktop_asse_existing_association().into()))
        .unwrap_or_else(|| messages::desktop_asse_no_association().into());
    let contact_label = form
        .contact_id
        .as_deref()
        .map(|cid| {
            node_title(map, Some(&format!("asset:{cid}")))
                .or_else(|| form.contact_fallback.clone())
                .unwrap_or_else(|| messages::desktop_asse_existing_contact().into())
        })
        .unwrap_or_else(|| messages::desktop_asse_no_contact().into());

    let mut body = col()
        .w_full()
        .gap(12.0)
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(label(messages::desktop_asse_win_description(), META_STRONG, text_2()))
                .child(
                    input(
                        &form.sentence,
                        "asse-win-sentence",
                        messages::desktop_asse_win_description(),
                        messages::desktop_asse_description_heading(),
                    )
                    .max_len(crate::text_limits::WIN_SENTENCE)
                    .on_edit(|s: &mut State| &mut s.asse.win_capture.as_mut().unwrap().sentence)
                    .on_submit(State::save_win_form),
                ),
        )
        .child(
            row()
                .key("asse-win-toggle-details")
                .role("button")
                .label(messages::desktop_asse_win_details())
                .focusable(true)
                .press_on_return()
                .gap(6.0)
                .center_y()
                .py(4.0)
                .on_press_tx(|s: &mut State, _| {
                    if let Some(f) = &mut s.asse.win_capture {
                        f.show_details = !f.show_details;
                    }
                })
                .child(icon(&icons::CHEVRON, 13.0, text_2()))
                .child(label(messages::desktop_asse_win_details(), META_STRONG, text_2())),
        );

    if form.show_details {
        body = body
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .child(
                        col()
                            .grow(1.0)
                            .w(0.0)
                            .min_w(0.0)
                            .gap(4.0)
                            .child(label(messages::desktop_asse_type(), META_STRONG, text_2()))
                            .child(select_field(
                                "asse-win-kind",
                                messages::desktop_asse_type(),
                                win_kind_label(&form.kind),
                                AssePick::WinKind,
                            )),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .w(0.0)
                            .min_w(0.0)
                            .gap(4.0)
                            .child(label(messages::desktop_asse_date(), META_STRONG, text_2()))
                            .child(
                                input(&form.at, "asse-win-date", messages::desktop_asse_date(), messages::desktop_asse_iso_date())
                                    .max_len(10)
                                    .on_edit(|s: &mut State| {
                                        &mut s.asse.win_capture.as_mut().unwrap().at
                                    }),
                            ),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap(10.0)
                    .child(
                        col()
                            .grow(1.0)
                            .w(0.0)
                            .min_w(0.0)
                            .gap(4.0)
                            .child(label(messages::desktop_asse_belongs_to(), META_STRONG, text_2()))
                            .child(select_field(
                                "asse-win-of",
                                messages::desktop_asse_belongs_to(),
                                &of_label,
                                AssePick::WinOf,
                            )),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .w(0.0)
                            .min_w(0.0)
                            .gap(4.0)
                            .child(label(messages::desktop_asse_by(), META_STRONG, text_2()))
                            .child(select_field(
                                "asse-win-contact",
                                messages::desktop_asse_by(),
                                &contact_label,
                                AssePick::WinContact,
                            )),
                    ),
            );
    }

    if let Some(err) = &form.error {
        body = body.child(label(err, META, glut()).wrap().role("status"));
    }

    let mut actions = row().w_full().gap(8.0).center_y();
    if let Some(id) = form.id.clone() {
        actions = actions.child(
            row()
                .key("asse-win-remove")
                .role("button")
                .label(messages::desktop_asse_remove())
                .focusable(true)
                .press_on_return()
                .h(36.0)
                .px(12.0)
                .center_y()
                .radius(999.0)
                .hover_fill(glut().alpha(0.14))
                .disabled(state.pending.is_some())
                .on_press_tx(move |s: &mut State, tx| {
                    let Some(form) = s.asse.win_capture.as_ref().map(WinForm::rev) else {
                        return;
                    };
                    s.submit_asse(
                        AsseEdit::RemoveWin(id.clone()),
                        Action::WinRemoved { form },
                        tx,
                    );
                })
                .child(label(messages::desktop_asse_remove(), META_STRONG, glut())),
        );
    }
    actions = actions
        .child(el().grow(1.0))
        .child(ghost("asse-win-cancel", messages::desktop_asse_cancel(), None, |s, tx| {
            s.close_win_capture(tx);
        }))
        .child(
            primary(state, "asse-win-save", messages::settings_save(), 112.0, State::save_win_form)
                .disabled(state.pending.is_some()),
        );

    let dialog = super::sheets::rise(
        theme::sheet(
            col()
                .key("asse-win-dialog")
                .role("dialog")
                .label(title)
                .w(520.0)
                .padding(20.0)
                .gap(14.0)
                .radius(24.0),
            look.blur,
        )
        .child(
            row()
                .w_full()
                .center_y()
                .child(label(title, PANEL, text_1()).grow(1.0))
                .child(round("asse-win-close", messages::common_close(), &icons::CLOSE, State::close_win_capture)),
        )
        .child(body)
        .child(actions),
        look,
        16.0,
    );

    super::sheets::dismissible_scrim("asse-win-overlay", State::dismiss_win_capture).child(
        col()
            .pin(Some(0.0), Some(80.0), Some(0.0), None)
            .items_center()
            .child(dialog),
    )
}
