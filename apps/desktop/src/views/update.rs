use crate::i18n::messages;
use super::*;
use crate::update::Status;

/// "0.5.0 · abc1234", the web's build label: the product version and the commit this build
/// was made from, or just the number when there is no commit.
pub fn build_label() -> String {
    let version = env!("CARGO_PKG_VERSION");
    match option_env!("ZACK_DESKTOP_COMMIT").and_then(|sha| sha.get(..7)) {
        Some(sha) => format!("{version} · {}", sha.to_lowercase()),
        None => version.to_string(),
    }
}

/// A quiet line with the version of this build; a click copies it. It is what a person quotes
/// when they report a problem: the build, the updater's release number when this is a
/// packaged build, and an update that is waiting.
pub fn version_line(state: &State) -> El {
    let version = if state.mock.is_some() { crate::mock::MOCK_VERSION.into() } else { build_label() };
    let mut text = format!("Zack {version}");
    if let Some(release) = option_env!("ZACK_DESKTOP_VERSION").filter(|_| state.mock.is_none()) {
        text.push_str(&messages::desktop_update_desktop_version_suffix(release));
    }
    if let Some(next) = &state.update.version {
        text.push_str(&messages::desktop_update_update_waiting_suffix(next));
    }
    let copy = text.clone();
    row()
        .key("settings-version")
        .role("button")
        .label(&text)
        .help(messages::settings_version_copy())
        .focusable(true)
        .press_on_return()
        .self_center()
        .px(8.0)
        .py(4.0)
        .radius(8.0)
        .hover_fill(fill_1())
        .focus_ring(2.0, 2.0, strom().alpha(0.7))
        .on_press_tx(move |_: &mut State, tx: &mut Tx| {
            tx.copy_then(copy.clone(), |s: &mut State, result, _| {
                if result.is_ok() {
                    s.play_user_sound(crate::preferences::Sound::Copy);
                    s.notice(messages::settings_version_copied(), false);
                } else {
                    s.play_user_sound(crate::preferences::Sound::Error);
                    s.error = Some(messages::desktop_app_clipboard_failed().into());
                }
            });
        })
        .child(label(&text, META, text_3()))
}

pub fn notice(state: &State) -> Option<El> {
    let update = &state.update;
    let mut group = overlay_sheet(col().key("desktop-update").gap(6.0).padding(10.0).radius(14.0));
    if update.version.is_some() {
        let caption = messages::desktop_update_available();
        group = match update.status {
            Status::Ready => group.child(
                ghost("update-restart", caption, None, State::restart_for_update)
                    .help(messages::desktop_update_install_and_restart()),
            ),
            Status::Manual => group.child(
                ghost("update-download", caption, None, State::download_page)
                    .help(messages::desktop_update_open_installer()),
            ),
            Status::Preparing => group
                .child(label(caption, META_STRONG, text_1()))
                .child(label(messages::desktop_update_downloading(), META, text_3()).role("status")),
            Status::Restarting => {
                group.child(label(messages::desktop_update_updating(), META, text_1()).role("status"))
            }
            Status::Idle => group,
        };
    }
    if let Some(error) = update.error {
        group = group
            .child(label(error, META, glut()).wrap().role("status"))
            .child(ghost(
                "update-fallback",
                messages::desktop_update_download_page(),
                None,
                State::download_page,
            ));
    }
    (update.status != Status::Idle || update.error.is_some()).then_some(group)
}
