use super::*;
use crate::{
    Submitted,
    i18n::messages,
    api::{
        Edit,
        agents::valid_handle,
        profile::ProfileEdit,
    },
    preferences::{Preferences, Sound},
    theme::Appearance,
};
use rune_notify::{Notification, Permission};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver};

#[derive(Default)]
pub struct Settings {
    pub(crate) id: crate::DraftId,
    name: TextEdit,
    handle: TextEdit,
    error: Option<String>,
    device_error: Option<String>,
    pub(super) choose_areas: bool,
}

pub enum NotificationReply {
    Permission(Permission),
    Test(bool),
}

impl Settings {
    pub fn failed(&mut self, error: String) {
        self.error = Some(error);
    }
}

impl State {
    pub fn settings_dirty(&self) -> bool {
        self.settings.as_ref().zip(self.model.data.as_ref()).is_some_and(|(form, data)| {
            form.name.text != data.me.name || form.handle.text != data.me.handle
        })
    }

    pub fn open_settings(&mut self, tx: &mut Tx) {
        let Some(data) = self.model.data.as_ref() else {
            return;
        };
        let mut settings = Settings::default();
        settings.name.text.clone_from(&data.me.name);
        settings.handle.text.clone_from(&data.me.handle);
        self.close_overlays(tx);
        self.settings = Some(settings);
        self.refresh_notification_permission(false);
        tx.focus("settings-name", true);
    }

    pub fn close_settings(&mut self, tx: &mut Tx) {
        if self.settings.take().is_some_and(|settings| settings.choose_areas) {
            super::areas::remember_setup(self);
        }
        tx.focus("settings-open", true);
    }

    fn save_profile(&mut self, tx: &mut Tx) {
        let Some((settings, me)) = self
            .settings
            .as_mut()
            .zip(self.model.data.as_ref().map(|d| &d.me))
        else {
            return;
        };
        let handle = settings.handle.text.trim();
        let name = settings.name.text.trim();
        let edit = ProfileEdit {
            handle: me.handle.clone(),
            new_handle: (handle != me.handle).then(|| handle.to_owned()),
            name: (name != me.name).then(|| name.to_owned()),
        };
        if edit.name.is_none() && edit.new_handle.is_none() {
            return;
        }
        if !valid_handle(handle) {
            settings.failed(messages::desktop_agents_api_handle_rule().into());
            return;
        }
        settings.error = None;
        let id = settings.id;
        self.submit(Edit::Profile(edit), Submitted::Profile(id), tx);
    }

    fn choose_language(&mut self, language: Option<&'static str>, workspace: bool, tx: &mut Tx) {
        let Some(settings) = &mut self.settings else { return };
        settings.error = None;
        let id = settings.id;
        self.submit(Edit::Language(language, workspace), Submitted::Language(id), tx);
    }

    fn update_prefs(&mut self, next: Preferences) -> bool {
        if self.mock.is_none() && next.save().is_err() {
            if let Some(settings) = &mut self.settings {
                settings.device_error =
                    Some(messages::desktop_settings_save_failed().into());
            }
            return false;
        }
        self.preferences = next;
        self.sound_engine.sync_gate(next.sounds, self.focused);
        self.notifications_enabled
            .store(next.notifications, Ordering::Relaxed);
        if let Some(settings) = &mut self.settings {
            settings.device_error = None;
        }
        true
    }

    pub fn play_feedback(&mut self, sound: Sound) -> bool {
        self.sound_engine.play(
            sound,
            self.preferences.sounds,
            self.focused,
            self.mock.is_some(),
        )
    }

    pub fn play_user_sound(&mut self, sound: Sound) -> bool {
        self.sound_engine.note_interaction();
        self.play_feedback(sound)
    }

    fn notification_job(
        &mut self,
        start: impl FnOnce(Box<dyn FnOnce(NotificationReply) + Send>) + Send + 'static,
    ) {
        let Some(waker) = self.waker.clone() else {
            return;
        };
        let (sender, receiver) = mpsc::channel();
        self.notification_job = Some(receiver);
        let _ = rune::task::spawn("zack-notification-settings", move || {
            start(Box::new(move |reply| {
                let _ = sender.send(reply);
                waker();
            }));
        });
    }

    fn refresh_notification_permission(&mut self, request: bool) {
        if self.mock.is_some() {
            self.notification_permission = Some(Permission::Allowed);
            return;
        }
        self.notification_job(move |reply| {
            let callback = |permission| reply(NotificationReply::Permission(permission));
            if request {
                rune_notify::request_permission(callback);
            } else {
                rune_notify::permission(callback);
            }
        });
    }

