use crate::i18n::messages;
use super::projects::{self, Action};
use super::*;
use crate::{
    Submitted,
    api::{
        Edit, Loaded, Page, Result, Snapshot,
        projects::{NewTimelineEntry, TimelineEntry},
    },
};
use chrono::{DateTime, Local, TimeZone, Utc};
use std::collections::BTreeMap;

fn levels() -> [&'static str; 3] {
    [messages::desktop_timeline_milestones(), messages::desktop_timeline_important_events(), messages::desktop_timeline_atomic()]
}
fn level_names() -> [&'static str; 3] {
    [messages::desktop_timeline_milestone(), messages::desktop_timeline_important(), messages::desktop_timeline_atomic()]
}

fn timeline_kinds() -> [(&'static str, &'static str, u8, &'static Icon); 9] {
    [
    ("meeting", messages::desktop_timeline_meeting(), 2, &icons::TEAM),
    ("call", messages::desktop_timeline_call(), 2, &icons::FORWARD),
    ("mail", messages::desktop_timeline_email(), 3, &icons::INBOX),
    ("slack", messages::desktop_timeline_slack(), 3, &icons::LINK),
    ("commit", messages::desktop_timeline_commit(), 3, &icons::COMMAND),
    ("milestone", messages::desktop_timeline_milestone(), 1, &icons::FLAG),
    ("decision", messages::desktop_timeline_decision(), 1, &icons::SPARK),
    ("note", messages::desktop_timeline_note(), 2, &icons::WIKI),
    ("done", messages::labels_status_done(), 3, &icons::CHECK),
    ]
}

struct EntryForm {
    initial_date: String,
    title: TextEdit,
    date: TextEdit,
    kind: usize,
    level: Option<u8>,
}

pub struct Timeline {
    zoom: u8,
    entries: Option<Result<Vec<TimelineEntry>>>,
    requested: Vec<String>,
    expanded: Option<String>,
    form: Option<EntryForm>,
    error: Option<String>,
    sources: BTreeMap<String, Result<String>>,
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            zoom: 2,
            entries: None,
            requested: Vec::new(),
            expanded: None,
            form: None,
            error: None,
            sources: BTreeMap::new(),
        }
    }
}

impl Timeline {
    pub fn reset_view(&mut self) {
        self.entries = None;
        self.expanded = None;
        self.form = None;
        self.error = None;
        self.requested.clear();
    }

    pub fn entry_added(&mut self, level: u8) {
        self.zoom = self.zoom.max(level);
        if let Some(form) = &mut self.form {
            form.title.clear();
        }
        self.error = None;
    }
}

impl State {
    pub fn timeline_has_draft(&self) -> bool {
        self.timeline.form.as_ref().is_some_and(|form| crate::draft_changed(Some([form.title.text.as_str(), &form.date.text]), ["", &form.initial_date]))
    }

    pub fn timeline_editor_open(&self) -> bool {
        self.timeline.form.is_some()
    }

    pub fn load_timeline(&mut self) {
        if let Some((project, data)) = self.model.current_project().zip(self.model.data.as_ref()) {
            let slugs: Vec<_> = std::iter::once(project)
                .chain(projects::children(data, project))
                .map(|p| p.slug.clone())
                .collect();
            self.timeline.requested.clone_from(&slugs);
            self.load(Page::Timeline(slugs));
        }
    }

    pub fn timeline_loaded(&mut self, slugs: Vec<String>, result: Result<Loaded>) {
        if slugs == self.timeline.requested {
            match result {
                Ok(Loaded::Timeline(entries)) => self.timeline.entries = Some(Ok(entries)),
                Err(error) => self.timeline.entries = Some(Err(error)),
                _ => {}
            }
        }
    }

