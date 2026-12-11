use crate::i18n::messages;
use super::*;
use crate::{Submitted, api::Edit};

pub(super) fn area_copy(area: &crate::api::AreaSetting) -> (&str, &str, &str) {
    match area.id.as_str() {
        "time" => (messages::areas_time_name(), messages::areas_time_description(), messages::areas_time_hides()),
        "ideas" => (messages::areas_ideas_name(), messages::areas_ideas_description(), messages::areas_ideas_hides()),
        "asse" => (messages::areas_asse_name(), messages::areas_asse_description(), messages::areas_asse_hides()),
        "wiki" => (messages::areas_wiki_name(), messages::areas_wiki_description(), messages::areas_wiki_hides()),
        "runner" => (messages::areas_runner_name(), messages::areas_runner_description(), messages::areas_runner_hides()),
        "slack" => (messages::areas_slack_name(), messages::areas_slack_description(), messages::areas_slack_hides()),
        "privat" => (messages::areas_privat_name(), messages::areas_privat_description(), messages::areas_privat_hides()),
        "meetings" => (messages::areas_meetings_name(), messages::areas_meetings_description(), messages::areas_meetings_hides()),
        "hub" => (messages::areas_hub_name(), messages::areas_hub_description(), messages::areas_hub_hides()),
        "keys" => (messages::areas_keys_name(), messages::areas_keys_description(), messages::areas_keys_hides()),
        "profile" => (messages::areas_profile_name(), messages::areas_profile_description(), messages::areas_profile_hides()),
        _ => (&area.name, &area.description, &area.hides),
    }
}

pub fn view(state: &State, data: &crate::Snapshot, show_title: bool) -> El {
    let owner = data.me.kind == "human" && data.me.role == "owner";
    let mut section = col()
        .key("workspace-areas")
        .w_full()
        .gap(4.0)
        .child(label(
            if owner {
                messages::settings_areas_owner()
            } else {
                messages::desktop_settings_area_owner_only()
            },
            META,
            text_2(),
        ).wrap());
    for area in &data.areas {
        let id = area.id.clone();
        let (name, description, hides) = area_copy(area);
        let name = name.to_owned();
        let enabled = !area.enabled;
        let description = if show_title && !area.enabled {
            format!("{description}\n{hides}")
        } else {
            description.to_owned()
        };
        let notice_name = name.clone();
        section = section.child(super::settings::toggle(
            &format!("area-{id}"),
            &name,
            &description,
            area.enabled,
            move |state, tx| {
                state.submit(Edit::Area(id.clone(), notice_name.clone(), enabled), Submitted::None, tx);
            },
        ).disabled(!owner || state.pending.is_some()));
    }
    section
}

fn setup_path(state: &State) -> Option<std::path::PathBuf> {
    let owner = &state.model.data.as_ref()?.me;
    if owner.id.is_empty() || !owner.id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-') {
        return None;
    }
    Some(crate::config::dir().ok()?.join(format!("areas-{}.seen", owner.id)))
}

pub fn remember_setup(state: &State) {
    if let Some(path) = setup_path(state) {
        let _ = std::fs::write(path, []);
    }
}

pub fn setup_link(state: &State) -> Option<El> {
    let data = state.model.data.as_ref()?;
    if data.me.role != "owner" || data.areas.is_empty() || !data.tasks.is_empty()
        || !data.done.is_empty() || !data.projects.is_empty()
        || setup_path(state).is_none_or(|path| path.exists())
    {
        return None;
    }
    Some(ghost("area-setup", messages::desktop_settings_customise_areas(), None, |state, tx| {
        state.open_settings(tx);
        if let Some(settings) = &mut state.settings {
            settings.choose_areas = true;
        }
        tx.focus("area-time", true);
    }))
}