    fn test_notification(&mut self, _: &mut Tx) {
        if self.mock.is_some() {
            self.notice(messages::desktop_settings_test_sent(), false);
            return;
        }
        let Some(session) = self.config.as_ref().map(|config| config.id.clone()) else { return; };
        self.notification_job(move |reply| {
            let success = rune_notify::post(
                &Notification::new("zack-desktop-test", "Zack")
                    .body(messages::desktop_settings_test_notification())
                    .info("session", session)
                    .info("target", "zack://einstellungen"),
            );
            reply(NotificationReply::Test(success));
        });
    }

    pub fn poll_notification_settings(&mut self, _: &mut Tx) -> bool {
        let Some(reply) = self
            .notification_job
            .as_ref()
            .and_then(|job: &Receiver<_>| job.try_recv().ok())
        else {
            return false;
        };
        self.notification_job = None;
        match reply {
            NotificationReply::Permission(permission) => {
                self.notification_permission = Some(permission)
            }
            NotificationReply::Test(true) => self.notice(messages::desktop_settings_test_sent(), false),
            NotificationReply::Test(false) => {
                if let Some(settings) = &mut self.settings {
                    settings.device_error =
                        Some(messages::desktop_settings_send_test_failed().into());
                }
            }
        }
        true
    }
}

pub(super) fn toggle(
    key: &str,
    name: &str,
    hint: &str,
    on: bool,
    action: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    toggle_raw(key, name, hint, on, move |state, tx| {
        state.play_user_sound(Sound::Toggle);
        action(state, tx);
    })
}

fn toggle_raw(
    key: &str,
    name: &str,
    hint: &str,
    on: bool,
    action: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("switch")
        .label(name)
        .checked(on)
        .focusable(true)
        .press_on_return()
        .focus_ring(2.0, 3.0, strom().alpha(0.8))
        .on_press_tx(action)
        .w_full()
        .min_h(44.0)
        .center_y()
        .gap(10.0)
        .radius(10.0)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(label(name, STRONG, text_1()).wrap())
                .child(label(hint, META, text_2()).wrap()),
        )
        .child(
            (if on {
                row().justify_end()
            } else {
                row().justify_start()
            })
            .size(43.0, 25.0)
            .px(3.0)
            .center_y()
            .radius(999.0)
            .fill(if on { strom().alpha(0.55) } else { fill_2() })
            .border(1.0, if on { strom() } else { line_strong() })
            .child(el().size(19.0, 19.0).radius(999.0).fill(if theme::plain() { Color::WHITE } else { text_1() })),
        )
}

/// "Darstellung": Glut im Glas or one of the plain looks, for this device (the web's
/// `settings/look.ts`). It applies at once; the window's own controls follow light or dark.
fn look_choices(state: &State) -> El {
    Appearance::ALL.into_iter().fold(row().gap(6.0).wrap(), |controls, look| {
        let active = state.preferences.look == look;
        let caption = match look {
            Appearance::Glut => messages::settings_look_glut(),
            Appearance::Dark => messages::settings_look_dark(),
            Appearance::Light => messages::settings_look_light(),
        };
        let button = ghost_frame(&format!("settings-look-{}", look.name()), caption, move |s, tx| {
            if s.preferences.look == look {
                return;
            }
            let next = Preferences { look, ..s.preferences };
            if s.update_prefs(next) {
                theme::set_appearance(look);
                tx.set_color_scheme(look.color_scheme());
                s.play_user_sound(Sound::Toggle);
            }
        })
        .checked(active);
        let button = if active {
            button
                .fill(strom().alpha(0.27))
                .hover_fill(strom().alpha(0.27))
                .border(1.0, strom().alpha(0.75))
                .hover_border(strom().alpha(0.75))
                .child(icon(&icons::CHECK, 14.0, text_1()))
        } else {
            button
        };
        controls.child(button.child(label(caption, META_STRONG, text_1())))
    })
}

fn language_choices(state: &State, selected: Option<&str>, workspace: bool) -> El {
    let choices = [
        (Some("en"), messages::settings_english()),
        (Some("de"), messages::settings_german()),
        if workspace {
            (Some("auto"), messages::settings_language_auto())
        } else {
            (None, messages::settings_language_follow())
        },
    ];
    let group = if workspace { "workspace-language" } else { "language" };
    choices.into_iter().fold(row().gap(6.0), |controls, (code, caption)| {
        let active = selected == code;
        let button = ghost_frame(
            &format!("settings-{group}-{}", code.unwrap_or("default")),
            caption,
            move |state, tx| {
                if !active {
                    state.choose_language(code, workspace, tx);
                }
            },
        )
        .checked(active)
        .disabled(state.pending.is_some());
        let button = if active {
            button
                .fill(strom().alpha(0.27))
                .hover_fill(strom().alpha(0.27))
                .border(1.0, strom().alpha(0.75))
                .hover_border(strom().alpha(0.75))
                .child(icon(&icons::CHECK, 14.0, text_1()))
        } else {
            button
        };
        controls.child(button.child(label(caption, META_STRONG, text_1())))
    })
}