    pub fn timeline_source_loaded(&mut self, id: String, result: Result<Loaded>) {
        match result {
            Ok(Loaded::TimelineSource(title)) => {
                self.timeline.sources.insert(id, Ok(title));
            }
            Err(error) => {
                self.timeline.sources.insert(id, Err(error));
            }
            _ => {}
        }
    }

    pub fn timeline_zoom(&mut self, direction: i8) {
        self.timeline.zoom = self
            .timeline
            .zoom
            .saturating_add_signed(direction)
            .clamp(1, 3);
    }

    fn timeline_open(&mut self, tx: &mut Tx) {
        let mut date = TextEdit::default();
        date.text = crate::api::today();
        self.timeline.form = Some(EntryForm {
            initial_date: date.text.clone(),
            title: TextEdit::default(),
            date,
            kind: 7,
            level: None,
        });
        self.timeline.error = None;
        tx.focus("timeline-title", true);
    }

    pub fn close_timeline_form(&mut self, tx: &mut Tx) -> bool {
        if self.timeline.form.take().is_none() {
            return false;
        }
        self.timeline.error = None;
        tx.focus("timeline-new", true);
        true
    }

    fn timeline_add(&mut self, tx: &mut Tx) {
        let Some((form, project)) = self
            .timeline
            .form
            .as_ref()
            .zip(self.model.current_project())
        else {
            return;
        };
        let title = form.title.text.trim();
        if title.is_empty() {
            return;
        }
        let Some(at) = entry_time(form.date.text.trim()) else {
            self.timeline.error =
                Some(messages::desktop_timeline_date_not_future().into());
            return;
        };
        let (kind, _, default, _) = timeline_kinds()[form.kind];
        let level = form.level.unwrap_or(default);
        let entry = NewTimelineEntry {
            title: title.into(),
            kind: kind.into(),
            level,
            at,
            project: project.slug.clone(),
        };
        self.timeline.error = None;
        self.submit(
            Edit::AddTimeline(entry),
            Submitted::Project(Action::TimelineAdded(level)),
            tx,
        );
    }

    pub fn timeline_error(&mut self, error: String) {
        self.timeline.error = Some(error);
    }
}

fn entry_time(text: &str) -> Option<String> {
    let today = today_date();
    let date = if text.is_empty() {
        today
    } else {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?
    };
    if date > today {
        return None;
    }
    if date == today {
        return Some(Utc::now().to_rfc3339());
    }
    let at = Local
        .from_local_datetime(&date.and_hms_opt(12, 0, 0)?)
        .single()?;
    Some(at.to_utc().to_rfc3339())
}

fn entry_form(state: &State, form: &EntryForm) -> El {
    let mut kinds = row().w_full().gap(4.0).flex_wrap();
    for (index, (_, name, _, glyph)) in timeline_kinds().into_iter().enumerate() {
        kinds = kinds.child(projects::selected_button(
            round(
                &format!("timeline-kind-{index}"),
                name,
                glyph,
                move |s, _| {
                    if let Some(form) = &mut s.timeline.form {
                        form.kind = index;
                    }
                },
            ),
            index == form.kind,
        ));
    }
    let mut levels = row()
        .gap(4.0)
        .center_y()
        .flex_wrap()
        .child(label(messages::desktop_timeline_level(), META, text_2()));
    for (i, caption) in level_names().into_iter().enumerate() {
        let level = i as u8 + 1;
        levels = levels.child(projects::selected_button(
            ghost(
                &format!("timeline-level-{level}"),
                caption,
                None,
                move |s, _| {
                    if let Some(form) = &mut s.timeline.form {
                        form.level = Some(level);
                    }
                },
            ),
            level == form.level.unwrap_or(timeline_kinds()[form.kind].2),
        ));
    }
    tile(
        col()
            .key("timeline-form")
            .w_full()
            .padding(12.0)
            .gap(8.0)
            .radius(18.0),
    )
    .child(
        input(
            &form.title,
            "timeline-title",
            messages::desktop_timeline_entry_title(),
            messages::desktop_timeline_entry_prompt(),
        )
        .on_edit(|s: &mut State| &mut s.timeline.form.as_mut().unwrap().title)
        .on_submit(State::timeline_add),
    )
    .child(kinds)
    .child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(label(messages::desktop_timeline_date(), META, text_2()))
            .child(
                input(&form.date, "timeline-date", messages::desktop_timeline_date(), messages::desktop_timeline_iso_date_placeholder())
                    .w(145.0)
                    .on_edit(|s: &mut State| &mut s.timeline.form.as_mut().unwrap().date)
                    .on_submit(State::timeline_add),
            ),
    )
    .child(levels)
    .children(
        state
            .timeline
            .error
            .as_ref()
            .map(|message| label(message, META, glut()).wrap().role("status")),
    )
    .child(
        row()
            .w_full()
            .gap(6.0)
            .justify_end()
            .child(ghost("timeline-cancel", messages::desktop_timeline_cancel(), None, |s, tx| {
                s.close_timeline_form(tx);
            }))
            .child(
                ghost("timeline-add", messages::desktop_timeline_add_entry(), None, State::timeline_add)
                    .disabled(state.pending.is_some() || form.title.text.trim().is_empty()),
            ),
    )
}

