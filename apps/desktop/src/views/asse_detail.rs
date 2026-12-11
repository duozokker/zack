use crate::i18n::messages;
use super::asse::*;
use super::*;
use crate::api::asse::{
    AsseEdit, AssetDetail, AssetMetric, asset_state_label, format_day, format_number, ref_for,
};
use rune::{ScrollSpec, Spring, SpringPair};
use serde_json::json;
use std::collections::BTreeMap;

impl State {
    pub(super) fn fill_asset_edit(&mut self, asset: &AssetDetail) {
        let mut title = TextEdit::default();
        title.text = asset.title.clone();
        let mut summary = TextEdit::default();
        summary.text = asset.summary.clone();
        let mut relationship = TextEdit::default();
        relationship.text = asset.relationship.clone().unwrap_or_default();
        let mut use_for = TextEdit::default();
        use_for.text = asset.use_for.clone().unwrap_or_default();
        let mut last_contact = TextEdit::default();
        last_contact.text = asset.last_contact.clone().unwrap_or_default();
        let mut expected_effect = TextEdit::default();
        expected_effect.text = asset.expected_effect.clone().unwrap_or_default();
        let mut tags = TextEdit::default();
        tags.text = asset.tags.join(", ");
        let mut notes = TextEdit::default();
        notes.text = asset.notes.clone();

        let form_id = self.asse.next_form_id();
        self.asse.editing = Some(AssetEditForm {
            baseline: [&title, &summary, &relationship, &use_for, &last_contact, &expected_effect, &tags, &notes]
                .map(|field| field.text.clone()),
            form_id,
            id: asset.id.clone(),
            kind: asset.kind.clone(),
            title,
            summary,
            status: asset.status.clone(),
            project: asset.project.as_ref().map(|p| p.slug.clone()),
            relationship,
            use_for,
            last_contact,
            expected_effect,
            value: asset.value,
            effort: asset.effort,
            confidence: asset.confidence,
            tags,
            notes,
            error: None,
        });
    }

    fn save_asset_edit(&mut self, tx: &mut Tx) {
        let Some(form) = &mut self.asse.editing else {
            return;
        };
        let title = form.title.text.trim().to_string();
        if title.is_empty() {
            form.error = Some(messages::desktop_asse_name_required().into());
            return;
        }
        let tags: Vec<String> = form
            .tags
            .text
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        let mut payload = json!({
            "id": form.id,
            "title": title,
            "summary": form.summary.text.trim(),
            "notes": form.notes.text.trim(),
            "tags": tags,
            "value": form.value,
            "effort": form.effort,
            "confidence": form.confidence,
        });
        if form.kind == "produkt" {
            payload["project"] = match &form.project {
                Some(slug) if !slug.is_empty() => json!(slug),
                _ => serde_json::Value::Null,
            };
        }
        if form.kind == "kontakt" {
            payload["relationship"] = trim_json_opt(&form.relationship.text);
            payload["useFor"] = trim_json_opt(&form.use_for.text);
            let lc = form.last_contact.text.trim();
            if !lc.is_empty() && !is_iso_date(lc) {
                form.error = Some(messages::desktop_asse_iso_date_required().into());
                return;
            }
            payload["lastContact"] = trim_json_opt(lc);
        } else if let Some(st) = &form.status {
            payload["status"] = json!(st);
        }
        if form.kind == "hebel" {
            payload["expectedEffect"] = trim_json_opt(&form.expected_effect.text);
        }
        form.error = None;
        let rev = form.rev();
        let action = Action::AssetUpdated(rev, form.values().map(str::to_owned));
        self.submit_asse(AsseEdit::UpdateAsset(payload), action, tx);
    }

    pub(super) fn new_asset_metric(&mut self, tx: &mut Tx) {
        let form_id = self.asse.next_form_id();
        self.asse.metric_form = Some(MetricForm {
            form_id,
            label: TextEdit::default(),
            value: TextEdit::default(),
            date: TextEdit::default(),
            error: None,
        });
        tx.focus("asse-metric-label", true);
    }

