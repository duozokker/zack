use crate::i18n::messages;
use super::*;
use crate::{
    Palette, Pick, Picker,
    api::{Status, TaskHit},
};
use rune::{Curve, Easing, ScrollSpec};

pub(super) fn dismissible_scrim(
    key: &str,
    dismiss: impl Fn(&mut State, &mut Tx) + Clone + 'static,
) -> El {
    super::file_drop::Place::Refuse.target(overlay_fade(el()
        .key(key)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .modal_trap()
        .on_escape(dismiss.clone())
        .child(layer().fill(shade(0.45)).on_press_tx(dismiss))))
}

pub(super) fn rise(sheet: El, look: Look, distance: f32) -> El {
    overlay_motion(sheet, look, Transition::offset(0.0, distance).combined(Transition::scale(0.98)))
}

pub(super) fn overlay_motion(surface: El, look: Look, travel: Transition) -> El {
    if look.reduced {
        overlay_fade(surface)
    } else {
        let ease_out = Easing::cubic(0.22, 1.0, 0.36, 1.0);
        let mut transition = travel.combined(Transition::opacity());
        // Finish the fade early so the surface is solid through the final part of its travel.
        transition.insertion.opacity_window = (0.0, 0.7);
        surface.transition(transition).transition_motion(
            Curve::tween_proportional(0.28, ease_out),
            Curve::tween_proportional(0.20, ease_out),
        )
    }
}

pub fn sign_in(state: &State, look: Look, insets: rune::ChromeInsets) -> El {
    let sign_in = &state.sign_in;
    let (form, action, submit): (El, &str, fn(&mut State, &mut Tx)) =
        if let Some(email) = &sign_in.sent_to {
            (
                col()
                    .w_full()
                    .gap(8.0)
                    .child(label(crate::i18n::messages::login_code_sent_long(email), META, text_2()).wrap())
                    .child(label(crate::i18n::messages::login_code_label(), META_STRONG, text_2()).pt(8.0))
                    .child(
                        input(&sign_in.code, "login-code", crate::i18n::messages::login_code_label(), crate::i18n::messages::login_code_placeholder())
                            .secure()
                            .on_edit(|state: &mut State| &mut state.sign_in.code)
                            .on_submit(State::verify_login_code),
                    ),
                crate::i18n::messages::login_submit(),
                State::verify_login_code,
            )
        } else {
            let mut fields = col().w_full().gap(8.0);
            if !state.url_fixed {
                fields = fields
                    .child(label(crate::i18n::messages::login_server_label(), META_STRONG, text_2()))
                    .child(
                        input(&state.url, "server-url", crate::i18n::messages::login_server_label(), "https://zack.example")
                            .on_edit(|state: &mut State| &mut state.url)
                            .on_submit(|_: &mut State, tx| tx.focus("login-email", true)),
                    );
            }
            (
                fields
                    .child(label(crate::i18n::messages::login_email_label(), META_STRONG, text_2()).pt(4.0))
                    .child(
                        input(&sign_in.email, "login-email", crate::i18n::messages::login_email_label(), crate::i18n::messages::login_email_placeholder())
                            .on_edit(|state: &mut State| &mut state.sign_in.email)
                            .on_submit(State::send_login_code),
                    ),
                crate::i18n::messages::login_send_code(),
                State::send_login_code,
            )
        };
    let mut card = theme::sheet(
        col()
            .key("sign-in-card")
            .w(420.0)
            .padding(30.0)
            .gap(14.0)
            .radius(26.0),
        look.blur,
    )
    .child(
        col()
            .gap(6.0)
            .child(label(crate::i18n::messages::login_title(), PANEL, text_1()))
            .child(label(crate::i18n::messages::login_intro(), BODY, text_2())),
    )
    .child(form)
    .children(state.error.as_ref().map(|error| {
        row()
            .key("error")
            .role("status")
            .w_full()
            .gap(8.0)
            .center_y()
            .child(bead(glut(), 7.0))
            .child(label(error, META, glut_ink()).wrap().grow(1.0).min_w(0.0))
    }));
    if state.auth_busy() {
        card = card.child(label(crate::i18n::messages::login_busy(), META, text_2()).role("status").pt(6.0));
    } else {
        card = card.child(
            theme::chrome_face(state.art.as_ref(), 360.0, 46.0)
                .key("login-submit")
                .role("button")
                .label(action)
                .focusable(true)
                .press_on_return()
                .press_scale(0.975)
                .motion(rune::tok::motion::SNAPPY)
                .focus_ring(2.0, 3.0, strom().alpha(0.8))
                .on_press_tx(submit)
                .mt(6.0)
                .child(label(action, STRONG, on_chrome())),
        );
        if sign_in.sent_to.is_some() {
            card = card.child(row().w_full().justify_center().child(ghost(
                "reset-code",
                crate::i18n::messages::login_new_code(),
                None,
                State::reset_login_code,
            )));
        }
    }
    let mut stage = col().gap(34.0).items_center().child(theme::wordmark(state.art.as_ref(), 240.0)).child(card);
    if !look.reduced {
        stage = stage.transition(Transition::offset(0.0, 18.0).combined(Transition::opacity()));
    }
    let root = super::window(state, look, el().key("setup").w_full().h_full());
    root.child(
        el().pin(Some(0.0), Some(0.0), Some(insets.trailing), None)
            .h(insets.height.max(1.0))
            .window_drag(),
    )
    .child(
        col()
            .w_full()
            .h_full()
            .padding(24.0)
            .center()
            .child(stage)
            .child(
                label(crate::i18n::messages::login_tagline(), META, text_2())
                    .pt(24.0),
            ),
    )
}