fn detail(state: &State, data: &Snapshot, entry: &TimelineEntry, kind: &str) -> El {
    let mut detail = col().w_full().pl(111.0).pr(6.0).pb(8.0).gap(6.0);
    if let Some(body) = &entry.body {
        detail = detail.child(label(body, BODY, text_2()).wrap());
    }
    if let Some(source) = &entry.source_id {
        detail = detail.child(match state.timeline.sources.get(source) {
            Some(Ok(title)) => label(messages::desktop_timeline_source_title(title), META, text_2()).wrap(),
            Some(Err(error)) => label(error.one_line(), META, glut()).wrap(),
            None => label(messages::desktop_timeline_source_loading(), META, text_3()),
        });
    }
    let date = crate::api::parse_time(&entry.at)
        .map(|d| long_date(d.with_timezone(&Local).date_naive()))
        .unwrap_or_default();
    let mut metadata = format!(
        "{kind} · {} · {date}",
        level_names()[usize::from(entry.level.clamp(1, 3) - 1)]
    );
    if let Some(actor) = data.actor(entry.actor_id.as_deref(), None) {
        metadata.push_str(&messages::desktop_timeline_author_suffix(actor.display()));
    }
    let mut buttons = row().gap(6.0).flex_wrap();
    if let Some(num) = entry.task {
        buttons = buttons.child(ghost(
            &format!("timeline-task-{num}"),
            &messages::desktop_timeline_open_task(num),
            None,
            move |s, tx| s.open_task(num, tx),
        ));
    }
    let id = entry.id.clone();
    let title = entry.title.clone();
    detail.child(label(metadata, META, text_3()).wrap()).child(
        buttons.child(
            ghost(
                &format!("timeline-remove-{id}"),
                messages::desktop_timeline_remove(),
                Some(&icons::TRASH),
                move |s, tx| {
                    s.submit(
                        Edit::RemoveTimeline(id.clone()),
                        Submitted::Project(Action::TimelineRemoved(title.clone())),
                        tx,
                    )
                },
            )
            .disabled(state.pending.is_some()),
        ),
    )
}