    fn save_metric(&mut self, asset_id: String, tx: &mut Tx) {
        let Some(form) = &mut self.asse.metric_form else {
            return;
        };
        let label_text = form.label.text.trim().to_string();
        if label_text.is_empty() {
            form.error = Some(messages::desktop_asse_metric_required().into());
            return;
        }
        let raw_val = form.value.text.trim().replace(',', ".");
        let Ok(value) = raw_val.parse::<f64>() else {
            form.error = Some(messages::desktop_asse_number_required().into());
            return;
        };
        let date_text = form.date.text.trim().to_string();
        if !date_text.is_empty() && !is_iso_date(&date_text) {
            form.error = Some(messages::desktop_asse_iso_date_required().into());
            return;
        }
        form.error = None;
        let rev = form.rev();
        self.submit_asse(
            AsseEdit::AddMetric {
                id: asset_id,
                label: label_text,
                value,
                at: (!date_text.is_empty()).then_some(date_text),
            },
            Action::MetricAdded(rev),
            tx,
        );
    }
}

pub(super) fn is_iso_date(s: &str) -> bool {
    s.len() == 10 && chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

pub fn sheet(state: &State, look: Look, insets: rune::ChromeInsets, width: f32) -> El {
    let top = if insets.trailing > 0.0 {
        insets.height + 6.0
    } else {
        10.0
    };
    let mut panel = theme::sheet(
        col()
            .key("asse-detail-sheet")
            .role("dialog")
            .label(messages::desktop_asse_details())
            .pin(None, Some(top), Some(10.0), Some(10.0))
            .w((width - 20.0).clamp(0.0, 520.0))
            .radius(22.0)
            .pt(14.0)
            .pb(14.0)
            .gap(12.0),
        look.blur,
    );
    if !look.reduced {
        panel = panel.transition(
            Transition::offset(36.0, 0.0)
                .combined(Transition::opacity())
                .springs(SpringPair::new(Spring::new(0.4, 0.12), Spring::new(0.26, 0.0))),
        );
    } else {
        panel = panel.transition(Transition::opacity());
    }

    let close_btn = || {
        round(
            "asse-detail-close",
            messages::common_close(),
            &icons::CLOSE,
            State::close_asset_detail,
        )
    };

    let content = match &state.asse.detail {
        Some(Ok(asset)) => detail_content(state, asset, close_btn()),
        Some(Err(_)) => col()
            .w_full()
            .px(20.0)
            .gap(12.0)
            .child(
                row()
                    .w_full()
                    .center_y()
                    .child(
                        label(
                            messages::desktop_asse_ace_failed(),
                            BODY,
                            glut(),
                        )
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                    )
                    .child(close_btn()),
            )
            .child(row().child(ghost("asse-detail-retry", messages::desktop_asse_retry(), None, |s, _| {
                if let Some(id) = s.asse.detail_id.clone() {
                    s.load(crate::api::Page::Asse(crate::api::asse::AssePage::Detail(id)));
                }
            }))),
        None => row()
            .w_full()
            .px(20.0)
            .center_y()
            .child(label(messages::desktop_asse_ace_loading(), BODY, text_2()).grow(1.0))
            .child(close_btn()),
    };

    panel = panel.child(content);

    super::file_drop::Place::Refuse.target(
        el().key("asse-detail-overlay")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .modal_trap()
    )
        .on_escape(State::dismiss_asset_detail)
        .child(layer().fill(shade(0.25)).on_press_tx(State::dismiss_asset_detail))
        .child(panel)
}

fn detail_content(state: &State, asset: &AssetDetail, close_btn: El) -> El {
    let mut bar = row()
        .w_full()
        .px(20.0)
        .gap(8.0)
        .center_y()
        .child(asset_label(&asset.kind, asset.status.as_deref()));
    if asset.agent_written {
        bar = bar.child(agent_mark(messages::labels_weight_easy_hint()));
    }
    if asset.archived_at.is_some() {
        bar = bar.child(chip(label(messages::desktop_asse_archived(), META, text_2())));
    }
    bar = bar.child(el().grow(1.0));
    if state.asse.editing.is_none() && asset.archived_at.is_none() {
        bar = bar.child(asset_actions(&asset.id, None, asset.kind == "produkt").button(state,
            "asse-detail-edit", messages::desktop_asse_edit(), None));
    }
    bar = bar.child(close_btn);

    let mut body = col()
        .key("asse-detail-scroll")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .px(22.0)
        .pb(20.0)
        .gap(18.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(label(&asset.title, PANEL, text_1()).w_full().wrap());
    if !asset.summary.is_empty() {
        body = body.child(label(&asset.summary, LEDE, text_2()).w_full().wrap());
    }

    if let Some(form) = &state.asse.editing {
        body = body.child(edit_form_view(state, form));
    } else {
        body = body.child(read_body(state, asset));
    }

    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(12.0)
        .child(bar)
        .child(body)
}

fn read_body(state: &State, asset: &AssetDetail) -> El {
    let own_ref = ref_for(&asset.id);
    let archived = asset.archived_at.is_some();

    // Ratings card with interactive 1..5 rating buttons (calls `asset.rate`)
    let mut ratings = tile(
        row()
            .key("asse-detail-ratings")
            .w_full()
            .padding(14.0)
            .gap(12.0)
            .radius(18.0),
    );
    for (caption, field, current) in [
        (messages::desktop_asse_value(), "value", asset.value),
        (messages::desktop_asse_effort(), "effort", asset.effort),
        (messages::desktop_asse_confidence(), "confidence", asset.confidence),
    ] {
        let mut steps = row().gap(3.0).center_y();
        for step in 1..=5u8 {
            let aid = asset.id.clone();
            let filled = step <= current;
            let mut dot = el()
                .key(format!("asse-rate-{field}-{step}"))
                .role("button")
                .label(messages::desktop_asse_rating_out_of_five(caption, step))
                .help(format!("{caption}: {step} / 5"))
                .focusable(!archived)
                .press_on_return()
                .size(14.0, 14.0)
                .radius(4.0)
                .fill(if filled {
                    text_2()
                } else {
                    contrast().alpha(0.12)
                })
                .hover_fill(strom().alpha(0.8))
                .focus_ring(2.0, 1.0, strom().alpha(0.7));
            if !archived {
                dot = dot.on_press_tx(move |s: &mut State, tx| {
                    let edit = match field {
                        "value" => AsseEdit::RateAsset {
                            id: aid.clone(),
                            value: Some(step),
                            effort: None,
                            confidence: None,
                        },
                        "effort" => AsseEdit::RateAsset {
                            id: aid.clone(),
                            value: None,
                            effort: Some(step),
                            confidence: None,
                        },
                        _ => AsseEdit::RateAsset {
                            id: aid.clone(),
                            value: None,
                            effort: None,
                            confidence: Some(step),
                        },
                    };
                    s.submit_asse(edit, Action::AssetRated, tx);
                });
            }
            steps = steps.child(dot);
        }
        ratings = ratings.child(
            col()
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
                .gap(5.0)
                .child(label(caption, META, text_2()))
                .child(
                    row()
                        .gap(3.0)
                        .items_end()
                        .child(label(current.to_string(), PANEL, text_1()))
                        .child(label("/ 5", META, text_3()).pb(2.0)),
                )
                .child(steps),
        );
    }

    let mut sections = col().w_full().gap(18.0).child(ratings);

    // Tags
    if !asset.tags.is_empty() {
        let mut seen = Vec::new();
        let mut tag_row = row().w_full().gap(6.0).flex_wrap();
        for tag in &asset.tags {
            if !seen.contains(tag) {
                seen.push(tag.clone());
                tag_row = tag_row.child(chip(label(tag, META, text_2())));
            }
        }
        sections = sections.child(tag_row);
    }

    // Facts (relationship, useFor, lastContact, expectedEffect)
    let mut facts: Vec<(&str, String)> = Vec::new();
    if let Some(v) = asset.relationship.as_deref().filter(|s| !s.is_empty()) {
        facts.push((messages::desktop_asse_how_we_met(), v.into()));
    }
    if let Some(v) = asset.use_for.as_deref().filter(|s| !s.is_empty()) {
        facts.push((messages::desktop_asse_for_what(), v.into()));
    }
    if let Some(v) = asset.last_contact.as_deref().filter(|s| !s.is_empty()) {
        facts.push((messages::desktop_asse_last_spoke(), format_day(v)));
    }
    if let Some(v) = asset.expected_effect.as_deref().filter(|s| !s.is_empty()) {
        facts.push((messages::desktop_asse_expected_impact(), v.into()));
    }
    if !facts.is_empty() {
        let mut list = tile(col().w_full().padding(14.0).gap(10.0).radius(18.0));
        for (dt, dd) in facts {
            list = list.child(
                col()
                    .w_full()
                    .gap(2.0)
                    .child(label(dt, META_STRONG, text_3()))
                    .child(label(dd, BODY, text_1()).w_full().wrap()),
            );
        }
        sections = sections.child(list);
    }

    // Markdown notes
    if !asset.notes.trim().is_empty() {
        sections = sections.child(
            col()
                .w_full()
                .gap(8.0)
                .child(heading(messages::errors_field_idea_notes(), None))
                .child(tile(
                    col()
                        .w_full()
                        .padding(14.0)
                        .radius(18.0)
                        .child(super::markdown::render(state, &asset.notes, false)),
                )),
        );
    }

    // Metrics (products only)
    if asset.kind == "produkt" {
        sections = sections.child(metrics_section(state, asset));
    }

    // Connections
    let actions = asset_actions(&asset.id, None, asset.kind == "produkt");
    let conn_btn = (!archived).then(|| {
        actions.button(state,
            "asse-detail-connect",
            messages::desktop_asse_connect_to(),
            Some(&icons::LINK),
        )
    });
    let mut conn_sec = col()
        .w_full()
        .gap(10.0)
        .child(heading(messages::desktop_asse_connections(), conn_btn));
    if asset.links.is_empty() {
        conn_sec = conn_sec.child(
            label(
                messages::desktop_asse_connections_hint(),
                BODY,
                text_2(),
            )
            .wrap(),
        );
    } else {
        conn_sec = conn_sec.child(super::asse_connections::connection_list(
            state,
            &asset.links,
            Some(&own_ref),
        ));
    }
    sections = sections.child(conn_sec);

    // Wins
    let win_btn = (!archived).then(|| {
        actions.button(state,
            "asse-detail-add-win",
            messages::desktop_asse_record_win_short(),
            Some(&icons::PLUS),
        )
    });
    let mut wins_sec = col().w_full().gap(10.0).child(heading(messages::desktop_asse_wins(), win_btn));
    if asset.wins.is_empty() {
        wins_sec = wins_sec.child(
            label(messages::desktop_asse_win_prompt(), BODY, text_2()).wrap(),
        );
    } else {
        let mut stack = col().w_full().gap(8.0);
        for win in &asset.wins {
            stack = stack.child(super::asse_wins::win_card(state, win, false, None, None));
        }
        wins_sec = wins_sec.child(stack);
    }
    sections = sections.child(wins_sec);

    // Routines (levers only, when not archived)
    if asset.kind == "hebel" && !archived {
        sections = sections.child(super::asse_routines::section_view(
            state,
            Some(&asset.id),
            false,
        ));
    }

    // Open project tasks (when linked to a project)
    if let Some(project) = &asset.project {
        let slug = project.slug.clone();
        let mut proj_sec = col().w_full().gap(10.0).child(heading(
            messages::desktop_asse_open_tasks(),
            Some(text_link("asse-detail-project", messages::desktop_asse_go_to_project(), move |s, tx| {
                s.close_asset_detail(tx);
                s.show_project(&slug, tx);
            })),
        ));
        if asset.open_tasks.is_empty() {
            proj_sec = proj_sec.child(
                label(
                    messages::desktop_asse_no_open_tasks_in(&project.name),
                    BODY,
                    text_2(),
                )
                .wrap(),
            );
        } else {
            let mut list = col().w_full().gap(4.0);
            for task in &asset.open_tasks {
                let num = task.num;
                list = list.child(
                    row()
                        .key(format!("asse-open-task-{num}"))
                        .role("button")
                        .label(&task.title)
                        .focusable(true)
                        .press_on_return()
                        .w_full()
                        .px(12.0)
                        .py(9.0)
                        .gap(10.0)
                        .center_y()
                        .radius(12.0)
                        .fill(fill_1())
                        .border(1.0, line())
                        .hover_fill(fill_2())
                        .focus_ring(2.0, 2.0, strom().alpha(0.7))
                        .open_reference(move |s: &mut State, tx| {
                            s.close_asset_detail(tx);
                            s.open_task(num, tx);
                        })
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(2.0)
                                .child(label(&task.title, STRONG, text_1()).wrap())
                                .child(label(
                                    format!("Z-{num} · {}", task.status.label()),
                                    META,
                                    text_2(),
                                )),
                        )
                        .child(icon(&icons::CHEVRON, 14.0, text_3())),
                );
            }
            proj_sec = proj_sec.child(list);
        }
        sections = sections.child(proj_sec);
    }

    sections
}

fn metrics_section(state: &State, asset: &AssetDetail) -> El {
    let mut groups: BTreeMap<&str, Vec<&AssetMetric>> = BTreeMap::new();
    for m in &asset.metrics {
        groups.entry(m.label.as_str()).or_default().push(m);
    }
    let add_btn = (asset.archived_at.is_none() && state.asse.metric_form.is_none()).then(|| {
        asset_actions(&asset.id, None, true).button(state,
            "asse-metric-open",
            messages::desktop_asse_record_figure(),
            Some(&icons::PLUS),
        )
    });

    let mut sec = col().w_full().gap(10.0).child(heading(messages::desktop_asse_metrics(), add_btn));

    if let Some(form) = &state.asse.metric_form {
        let aid = asset.id.clone();
        let aid_submit = asset.id.clone();
        let mut card = tile(
            col()
                .key("asse-metric-form")
                .w_full()
                .padding(14.0)
                .gap(10.0)
                .radius(18.0),
        )
        .child(label(messages::desktop_asse_metric(), META_STRONG, text_2()))
        .child(
            input(
                &form.label,
                "asse-metric-label",
                messages::desktop_asse_metric(),
                messages::desktop_asse_paying_clients_example(),
            )
            .max_len(crate::text_limits::METRIC_LABEL)
            .on_edit(|s: &mut State| &mut s.asse.metric_form.as_mut().unwrap().label),
        );
        if !groups.is_empty() {
            let mut chips = row().w_full().gap(5.0).flex_wrap();
            for existing in groups.keys() {
                let text = (*existing).to_string();
                let preset = text.clone();
                chips = chips.child(ghost(
                    &format!("asse-metric-preset-{text}"),
                    &text,
                    None,
                    move |s, tx| {
                        if let Some(f) = &mut s.asse.metric_form {
                            f.label.text = preset.clone();
                        }
                        tx.focus("asse-metric-value", true);
                    },
                ));
            }
            card = card.child(chips);
        }
        card = card.child(
            row()
                .w_full()
                .gap(10.0)
                .child(
                    col()
                        .grow(1.0)
                        .w(0.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .child(label(messages::desktop_asse_value(), META_STRONG, text_2()))
                        .child(
                            input(&form.value, "asse-metric-value", messages::desktop_asse_value(), "0")
                                .on_edit(|s: &mut State| &mut s.asse.metric_form.as_mut().unwrap().value)
                                .on_submit(move |s: &mut State, tx| {
                                    s.save_metric(aid_submit.clone(), tx);
                                }),
                        ),
                )
                .child(
                    col()
                        .grow(1.0)
                        .w(0.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .child(label(messages::desktop_asse_date(), META_STRONG, text_2()))
                        .child(
                            input(&form.date, "asse-metric-date", messages::desktop_asse_date(), messages::desktop_asse_iso_date())
                                .max_len(10)
                                .on_edit(|s: &mut State| &mut s.asse.metric_form.as_mut().unwrap().date),
                        ),
                ),
        );
        if let Some(err) = &form.error {
            card = card.child(label(err, META, glut()).wrap().role("status"));
        }
        card = card.child(
            row()
                .w_full()
                .justify_end()
                .gap(8.0)
                .child(ghost("asse-metric-cancel", messages::desktop_asse_cancel(), None, |s, tx| {
                    s.asse.metric_form = None;
                    tx.blur();
                }))
                .child(
                    ghost("asse-metric-submit", messages::desktop_asse_log_metric(), None, move |s, tx| {
                        s.save_metric(aid.clone(), tx);
                    })
                    .disabled(state.pending.is_some()),
                ),
        );
        sec = sec.child(card);
    }

    if asset.metrics.is_empty() && state.asse.metric_form.is_none() {
        return sec.child(
            label(
                messages::desktop_asse_metric_hint(),
                BODY,
                text_2(),
            )
            .wrap(),
        );
    }

    let mut stack = col().w_full().gap(8.0);
    for (metric_label, readings) in groups {
        let key_str = metric_label.to_string();
        let expanded = state.asse.expanded_metrics.contains(&key_str);
        let latest = readings[0].value;
        let chart_vals: Vec<f64> = readings.iter().take(30).rev().map(|m| m.value).collect();
        let toggle_key = key_str.clone();
        let mut card = tile(col().w_full().padding(14.0).gap(10.0).radius(18.0)).child(
            row()
                .key(format!("asse-metric-group-{key_str}"))
                .role("button")
                .label(format!("{metric_label}: {}", format_number(latest)))
                .focusable(true)
                .press_on_return()
                .w_full()
                .gap(12.0)
                .center_y()
                .radius(10.0)
                .hover_fill(fill_1())
                .on_press_tx(move |s: &mut State, _| {
                    if !s.asse.expanded_metrics.remove(&toggle_key) {
                        s.asse.expanded_metrics.insert(toggle_key.clone());
                    }
                })
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(label(metric_label, META, text_2()).wrap())
                        .child(label(format_number(latest), PANEL, text_1())),
                )
                .children(sparkline(&chart_vals))
                .child(icon(&icons::CHEVRON, 14.0, text_3())),
        );
        if expanded {
            let mut rows = col().w_full().gap(4.0);
            for row_item in readings {
                let mut line = row()
                    .w_full()
                    .pt(6.0)
                    .gap(10.0)
                    .center_y()
                    .border_sides([1.0, 0.0, 0.0, 0.0], line())
                    .child(label(format_day(&row_item.at), META, text_3()).grow(1.0))
                    .child(label(format_number(row_item.value), STRONG, text_1()));
                if row_item.agent_written {
                    line = line.child(agent_mark(messages::labels_weight_easy_hint()));
                }
                rows = rows.child(line);
            }
            card = card.child(rows);
        }
        stack = stack.child(card);
    }
    sec.child(stack)
}

fn edit_form_view(state: &State, form: &AssetEditForm) -> El {
    let mut col_form = col().key("asse-edit-form").w_full().gap(12.0);
    col_form = col_form
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(label(messages::settings_name(), META_STRONG, text_2()))
                .child(
                    input(&form.title, "asse-edit-title", messages::settings_name(), "")
                        .max_len(crate::text_limits::ASSET_TITLE)
                        .on_edit(|s: &mut State| &mut s.asse.editing.as_mut().unwrap().title),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(label(messages::errors_field_idea_summary(), META_STRONG, text_2()))
                .child(
                    input(&form.summary, "asse-edit-summary", messages::errors_field_idea_summary(), "")
                        .max_len(crate::text_limits::ASSET_SUMMARY)
                        .on_edit(|s: &mut State| &mut s.asse.editing.as_mut().unwrap().summary),
                ),
        );

    if form.kind != "kontakt" {
        let current = form
            .status
            .as_deref()
            .map(asset_state_label)
            .filter(|s| !s.is_empty())
            .unwrap_or(messages::desktop_asse_choose_state());
        col_form = col_form.child(
            col()
                .w_full()
                .gap(4.0)
                .child(label(messages::desktop_asse_state(), META_STRONG, text_2()))
                .child(select_field(
                    "asse-edit-status",
                    messages::desktop_asse_state(),
                    current,
                    AssePick::AssetStatus,
                )),
        );
    }

    if form.kind == "produkt" {
        let project_name = form
            .project
            .as_deref()
            .and_then(|slug| {
                state
                    .model
                    .data
                    .as_ref()
                    .and_then(|d| d.projects.iter().find(|p| p.slug == slug))
                    .map(|p| p.name.as_str())
            })
            .unwrap_or(messages::desktop_asse_no_project());
        col_form = col_form.child(
            col()
                .w_full()
                .gap(4.0)
                .child(label(messages::labels_field_project(), META_STRONG, text_2()))
                .child(select_field(
                    "asse-edit-project",
                    messages::labels_field_project(),
                    project_name,
                    AssePick::AssetProject,
                )),
        );
    }

    if form.kind == "kontakt" {
        col_form = col_form
            .child(
                col()
                    .w_full()
                    .gap(4.0)
                    .child(label(messages::desktop_asse_how_met(), META_STRONG, text_2()))
                    .child(
                        long_text(
                            &form.relationship,
                            "asse-edit-relationship",
                            messages::desktop_asse_how_met(),
                            70.0,
                            crate::text_limits::ASSET_LINE,
                        )
                        .on_edit(|s: &mut State| &mut s.asse.editing.as_mut().unwrap().relationship),
                    ),
            )
            .child(
                col()
                    .w_full()
                    .gap(4.0)
                    .child(label(messages::desktop_asse_for_what_question(), META_STRONG, text_2()))
                    .child(
                        long_text(
                            &form.use_for,
                            "asse-edit-usefor",
                            messages::desktop_asse_for_what_question(),
                            70.0,
                            crate::text_limits::ASSET_LINE,
                        )
                        .on_edit(|s: &mut State| &mut s.asse.editing.as_mut().unwrap().use_for),
                    ),
            )
            .child(
                col()
                    .w_full()
                    .gap(4.0)
                    .child(label(messages::desktop_asse_last_spoke(), META_STRONG, text_2()))
                    .child(
                        input(
                            &form.last_contact,
                            "asse-edit-last-contact",
                            messages::desktop_asse_last_spoke(),
                            messages::desktop_asse_iso_date(),
                        )
                        .max_len(10)
                        .on_edit(|s: &mut State| &mut s.asse.editing.as_mut().unwrap().last_contact),
                    ),
            );
    }

    if form.kind == "hebel" {
        col_form = col_form.child(
            col()
                .w_full()
                .gap(4.0)
                .child(label(messages::desktop_asse_expected_impact(), META_STRONG, text_2()))
                .child(
                    long_text(
                        &form.expected_effect,
                        "asse-edit-effect",
                        messages::desktop_asse_expected_impact(),
                        70.0,
                        crate::text_limits::ASSET_LINE,
                    )
                    .on_edit(|s: &mut State| &mut s.asse.editing.as_mut().unwrap().expected_effect),
                ),
        );
    }

    // 3 rating selectors (1..=5)
    let mut ratings = col().w_full().gap(8.0);
    for (caption, field, current) in [
        (messages::desktop_asse_value(), "value", form.value),
        (messages::desktop_asse_effort(), "effort", form.effort),
        (messages::desktop_asse_confidence(), "confidence", form.confidence),
    ] {
        let mut btns = row().gap(5.0);
        for score in 1..=5u8 {
            let active = score == current;
            btns = btns.child(super::projects::selected_button(
                ghost(
                    &format!("asse-edit-{field}-{score}"),
                    &format!("{score} / 5"),
                    None,
                    move |s, _| {
                        if let Some(f) = &mut s.asse.editing {
                            match field {
                                "value" => f.value = score,
                                "effort" => f.effort = score,
                                _ => f.confidence = score,
                            }
                        }
                    },
                ),
                active,
            ));
        }
        ratings = ratings.child(
            col()
                .w_full()
                .gap(4.0)
                .child(label(caption, META_STRONG, text_2()))
                .child(btns),
        );
    }
    col_form = col_form
        .child(ratings)
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(label(messages::desktop_asse_tags_placeholder(), META_STRONG, text_2()))
                .child(
                    input(&form.tags, "asse-edit-tags", messages::desktop_asse_tags(), messages::desktop_asse_tags_example())
                        .on_edit(|s: &mut State| &mut s.asse.editing.as_mut().unwrap().tags),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(label(messages::desktop_asse_markdown_notes(), META_STRONG, text_2()))
                .child(
                    long_text(
                        &form.notes,
                        "asse-edit-notes",
                        messages::desktop_asse_markdown_notes(),
                        130.0,
                        crate::text_limits::ASSET_NOTES,
                    )
                    .on_edit(|s: &mut State| &mut s.asse.editing.as_mut().unwrap().notes),
                ),
        );

    if let Some(err) = &form.error {
        col_form = col_form.child(label(err, META, glut()).wrap().role("status"));
    }

    let actions = asset_actions(&form.id, None, form.kind == "produkt");
    col_form.child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                row()
                    .key("asse-edit-archive")
                    .role("button")
                    .label(messages::desktop_asse_archive())
                    .focusable(true)
                    .press_on_return()
                    .h(36.0)
                    .px(12.0)
                    .center_y()
                    .radius(999.0)
                    .hover_fill(glut().alpha(0.14))
                    .focus_ring(2.0, 2.0, strom().alpha(0.7))
                    .disabled(!actions.available(state, messages::desktop_asse_archive()))
                    .on_press_tx(actions.handler(messages::desktop_asse_archive()))
                    .child(label(messages::desktop_asse_archive(), META_STRONG, glut())),
            )
            .child(el().grow(1.0))
            .child(ghost("asse-edit-cancel", messages::desktop_asse_cancel(), None, |s, tx| {
                s.asse.editing = None;
                tx.blur();
            }))
            .child(
                primary(state, "asse-edit-save", messages::settings_save(), 112.0, State::save_asset_edit)
                    .disabled(state.pending.is_some()),
            ),
    )
}

/// A long field the server caps for everyone (`fieldLimits`): `compose_fields::multiline` with
/// the cap from `text_limits`.
pub(super) fn long_text(value: &TextEdit, key: &str, caption: &str, height: f32, cap: usize) -> El {
    well(
        text_input(value, BODY)
            .key(key)
            .label(caption)
            .placeholder(caption, text_3())
            .return_inserts_newline(true)
            .max_len(cap)
            .w_full()
            .h(height)
            .px(14.0)
            .py(10.0)
            .radius(12.0)
            .color(text_1()),
    )
}