pub fn composer(state: &State, look: Look) -> El {
    let project = (state.model.screen == Screen::Project)
        .then(|| state.model.current_project())
        .flatten();
    let mut sheet = theme::overlay_sheet(
        col()
            .key("composer")
            .role("dialog")
            .label(messages::desktop_palette_new_task())
            .w(620.0)
            .padding(20.0)
            .gap(14.0)
            .radius(26.0),
    )
    .child(
        row()
            .w_full()
            .gap(10.0)
            .center_y()
            .child(theme::orb(state.art.as_ref(), 28.0).child(icon(&icons::PLUS, 14.0, on_chrome())))
            .child(label(messages::desktop_palette_new_task(), TITLE, text_1()).grow(1.0))
            .children(project.map(|p| {
                chip(
                    row()
                        .gap(7.0)
                        .center_y()
                        .child(bead(project_hue(state.model.data.as_ref(), p), 7.0))
                        .child(label(&p.name, META, text_2())),
                )
            }))
            .child(round("close-composer", messages::common_close(), &icons::CLOSE, State::close_composer)),
    )
    .child(
        row().w_full().gap(6.0).center_y()
            .child(
                input(&state.title, "composer-input", messages::desktop_palette_task_title(), messages::desktop_palette_capture_prompt())
                    .on_edit(|state: &mut State| &mut state.title)
                    .on_submit(|s: &mut State, tx| s.create(false, tx))
                    .grow(1.0)
                    .min_w(0.0),
            )
            .children(mic(state, crate::dictate::Spot::ComposeTitle)),
    )
    .child(col().key("composer-scroll").w_full().shrink().min_h(0.0).max_h(430.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(super::compose_fields::fields(state)))
    .child(super::memo::controls(state))
    .children(state.error.as_ref().map(|error| {
        label(error, META, glut_ink()).w_full().wrap().role("status")
    }))
    .child(
        row()
            .w_full()
            .center_y()
            .gap(16.0)
            .child(shortcut(&crate::keys::hint("text.send"), messages::desktop_palette_more_tasks()))
            .children((!state.composer_has_draft()).then(|| shortcut(&crate::keys::hint("close"), messages::common_close())))
            .child(el().grow(1.0))
            .child(if state.voice.busy() {
                label(messages::desktop_palette_uploading(), META, text_2()).role("status")
            } else if state.voice.recording.is_some() {
                el()
            } else {
                let caption = if state.voice.attachment.is_some() { messages::settings_save() } else { messages::desktop_palette_create() };
                primary(state, "create-task", caption, 116.0, |s, tx| {
                    s.play_user_sound(crate::preferences::Sound::Press);
                    s.create(false, tx);
                })
            }),
    );
    sheet = rise(sheet, look, 40.0);
    dismissible_scrim("composer-overlay", State::composer_escape).child(
        col()
            .pin(Some(0.0), None, Some(0.0), Some(26.0))
            .items_center()
            .child(sheet),
    )
}

/// One line of the command palette.
#[derive(Clone)]
pub enum Entry {
    Screen(Screen),
    Command(&'static str, &'static str),
    Task(u32, String, Status),
    Project(String, String),
    Doc(String, String),
    /// A person by handle and name, with the open-task count `search` gave.
    Person(String, String, Option<u32>),
    Context(u32, &'static str, crate::shell::TaskCommand),
    Layout(char, &'static str),
    Idea(u32, String, String),
    Asset(String, String),
    Win(String, String),
    /// The current project's pinned entries (web `pin:new:`, `pin:timeline:`, `pin:tasks:`).
    PinNew(String),
    PinTimeline(String, String),
    PinTasks(String, String),
    /// The context task due on the date the query names (web `verb:due-parsed:`).
    Due(u32, String, String),
    /// The context task to a person the query names (web `verb:assign-to:`).
    AssignTo(u32, String, String),
    /// The Verlauf for the range the query names (web `history:`).
    History(String, String, String),
}

/// The table row a palette entry's keys come from, as the web's palette shows them.
fn entry_shortcut(entry: &Entry) -> Option<&'static str> {
    use crate::shell::TaskCommand as C;
    Some(match entry {
        Entry::Screen(screen) => return crate::keys::nav_id(*screen),
        Entry::Layout(key, _) => match key {
            'l' => "alle.list",
            'o' => "alle.board",
            'e' => "alle.table",
            _ => "alle.graph",
        },
        Entry::PinNew(..) => "newTask",
        Entry::Command(id, _) => match *id {
            "new" => "newTask",
            "help" => "help",
            "rail" => "rail",
            "transcript" => "transcript",
            "timer-start" | "timer-stop" => "time.toggle",
            "settings" => "settings.open",
            "browser" => "browser.open",
            "new-idea" => "idea.new",
            _ => return None,
        },
        Entry::Context(_, _, command) => match command {
            C::ApproveDraft => "task.assign",
            C::DiscardDraft => "task.done",
            C::Status(Status::Done) => "task.done",
            C::Status(Status::Doing | Status::Todo) => "task.start",
            C::Status(Status::Backlog) => "task.backlog",
            C::Assign => "task.assign",
            C::Priority => "task.priority",
            C::Project => "task.project",
            C::Plan => "task.plan",
            C::Open => "list.open",
            _ => return None,
        },
        _ => return None,
    })
}

pub fn palette_entries(state: &State) -> Vec<Entry> {
    let Some(palette) = &state.palette else { return Vec::new() };
    let query = palette.query.text.trim().to_lowercase();
    let hit = |text: &str| query.is_empty() || text.to_lowercase().contains(&query);
    let mut entries = Vec::new();
    let data = state.model.data.as_ref();
    // The web's answer for what is typed, only while the field still says it.
    let found = palette.hits.as_ref().filter(|(q, _)| q.to_lowercase() == query).map(|(_, hits)| hits);
    // 1. The current project, pinned while nothing is typed.
    if query.is_empty() && state.model.screen == Screen::Project
        && let Some(project) = state.model.current_project()
    {
        entries.push(Entry::PinNew(project.name.clone()));
        entries.push(Entry::PinTimeline(project.slug.clone(), project.name.clone()));
        entries.push(Entry::PinTasks(project.slug.clone(), project.name.clone()));
    }
    // 2. The task's verbs, then what the query names for it: a date, a person.
    if let Some(task) = crate::shell::context_task(state) {
        entries.extend(crate::shell::task_commands(&task, state.panel.is_some())
            .into_iter().filter(|(caption, _)| hit(caption))
            .map(|(caption, command)| Entry::Context(task.num, caption, command)));
        if let Some(date) = found.and_then(|hits| hits.date.as_ref())
            && let Some(day) = date.found.as_ref().and_then(|m| m.date.as_ref().map(|d| (d, &m.label)))
            && day.0.as_str() >= date.today.as_str()
            && *day.0 != crate::shell::tomorrow()
        {
            entries.push(Entry::Due(task.num, day.0.clone(), day.1.clone()));
        }
        if task.status != Status::Draft {
            let person = query.trim_start_matches('@');
            let person = ["zuweisen an ", "zuweisen ", "an ", "für ", "assign to ", "assign ", "to ", "for "] // i18n-ignore: query syntax
                .iter()
                .find_map(|prefix| person.strip_prefix(prefix))
                .unwrap_or(person)
                .trim_start_matches('@')
                .trim(); // i18n-ignore: accepted query prefixes in both languages.
            if person.chars().count() >= 2 {
                let hard = task.weight.as_deref() == Some("hard");
                for actor in data.map(|d| d.actors.as_slice()).unwrap_or_default().iter()
                    .filter(|a| a.disabled_at.is_none() && !(hard && a.kind == "agent"))
                    .filter(|a| a.handle.to_lowercase().starts_with(person) || a.name.to_lowercase().contains(person))
                    .take(2)
                {
                    let shown = if actor.kind == "agent" { actor.handle.clone() } else { actor.name.clone() };
                    entries.push(Entry::AssignTo(task.num, actor.handle.clone(), shown));
                }
            }
        }
    }
    // 3. A range the query names, in the Verlauf.
    if let Some(date) = found.and_then(|hits| hits.date.as_ref())
        && let Some((range, label)) = date.found.as_ref().and_then(|m| m.range.as_ref().map(|r| (r, &m.label)))
        && range.from.as_str() <= date.today.as_str()
    {
        entries.push(Entry::History(range.from.clone(), range.to.clone(), label.clone()));
    }
    // 4. People the query names, with their open tasks.
    let mut shown_tasks: Vec<u32> = Vec::new();
    if let Some(hits) = found {
        for actor in hits.actors.iter().take(4) {
            let name = if actor.kind == "agent" { actor.handle.clone() } else { actor.name.clone() };
            entries.push(Entry::Person(actor.handle.clone(), name, actor.open_count));
            for task in actor.open_tasks.iter().take(3) {
                shown_tasks.push(task.num);
                entries.push(Entry::Task(task.num, task.title.clone(), task.status));
            }
        }
    }
    for (id, title) in [
        ("new", messages::desktop_palette_new_task()), ("browser", messages::desktop_palette_browser()),
        ("help", messages::desktop_palette_show_shortcuts()), ("rail", messages::desktop_palette_toggle_rail()),
        ("settings", messages::settings_title()), ("new-agent", messages::desktop_palette_new_agent()), ("new-project", messages::desktop_palette_new_project()),
        ("trash", messages::labels_status_trash()), ("sign-out", messages::settings_sign_out()),
    ] {
        if hit(title) {
            entries.push(Entry::Command(id, title));
        }
    }
    if hit(messages::desktop_palette_transcript()) {
        entries.push(Entry::Command("transcript", messages::desktop_palette_transcript()));
    }
    // The web's name and keywords ("notiz" finds it too).
    if state.area_on("wiki") && (hit(messages::desktop_palette_new_wiki_page()) || hit("notiz") || hit("note")) {
        entries.push(Entry::Command("new-doc", messages::desktop_palette_new_wiki_page()));
    }
    // Same commands, words and order as the web palette; gone with the time area.
    if state.time_on() {
        let timer_running = state.time.timer.is_some();
        let hit_any = |words: &[&str]| words.iter().any(|word| hit(word));
        if timer_running && hit_any(&[messages::desktop_palette_stop_timer(), "zeit", "stoppuhr", "time", "stopwatch", "tracking"]) {
            entries.push(Entry::Command("timer-stop", messages::desktop_palette_stop_timer()));
        }
        if !timer_running && hit_any(&[messages::desktop_palette_start_timer(), "zeit", "stoppuhr", "time", "stopwatch", "tracking"]) {
            entries.push(Entry::Command("timer-start", messages::desktop_palette_start_timer()));
        }
        if timer_running && hit_any(&[messages::desktop_palette_switch_timer(), "zeit", "time"]) {
            entries.push(Entry::Command("timer-switch", messages::desktop_palette_switch_timer()));
        }
        if hit_any(&[messages::desktop_palette_log_time(), "stunden", "buchen", "erfassen", "eintragen", "gestern", "hours", "yesterday"]) {
            entries.push(Entry::Command("time-log", messages::desktop_palette_log_time()));
        }
    }
    if state.ideas_on() && [messages::desktop_palette_capture_idea(), "ideen", "ideenboerse", "ideas", "brainstorm", "funke"].iter().any(|word| hit(word)) {
        entries.push(Entry::Command("new-idea", messages::desktop_palette_capture_idea()));
    }
    if state.area_on("asse") && [messages::desktop_palette_record_win(), "asse", "aces", "lob", "anhaltspunkt", "win"].iter().any(|word| hit(word)) {
        entries.push(Entry::Command("new-win", messages::desktop_palette_record_win()));
    }
    for screen in Screen::NAV.into_iter().chain(Screen::MORE).filter(|screen| state.screen_visible(*screen)) {
        if hit(screen.label()) {
            entries.push(Entry::Screen(screen));
        }
    }
    for (key, caption) in [('l', messages::desktop_palette_layout_list()), ('o', messages::desktop_palette_layout_board()), ('e', messages::desktop_palette_layout_table()), ('r', messages::desktop_palette_layout_graph())] {
        if hit(caption) { entries.push(Entry::Layout(key, caption)); }
    }
    if query.is_empty() {
        return entries;
    }
    let mut tasks: Vec<(u32, String, Status)> = data
        .map(|d| {
            d.tasks
                .iter()
                .filter(|t| hit(&t.title) || t.reference().to_lowercase() == query || t.num.to_string() == query)
                .take(8)
                .map(|t| (t.num, t.title.clone(), t.status))
                .collect()
        })
        .unwrap_or_default();
    let mut projects: Vec<(String, String)> = data
        .map(|d| {
            d.projects
                .iter()
                .filter(|p| hit(&p.name) || hit(&p.slug))
                .map(|p| (p.slug.clone(), p.name.clone()))
                .collect()
        })
        .unwrap_or_default();
    let mut docs: Vec<(String, String)> = Vec::new();
    let mut ideas: Vec<(u32, String, String)> = state
        .ideas
        .all_ideas()
        .iter()
        .filter(|i| {
            hit(&i.title)
                || format!("i-{}", i.num) == query
                || i.num.to_string() == query
        })
        .take(5)
        .map(|i| (i.num, i.title.clone(), i.stage.clone()))
        .collect();
    tasks.retain(|(num, ..)| !shown_tasks.contains(num));
    if let Some(hits) = found {
        for TaskHit { num, title, status } in &hits.tasks {
            if !tasks.iter().any(|(n, ..)| n == num) && !shown_tasks.contains(num) {
                tasks.push((*num, title.clone(), *status));
            }
        }
        for project in &hits.projects {
            if !projects.iter().any(|(slug, _)| *slug == project.slug) {
                projects.push((project.slug.clone(), project.name.clone()));
            }
        }
        if state.area_on("wiki") { docs = hits.docs.iter().map(|d| (d.slug.clone(), d.title.clone())).collect(); }
        for idea in &hits.ideas {
            if !ideas.iter().any(|(n, ..)| *n == idea.num) {
                ideas.push((idea.num, idea.title.clone(), idea.stage.clone()));
            }
        }
    }
    entries.extend(tasks.into_iter().take(10).map(|(n, t, s)| Entry::Task(n, t, s)));
    entries.extend(projects.into_iter().take(5).map(|(s, n)| Entry::Project(s, n)));
    entries.extend(docs.into_iter().take(5).map(|(s, t)| Entry::Doc(s, t)));
    entries.extend(ideas.into_iter().take(5).filter(|_| state.ideas_on()).map(|(n, t, s)| Entry::Idea(n, t, s)));
    if let Some((_, hits)) = palette.hits.as_ref().filter(|(q, _)| q.to_lowercase() == query && state.area_on("asse")) {
        entries.extend(hits.assets.iter().take(5).map(|a| Entry::Asset(a.id.clone(), a.title.clone())));
        entries.extend(hits.wins.iter().take(5).map(|w| Entry::Win(w.id.clone(), w.title.clone())));
    }
    entries
}

pub fn run_palette(state: &mut State, index: usize, tx: &mut Tx) {
    let Some(entry) = palette_entries(state).into_iter().nth(index) else { return };
    state.palette = None;
    tx.blur();
    match entry {
        Entry::Screen(screen) => state.show(screen, tx),
        Entry::Command("new", _) => state.open_composer(tx),
        Entry::Command("settings", _) => state.open_settings(tx),
        Entry::Command("new-agent", _) => {
            state.show(Screen::Agents, tx);
            state.new_agent(tx);
        }
        Entry::Command("new-project", _) => {
            state.show(Screen::Projects, tx);
            state.new_project(tx);
        }
        Entry::Command("transcript", _) => state.open_transcripts(tx),
        Entry::Command("help", _) => state.open_help(tx),
        Entry::Command("rail", _) => state.toggle_rail(tx),
        Entry::Command("new-doc", _) => state.wiki_new(tx),
        Entry::Command("new-idea", _) => state.open_quick_idea(tx),
        Entry::Command("new-win", _) => state.open_win_capture(None, None, tx),
        Entry::Command("timer-start" | "timer-switch", _) => state.time_open_quick_start(tx),
        Entry::Command("timer-stop", _) => state.time_stop_timer(tx),
        Entry::Command("time-log", _) => {
            let prefill = crate::shell::context_task(state).map(|task| format!("Z-{} ", task.num));
            state.time_open_line(prefill, tx);
        }
        Entry::Command("trash", _) => state.show_trash(tx),
        Entry::Command("sign-out", _) => state.sign_out(tx),
        Entry::Command(_, _) => state.open_in_browser(tx),
        Entry::Person(handle, ..) => {
            state.model.filter = Default::default();
            state.model.filter.person = Some(handle);
            state.show(Screen::Alle, tx);
        }
        Entry::PinNew(..) => state.open_composer(tx),
        Entry::PinTimeline(slug, _) => {
            state.show_project(&slug, tx);
            state.show_project_tab(super::projects::Tab::Timeline, tx);
        }
        Entry::PinTasks(slug, _) => {
            state.model.filter = Default::default();
            state.model.filter.project = Some(slug);
            state.show(Screen::Alle, tx);
        }
        Entry::Due(num, date, _) => state.run_task_command(num, crate::shell::TaskCommand::DueOn(date), tx),
        Entry::AssignTo(num, handle, _) => state.run_task_command(num, crate::shell::TaskCommand::AssignTo(handle), tx),
        Entry::History(from, to, _) => state.show_history_range(from, to, tx),
        Entry::Task(num, ..) => state.open_task(num, tx),
        Entry::Project(slug, _) => state.show_project(&slug, tx),
        Entry::Doc(slug, _) => {
            state.close_overlays(tx);
            state.open_doc(&slug, tx);
        }
        Entry::Context(num, _, action) => state.run_task_command(num, action, tx),
        Entry::Layout(key, _) => state.alle_view(key, tx),
        Entry::Idea(num, ..) => state.open_idea(num, tx),
        Entry::Asset(id, _) => state.open_asse_deep(None, Some(id), None, tx),
        Entry::Win(id, _) => state.open_asse_deep(Some(super::asse::Tab::Erfolge), None, Some(id), tx),
    }
}

pub fn palette(state: &State, palette: &Palette, look: Look, width: f32) -> El {
    let entries = palette_entries(state);
    let mut list = col()
        .key("palette-results")
        .role("listbox")
        .w_full()
        .max_h(380.0)
        .gap(2.0)
        .scroll(ScrollSpec { stick_bottom: false });
    let mut last_kind = "";
    for (index, entry) in entries.iter().enumerate() {
        let kind = match entry {
            Entry::PinNew(..) | Entry::PinTimeline(..) | Entry::PinTasks(..) => messages::desktop_palette_pinned(),
            Entry::Screen(_) | Entry::Layout(..) => messages::desktop_palette_go_to(),
            Entry::Command(..) => messages::desktop_palette_actions(),
            Entry::Context(..) | Entry::Due(..) | Entry::AssignTo(..) => messages::desktop_palette_task(),
            Entry::History(..) => messages::nav_history(),
            Entry::Person(..) => messages::desktop_palette_people(),
            Entry::Task(..) => messages::desktop_palette_tasks(),
            Entry::Project(..) => messages::nav_projects(),
            Entry::Doc(..) => messages::nav_wiki(),
            Entry::Idea(..) => messages::nav_ideas(),
            Entry::Asset(..) | Entry::Win(..) => messages::nav_aces(),
        };
        if kind != last_kind {
            last_kind = kind;
            let context = match entry {
                Entry::Context(num, ..) | Entry::Due(num, ..) | Entry::AssignTo(num, ..) => crate::shell::context_task(state)
                    .map(|task| format!("Z-{num} · {}", task.title)),
                Entry::PinNew(name) => Some(messages::desktop_palette_pinned_project(name)),
                _ => None,
            };
            list = list.child(label(context.as_deref().unwrap_or(kind), EYEBROW, text_3()).truncate().pl(12.0).pt(8.0).pb(2.0));
        }
        let (glyph, title, meta): (El, String, Option<String>) = match entry {
            Entry::Screen(screen) => (icon(super::label_for(*screen), 15.0, text_2()), screen.label().into(), None),
            Entry::Command("new", title) => (icon(&icons::PLUS, 15.0, text_2()), (*title).into(), None),
            Entry::Command("new-doc", title) => (icon(&icons::WIKI, 15.0, text_2()), (*title).into(), None),
            Entry::Command("new-idea", title) => (icon(&icons::BULB, 15.0, text_2()), (*title).into(), None),
            Entry::Command("new-win", title) => (icon(&icons::FLAG, 15.0, text_2()), (*title).into(), None),
            Entry::Command("timer-start" | "timer-switch" | "timer-stop", title) => (icon(&icons::CLOCK, 15.0, text_2()), (*title).into(), None),
            Entry::Command("time-log", title) => (icon(&icons::CLOCK, 15.0, text_2()), (*title).into(), None),
            Entry::Command(_, title) => (icon(&icons::EXTERNAL, 15.0, text_2()), (*title).into(), None),
            Entry::Task(num, title, status) => (
                ring(
                    &crate::api::Task { status: *status, ..Default::default() },
                    14.0,
                    false,
                ),
                title.clone(),
                Some(format!("Z-{num}")),
            ),
            Entry::Project(slug, name) => {
                let hue = state
                    .model
                    .data
                    .as_ref()
                    .and_then(|d| d.projects.iter().find(|p| &p.slug == slug))
                    .map_or(silber(), |p| project_hue(state.model.data.as_ref(), p));
                (el().size(15.0, 15.0).center().child(bead(hue, 7.0)), name.clone(), None)
            }
            Entry::Doc(_, title) => (icon(&icons::WIKI, 15.0, text_2()), title.clone(), None),
            Entry::Context(_, title, _) => (icon(&icons::CHECK, 15.0, text_2()), (*title).into(), None),
            Entry::Layout(_, title) => (icon(&icons::ALL, 15.0, text_2()), (*title).into(), None),
            Entry::Asset(_, title) => (icon(&icons::ASSE, 15.0, text_2()), title.clone(), None),
            Entry::Win(_, title) => (icon(&icons::FLAG, 15.0, text_2()), title.clone(), None),
            Entry::Person(handle, name, count) => (
                icon(&icons::TEAM, 15.0, text_2()),
                name.clone(),
                Some(count.map_or_else(|| format!("@{handle}"), |n| messages::desktop_palette_open_tasks_count(n as i64))),
            ),
            Entry::PinNew(name) => (icon(&icons::PLUS, 15.0, text_2()), messages::desktop_palette_new_project_task(name), None),
            Entry::PinTimeline(_, name) => (icon(&icons::PIN, 15.0, text_2()), messages::desktop_palette_project_timeline(name), None),
            Entry::PinTasks(_, name) => (icon(&icons::ALL, 15.0, text_2()), messages::desktop_palette_project_tasks(name), None),
            Entry::Due(_, date, label) => (icon(&icons::CALENDAR, 15.0, text_2()), messages::desktop_palette_set_due_to(label), Some(date.clone())),
            Entry::AssignTo(_, handle, name) => (icon(&icons::TEAM, 15.0, text_2()), messages::desktop_palette_assign_to(name), Some(format!("@{handle}"))),
            Entry::History(from, to, label) => (
                icon(&icons::HISTORY, 15.0, text_2()),
                messages::desktop_palette_history_for(label),
                Some(if from == to { from.clone() } else { format!("{from} – {to}") }),
            ),
            Entry::Idea(num, title, stage) => (
                icon(&icons::BULB, 15.0, text_2()),
                title.clone(),
                Some(format!("I-{num} · {}", crate::api::ideas::stage_label(stage))),
            ),
        };
        // Keys come from the shortcut table, as on the web; a record's own hint wins.
        let meta = meta.or_else(|| entry_shortcut(entry).map(crate::keys::hint));
        let selected = index == palette.selected;
        let mut item = row()
            .key(format!("palette-{index}"))
            .role("option")
            .label(&title)
            .a11y_selected(selected)
            .w_full()
            .h(38.0)
            .px(12.0)
            .gap(12.0)
            .center_y()
            .radius(12.0)
            .hover_fill(fill_1())
            .on_press_tx(move |s: &mut State, tx| run_palette(s, index, tx))
            .child(el().w(18.0).center().child(glyph))
            .child(label(title, BODY, text_1()).grow(1.0).min_w(0.0).truncate())
            .children(meta.map(|m| label(m, MONO, text_3())));
        if selected {
            item = lit(item.fill(contrast().alpha(0.06)));
        }
        list = list.child(item);
    }
    if entries.is_empty() {
        list = list.child(label(messages::desktop_palette_no_results(), BODY, text_3()).padding(14.0));
    }
    let sheet = rise(
        theme::overlay_sheet(
            col()
                .key("palette")
                .role("dialog")
                .label(messages::desktop_palette_search())
                .w((width - 24.0).clamp(0.0, 640.0))
                .padding(10.0)
                .gap(8.0)
                .radius(22.0),
        )
        .child(
            row()
                .w_full()
                .h(48.0)
                .px(12.0)
                .gap(10.0)
                .center_y()
                .child(icon(&icons::SEARCH, 18.0, text_2()))
                .child(
                    rune::text_input(&palette.query, LEDE)
                        .key("palette-input")
                        .label(messages::desktop_palette_search())
                        .single_line()
                        .grow(1.0)
                        .color(text_1())
                        .placeholder(messages::desktop_palette_search_prompt(), text_3())
                        .on_edit(|s: &mut State| &mut s.palette.as_mut().unwrap().query),
                )
                .child(keycap(messages::desktop_shortcuts_escape())),
        )
        .child(el().w_full().h(1.0).fill(line()))
        .child(list),
        look,
        -16.0,
    );
    dismissible_scrim("palette-overlay", State::dismiss_palette).child(
        col()
            .pin(Some(0.0), Some(86.0), Some(0.0), None)
            .items_center()
            .child(sheet),
    )
}

/// The choices of a picker as caption and value. `None` means "nobody" or "no value".
pub fn due_options() -> Vec<(String, Option<String>)> {
    let today = today_date();
    let weekday = today.weekday().num_days_from_monday();
    let monday = today + chrono::Days::new(u64::from(7 - weekday));
    let until_friday = (11 - weekday) % 7;
    let friday = today + chrono::Days::new(u64::from(if until_friday == 0 { 7 } else { until_friday }));
    [
        (messages::nav_today(), Some(today)),
        (messages::dates_tomorrow(), Some(today + chrono::Days::new(1))),
        (messages::desktop_palette_friday(), Some(friday)),
        (messages::desktop_palette_next_monday(), Some(monday)),
        (messages::desktop_palette_in_two_weeks(), Some(today + chrono::Days::new(14))),
        (messages::desktop_palette_no_date(), None),
    ]
    .into_iter()
    .map(|(caption, date)| (caption.into(), date.map(|date| date.to_string())))
    .collect()
}

pub fn pick_options(state: &State, pick: &Pick) -> Vec<(String, Option<String>)> {
    let (pick, targets) = match pick {
        Pick::Selection(inner, ids) => (inner.as_ref(), Some(ids)),
        single => (single, None),
    };
    let data = state.model.data.as_ref();
    let agent_refusal = match (pick, targets) {
        (Pick::Assign(task), None) => task.agent_refusal(),
        (Pick::Assign(_), Some(ids)) => {
            let rows = state.selection_rows();
            let members = rows.into_iter().filter(|t| ids.contains(&t.num));
            if members.clone().all(|t| t.agent_refusal().is_some()) {
                members.filter_map(|task| task.agent_refusal()).next()
            } else { None }
        }
        _ => None,
    };
    let people = |none: &str| {
        let mut list = vec![(none.to_string(), None)];
        if let Some(d) = data {
            list.extend(
                d.actors
                    .iter()
                    .filter(|a| a.disabled_at.is_none())
                    .map(|a| (a.display().to_string(), Some(a.handle.clone()))),
            );
        }
        list
    };
    let projects = |none: &str| {
        let mut list = vec![(none.to_string(), None)];
        if let Some(d) = data {
            list.extend(d.projects.iter().map(|p| {
                let name = match p.parent_id.as_ref().and_then(|id| d.projects.iter().find(|q| &q.id == id)) {
                    Some(parent) => format!("{} · {}", parent.name, p.name),
                    None => p.name.clone(),
                };
                (name, Some(p.slug.clone()))
            }));
        }
        list
    };
    let weights = |none: Option<&str>| {
        none.map(|n| (n.to_string(), None))
            .into_iter()
            .chain([(messages::labels_weight_easy(), "easy"), (messages::labels_weight_hard(), "hard"), (messages::labels_weight_big(), "big")].map(|(c, v)| (c.to_string(), Some(v.to_string()))))
            .collect::<Vec<_>>()
    };
    let priorities = |none: Option<&str>| {
        none.map(|n| (n.to_string(), None))
            .into_iter()
            .chain([(messages::labels_priority_high(), "high"), (messages::labels_priority_mid(), "mid"), (messages::labels_priority_low(), "low")].map(|(c, v)| (c.to_string(), Some(v.to_string()))))
            .collect::<Vec<_>>()
    };
    match pick {
        Pick::Pass(_) => people(messages::desktop_palette_unassigned_pinboard())
            .into_iter()
            .filter(|(_, h)| h.as_deref() != data.map(|d| d.me.handle.as_str()))
            .collect(),
        Pick::Selection(..) => unreachable!(),
        Pick::Assign(_) if agent_refusal.is_some() => {
            let mut list = people(messages::capture_nobody());
            for (caption, value) in &mut list {
                if value.as_deref().and_then(|handle| data.and_then(|data| data.actor(None, Some(handle))))
                    .is_some_and(|actor| actor.agent()) {
                    *caption = format!("{caption} · {}", agent_refusal.unwrap());
                    *value = Some("__disabled".into());
                }
            }
            list
        }
        Pick::Assign(_) => people(messages::capture_nobody()),
        Pick::FilterPerson => {
            let mut list = people(messages::nav_all());
            list.insert(1, (messages::desktop_palette_nobody().into(), Some("__none".into())));
            list
        }
        Pick::Project(_) => projects(messages::capture_no_project()),
        Pick::FilterProject => projects(messages::desktop_palette_all_projects()),
        Pick::FilterStatus => vec![
            (messages::desktop_palette_open_tasks().into(), None), (messages::desktop_palette_all_statuses().into(), Some("all".into())),
            (messages::labels_status_todo().into(), Some("todo".into())), (messages::labels_status_doing().into(), Some("doing".into())),
            (messages::labels_status_backlog().into(), Some("backlog".into())), (messages::desktop_palette_approval().into(), Some("review".into())),
            (messages::labels_status_draft().into(), Some("draft".into())), (messages::labels_status_done().into(), Some("done".into())),
        ],
        Pick::FilterTier => vec![
            (messages::desktop_palette_all_tiers().into(), None), (messages::labels_tier_company().into(), Some("firma".into())),
            (messages::labels_side_product().into(), Some("produkt".into())), (messages::labels_tier_consulting().into(), Some("beratung".into())),
        ],
        Pick::Weight(_) => weights(None),
        Pick::FilterWeight => weights(Some(messages::nav_all())),
        Pick::Priority(_) => priorities(None),
        Pick::FilterPriority => priorities(Some(messages::nav_all())),
        Pick::Plan(_) => crate::plan::options(),
        Pick::Due(_) => {
            let mut dates = due_options();
            dates.push((messages::desktop_palette_enter_date().into(), Some("__custom".into())));
            dates
        }
        Pick::PanelSide(_) => crate::composer::options(state, crate::composer::Field::Side),
        Pick::PanelAuthor => people(messages::nav_all()),
        Pick::TranscriptProject => projects(messages::desktop_palette_no_project()),
        Pick::ComposerField(field) => crate::composer::options(state, *field),
        Pick::FilterTag => {
            let mut tags: Vec<String> = data
                .map(|d| d.tasks.iter().flat_map(|t| t.tags.iter().flatten().cloned()).collect())
                .unwrap_or_default();
            tags.sort();
            tags.dedup();
            std::iter::once((messages::nav_all().to_string(), None))
                .chain(tags.into_iter().map(|t| (format!("#{t}"), Some(t))))
                .collect()
        }
    }
}

pub fn picker(state: &State, picker: &Picker, look: Look) -> El {
    let pick = match &picker.pick { Pick::Selection(inner, _) => inner.as_ref(), single => single };
    let title = match pick {
        Pick::Selection(..) => unreachable!(),
        Pick::Pass(_) => messages::desktop_palette_hand_over_to(),
        Pick::Assign(_) => messages::desktop_palette_assign_prompt(),
        Pick::Project(_) => messages::labels_field_project(),
        Pick::Priority(_) => messages::desktop_palette_priority(),
        Pick::Weight(_) => messages::labels_field_weight(),
        Pick::Due(_) => messages::labels_field_due(),
        Pick::Plan(_) => messages::desktop_palette_plan_for(),
        Pick::FilterPerson => messages::desktop_palette_filter_person(),
        Pick::FilterProject => messages::desktop_palette_filter_project(),
        Pick::FilterWeight => messages::desktop_palette_filter_weight(),
        Pick::FilterPriority => messages::desktop_palette_filter_priority(),
        Pick::FilterTag => messages::desktop_palette_filter_day(),
        Pick::TranscriptProject => messages::labels_field_project(),
        Pick::ComposerField(field) => field.label(),
        Pick::PanelSide(_) => messages::labels_field_side(),
        Pick::PanelAuthor => messages::desktop_palette_filter_comments(),
        Pick::FilterStatus => messages::desktop_palette_filter_status(),
        Pick::FilterTier => messages::desktop_palette_filter_tier(),
    };
    let data = state.model.data.as_ref();
    let people = matches!(pick, Pick::Pass(_) | Pick::Assign(_) | Pick::FilterPerson | Pick::PanelAuthor | Pick::ComposerField(crate::composer::Field::Person));
    let mut list = col()
        .key("picker-options")
        .role("listbox")
        .w_full()
        .max_h(420.0)
        .gap(2.0)
        .scroll(ScrollSpec { stick_bottom: false });
    for (index, (caption, value)) in pick_options(state, &picker.pick).into_iter().enumerate() {
        let selected = index == picker.selected;
        let lead: El = if people {
            avatar(value.as_deref().and_then(|h| data.and_then(|d| d.actor(None, Some(h)))), 24.0)
        } else {
            keycap(&(index + 1).to_string())
        };
        let mut item = row()
            .key(format!("pick-{index}"))
            .role("option")
            .label(&caption)
            .a11y_selected(selected)
            .w_full()
            .h(40.0)
            .px(10.0)
            .gap(12.0)
            .center_y()
            .radius(12.0)
            .hover_fill(fill_1())
            .on_press_tx(move |s: &mut State, tx| s.pick(index, tx))
            .child(lead)
            .child(label(caption, BODY, text_1()).grow(1.0).truncate());
        if selected {
            item = lit(item.fill(contrast().alpha(0.06)));
        }
        list = list.child(item);
    }
    let sheet = rise(
        theme::overlay_sheet(
            col()
                .key("picker")
                .role("dialog")
                .label(title)
                .w(380.0)
                .padding(12.0)
                .gap(6.0)
                .radius(22.0),
        )
        .child(label(title, TITLE, text_1()).padding(8.0))
        .child(list),
        look,
        14.0,
    );
    dismissible_scrim("picker-overlay", |s, _| { s.picker = None; }).child(layer().center().child(sheet))
}