fn row_entry(state: &State, data: &Snapshot, entry: &TimelineEntry, date: Option<NaiveDate>) -> El {
    let (_, kind, _, icon_kind) = timeline_kinds()
        .iter()
        .copied()
        .find(|(kind, ..)| *kind == entry.kind)
        .unwrap_or(timeline_kinds()[7]);
    let expanded = state.timeline.expanded.as_ref() == Some(&entry.id);
    let id = entry.id.clone();
    let source = entry.source_id.clone();
    let date = date
        .map(|d| d.format(messages::desktop_dates_numeric_date()).to_string())
        .unwrap_or_default();
    let milestone = entry.level == 1;
    let project = entry
        .project
        .as_ref()
        .filter(|slug| Some(*slug) != state.model.project.as_ref())
        .and_then(|slug| data.projects.iter().find(|p| &p.slug == slug));
    let mut caption = col().grow(1.0).min_w(0.0).gap(2.0).child(
        label(
            &entry.title,
            if milestone { TITLE } else { STRONG },
            text_1(),
        )
        .wrap(),
    );
    if let Some(project) = project {
        caption = caption.child(label(&project.name, META, text_3()).wrap());
    }
    let expand = {
        let id = id.clone();
        move |s: &mut State, _: &mut Tx| {
            s.timeline.expanded = (!expanded).then(|| id.clone());
            if !expanded && let Some(source) = source.as_ref().filter(|id| !s.timeline.sources.contains_key(*id)) {
                s.load(Page::TimelineSource(source.clone()));
            }
        }
    };
    let action = row()
        .key(format!("timeline-entry-{id}"))
        .role("button")
        .label(&entry.title)
        .focusable(true)
        .press_on_return()
        .a11y_selected(expanded)
        .focus_ring(2.0, 2.0, strom().alpha(0.7))
        .w_full()
        .min_h(if milestone { 42.0 } else { 35.0 })
        .py(3.0)
        .gap(10.0)
        .center_y()
        .radius(12.0)
        .hover_fill(fill_1())
        .on_press_tx(expand.clone())
        .child(label(date, META, text_3()).w(66.0))
        .child(
            el().size(25.0, 25.0)
                .radius(999.0)
                .center()
                .fill(if milestone {
                    strom().alpha(0.17)
                } else {
                    fill_2()
                })
                .border(
                    1.0,
                    if milestone {
                        strom().alpha(0.6)
                    } else {
                        line_strong()
                    },
                )
                .child(icon(
                    icon_kind,
                    13.0,
                    if milestone { strom() } else { text_2() },
                )),
        )
        .child(caption)
        .children(
            entry
                .task
                .map(|num| label(format!("Z-{num}"), MONO, text_3()).pr(5.0)),
        );
    let path = format!("/projekte/{}?tab=timeline", entry.project.as_deref()
        .or(state.model.project.as_deref()).unwrap_or_default());
    let title = entry.title.clone();
    let task = entry.task;
    let live_id = id.clone();
    let action = super::context::with_checked_menu(
        action,
        move |s| {
            s.timeline
                .entries
                .as_ref()
                .and_then(|entries| entries.as_ref().ok())
                .is_some_and(|entries| entries.iter().any(|entry| entry.id == live_id))
        },
        move |state| {
            use super::context::{Item, references};
            let mut items = vec![Item::new(
                if expanded {
                    messages::desktop_timeline_hide_details()
                } else {
                    messages::desktop_timeline_show_details()
                },
                expand.clone(),
            )];
            if let Some(num) = task {
                items.push(Item::new(messages::desktop_timeline_open_task(num), move |s, tx| {
                    s.open_task(num, tx)
                }));
            }
            items.extend(references(id.clone(), path.clone()));
            if state.pending.is_none() {
                let id = id.clone();
                let title = title.clone();
                items.push(
                    Item::new(messages::desktop_timeline_remove(), move |s, tx| {
                        s.submit(
                            Edit::RemoveTimeline(id.clone()),
                            Submitted::Project(Action::TimelineRemoved(title.clone())),
                            tx,
                        )
                    })
                    .danger(),
                );
            }
            items
        },
    );
    col()
        .w_full()
        .child(action)
        .children(expanded.then(|| detail(state, data, entry, kind)))
}