/// What a scrolling dialog keeps around its fields so their focus rings are not cut.
pub(super) const FOCUS_ROOM: f32 = 5.0;

pub fn view(state: &State, settings: &Settings, look: Look, height: f32) -> El {
    let me = &state.model.data.as_ref().unwrap().me;
    let dirty = me.name != settings.name.text.trim() || me.handle != settings.handle.text.trim();
    let perms = match state.notification_permission {
        Some(Permission::Allowed) => messages::desktop_settings_system_allowed(),
        Some(Permission::Provisional) => messages::desktop_settings_system_quiet(),
        Some(Permission::Denied) => messages::desktop_settings_system_disabled(),
        Some(Permission::NotDetermined) => messages::desktop_settings_system_not_determined(),
        Some(_) => messages::desktop_settings_system_unavailable(),
        None => messages::desktop_settings_system_checking(),
    };
    let can_test = state.preferences.notifications
        && state
            .notification_permission
            .is_some_and(Permission::is_allowed)
        && state.notification_job.is_none();

    let mut notification_buttons = row().gap(8.0);
    if state.notification_permission == Some(Permission::NotDetermined)
        && state.preferences.notifications
    {
        notification_buttons = notification_buttons.child(ghost(
            "notification-permission",
            messages::desktop_settings_allow(),
            None,
            |s, _| s.refresh_notification_permission(true),
        ));
    }
    notification_buttons = notification_buttons.child(
        ghost(
            "notification-test",
            messages::settings_send_test(),
            None,
            State::test_notification,
        )
        .disabled(!can_test),
    );

    let content = col()
        .key("settings-content")
        .w_full()
        .min_h(0.0)
        .max_h((height - 150.0).max(0.0))
        .shrink()
        .gap(16.0)
        // Room for a field's focus ring (2 pt out, 2 pt wide) inside the scroll's clip.
        .padding(FOCUS_ROOM)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .scroll_edge_fade(32.0)
        .children(super::update::notice(state))
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(label(messages::settings_name(), META_STRONG, text_2()))
                .child(
                    input(&settings.name, "settings-name", messages::settings_name(), "")
                        .max_len(crate::text_limits::DISPLAY_NAME)
                        .on_edit(|s: &mut State| &mut s.settings.as_mut().unwrap().name)
                        .on_submit(State::save_profile),
                )
                .child(label(messages::settings_handle(), META_STRONG, text_2()))
                .child(
                    input(&settings.handle, "settings-handle", messages::settings_handle(), "")
                        .on_edit(|s: &mut State| &mut s.settings.as_mut().unwrap().handle)
                        .on_input_change(|s: &mut State, _| {
                            if let Some(settings) = &mut s.settings {
                                settings.handle.text = settings
                                    .handle
                                    .text
                                    .to_lowercase()
                                    .chars()
                                    .filter(|c| !c.is_whitespace())
                                    .collect();
                            }
                        })
                        .on_submit(State::save_profile),
                )
                .child(
                    label(
                        messages::desktop_settings_handle_hint(),
                        META,
                        text_3(),
                    )
                    .wrap(),
                )
                .children(
                    settings
                        .error
                        .as_ref()
                        .map(|error| label(error, META, glut()).wrap().role("status")),
                )
                .child(
                    row().w_full().justify_end().child(
                        primary(
                            state,
                            "settings-save",
                            if state.pending.is_some() {
                                messages::settings_saving()
                            } else {
                                messages::settings_save()
                            },
                            112.0,
                            State::save_profile,
                        )
                        .disabled(!dirty || state.pending.is_some())
                        .opacity(if dirty && state.pending.is_none() {
                            1.0
                        } else {
                            0.55
                        }),
                    ),
                ),
        )
        .child(
            col().w_full().gap(6.0)
                .child(label(messages::settings_language(), EYEBROW, text_2()))
                .child(label(messages::settings_language_hint(), META, text_3()).wrap())
                .child(language_choices(state, me.language.as_deref(), false))
                .children((me.role == "owner").then(|| col().w_full().gap(6.0)
                    .child(label(messages::settings_workspace_language(), META_STRONG, text_2()))
                    .child(language_choices(state, me.workspace_language.as_deref().or(Some("en")), true))
                    .child(label(messages::settings_workspace_language_hint(), META, text_3()).wrap()))),
        )
        .children(state.model.data.as_ref().filter(|data| data.me.role == "owner" && !data.areas.is_empty())
            .map(|data| col().w_full().gap(4.0)
                .child(label(messages::settings_areas(), EYEBROW, text_2()))
                .child(super::areas::view(state, data, true))))
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(label(messages::settings_this_device(), EYEBROW, text_2()))
                .child(label(messages::settings_look(), META_STRONG, text_2()).pt(4.0))
                .child(look_choices(state))
                .child(label(messages::settings_look_hint(), META, text_3()).wrap().pb(4.0))
                .child(toggle_raw(
                    "ui-sounds",
                    messages::sounds_interface(),
                    messages::sounds_interface_hint(),
                    state.preferences.sounds,
                    |s, _| {
                        let next = Preferences {
                            sounds: !s.preferences.sounds,
                            ..s.preferences
                        };
                        if s.update_prefs(next) && next.sounds {
                            s.play_user_sound(Sound::Toggle);
                        }
                    },
                )),
        )
        .child(
            col()
                .w_full()
                .gap(5.0)
                .child(label(messages::settings_notifications(), EYEBROW, text_2()))
                .child(toggle(
                    "notifications-enabled",
                    messages::desktop_settings_device_notifications(),
                    perms,
                    state.preferences.notifications,
                    |s, _| {
                        let next = Preferences {
                            notifications: !s.preferences.notifications,
                            ..s.preferences
                        };
                        if s.update_prefs(next) && next.notifications {
                            s.refresh_notification_permission(true);
                        }
                    },
                ))
                .child(notification_buttons),
        )
        .children(
            settings
                .device_error
                .as_ref()
                .map(|e| label(e, META, glut()).wrap().role("status")),
        )
        // The workspace's own setup, for its owners; Meetings only while the area is on.
        .children((state.model.data.as_ref().is_some_and(|d| d.me.role == "owner") && state.area_on("meetings")).then(|| {
            col().w_full().gap(4.0)
                .child(label(messages::settings_workspace(), EYEBROW, text_2()))
                .child(row().key("settings-meetings").role("button").label(messages::settings_meetings()).focusable(true).press_on_return()
                    .w_full().min_h(48.0).gap(12.0).center_y().radius(10.0).hover_fill(fill_1())
                    .on_press_tx(|s: &mut State, tx| {
                        s.settings = None;
                        s.show(Screen::Meetings, tx);
                    })
                    .child(col().grow(1.0).min_w(0.0)
                        .child(label(messages::settings_meetings(), STRONG, text_1()))
                        .child(label(messages::desktop_settings_meetings_hint(), META, text_2()).wrap()))
                    .child(icon(&icons::CHEVRON, 14.0, text_2())))
        }))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .pt(10.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], line())
                .child(
                    label(messages::desktop_settings_signed_in_as(&me.handle), META, text_2())
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(
                    ghost(
                        "settings-sign-out",
                        messages::settings_sign_out(),
                        Some(&icons::LOGOUT),
                        |s, tx| {
                            s.settings = None;
                            s.sign_out(tx);
                        },
                    )
                    .disabled(state.auth_busy()),
                ),
        )
        .child(super::update::version_line(state));

    let (title, content) = if settings.choose_areas {
        let data = state.model.data.as_ref().unwrap();
        (messages::desktop_settings_choose_areas(), col()
            .min_h(0.0)
            .max_h((height - 150.0).max(0.0))
            .shrink()
            .gap(10.0)
            .padding(FOCUS_ROOM)
            .scroll(rune::ScrollSpec { stick_bottom: false })
            .scroll_edge_fade(32.0)
            .child(super::areas::view(state, data, false))
            .child(row().w_full().justify_end().gap(8.0)
                .child(primary(state, "areas-done", messages::settings_areas_done(), 90.0, State::close_settings))))
    } else {
        (messages::settings_title(), content)
    };
    let dialog = theme::overlay_sheet(
        col()
            .key("settings")
            .role("dialog")
            .label(title)
            .w_full()
            .max_w(460.0)
            .min_h(0.0)
            .shrink()
            .py(20.0)
            .px(20.0 - FOCUS_ROOM)
            .gap(12.0)
            .radius(24.0),
    )
    .child(
        row()
            .w_full()
            .px(FOCUS_ROOM)
            .center_y()
            .child(label(title, PANEL, text_1()).grow(1.0))
            .child(round(
                "settings-close",
                messages::common_close(),
                &icons::CLOSE,
                State::close_settings,
            )),
    )
    .child(content);
    super::sheets::dismissible_scrim("settings-overlay", |s: &mut State, tx| {
            if s.settings_dirty() { tx.blur(); } else { s.close_settings(tx); }
        }).child(
        col()
            .pin(Some(0.0), Some(36.0), Some(0.0), Some(18.0))
            .padding(12.0)
            .center()
            .child(super::sheets::rise(dialog, look, 16.0)),
    )
}