fn gap(newer: DateTime<Utc>, older: DateTime<Utc>, zoom: u8, hidden: usize) -> Option<El> {
    let days = ((newer - older).num_seconds() as f32 / 86400.0).max(0.0);
    let silence = days >= 21.0;
    let pixels = (24.0 + f32::from(zoom) * 4.0) * days.ln_1p();
    let height = pixels.max(if silence {
        76.0
    } else if hidden > 0 {
        44.0
    } else {
        0.0
    });
    if height < 1.0 {
        return None;
    }
    let mut text = Vec::new();
    if silence {
        text.push(messages::desktop_timeline_days_without_entries(days.round() as i64));
    }
    if hidden > 0 {
        text.push(messages::desktop_timeline_hidden_entries(hidden));
    }
    Some(
        row()
            .h(height)
            .w_full()
            .pl(87.0)
            .gap(22.0)
            .center_y()
            .child(el().w(1.0).h_full().fill(line_strong()))
            .children((!text.is_empty()).then(|| label(text.join(" · "), META, text_3()).wrap())),
    )
}

pub fn view(state: &State, data: &Snapshot) -> El {
    let zoom = state.timeline.zoom;
    let mut bar = row().w_full().gap(5.0).center_y().flex_wrap().child(
        ghost("timeline-minus", "−", None, |s, _| s.timeline_zoom(-1))
            .label(messages::desktop_timeline_zoom_out())
            .help(crate::keys::hint("timeline.zoomOut"))
            .disabled(zoom == 1),
    );
    for (index, caption) in levels().into_iter().enumerate() {
        let level = index as u8 + 1;
        bar = bar.child(projects::selected_button(
            ghost(
                &format!("timeline-zoom-{level}"),
                caption,
                None,
                move |s, _| s.timeline.zoom = level,
            ),
            zoom == level,
        ));
    }
    bar = bar
        .child(
            ghost("timeline-plus", "+", None, |s, _| s.timeline_zoom(1))
                .label(messages::desktop_timeline_zoom_in())
                .help(crate::keys::hint("timeline.zoomIn"))
                .disabled(zoom == 3),
        )
        .child(el().grow(1.0))
        .child(
            ghost(
                "timeline-new",
                messages::desktop_timeline_entry(),
                Some(&icons::PLUS),
                State::timeline_open,
            )
            .disabled(state.timeline.form.is_some()),
        );

    let mut body = col().key("timeline").w_full().gap(6.0).child(bar);
    if let Some(form) = &state.timeline.form {
        body = body.child(entry_form(state, form));
    }
    match &state.timeline.entries {
        None => body.child(label(messages::desktop_timeline_loading(), META, text_2())),
        Some(Err(error)) => body.child(label(error.one_line(), META, glut()).wrap().role("status")),
        Some(Ok(entries)) if entries.is_empty() => {
            body.child(empty(messages::desktop_timeline_empty(), "timeline-empty"))
        }
        Some(Ok(entries)) => {
            let mut list = col().key("timeline-entries").w_full().child(
                row()
                    .h(28.0)
                    .pl(4.0)
                    .gap(11.0)
                    .center_y()
                    .child(label(messages::nav_today(), META_STRONG, text_1()).w(66.0))
                    .child(bead(strom(), 9.0)),
            );
            let mut newer = Utc::now();
            let mut hidden = 0;
            let mut oldest = newer;
            let mut seen_date = None;
            for entry in entries {
                let at = crate::api::parse_time(&entry.at).unwrap_or(newer);
                oldest = at;
                if entry.level > zoom {
                    hidden += 1;
                    continue;
                }
                list = list.children(gap(newer, at, zoom, hidden));
                let date = at.with_timezone(&Local).date_naive();
                list = list.child(row_entry(
                    state,
                    data,
                    entry,
                    (Some(date) != seen_date).then_some(date),
                ));
                seen_date = Some(date);
                newer = at;
                hidden = 0;
            }
            if hidden > 0 {
                list = list.children(gap(newer, oldest, zoom, hidden));
            }
            body.child(list)
        }
    }
}
