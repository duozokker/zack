use super::*;
use crate::i18n::messages;
use crate::{
    Submitted,
    api::{Actor, Edit, HistoryEvent, Loaded, Page, Result, agents::*},
};
use std::collections::BTreeMap;
use std::time::Duration;

const ARM_WAKE: rune::WakeKey = rune::WakeKey::new(31);
pub(super) const COPY_WAKE: rune::WakeKey = rune::WakeKey::new(32);
const SECRET_WAKE: rune::WakeKey = rune::WakeKey::new(35);

pub enum Action {
    Create,
    Token(Option<String>),
    Revoke {
        id: String,
        name: String,
        current: bool,
    },
    /// `connection.decide` from the approval sheet.
    Decide,
    /// A change on the page: say so (if anything) and reload what it touched.
    Saved {
        notice: Option<String>,
        reload: Vec<AgentsPage>,
    },
    Invited(String),
    Policy(Option<String>, bool),
}

enum Form {
    Create {
        name: TextEdit,
        handle: TextEdit,
        customized: bool,
        initial_handle: String,
    },
    Token {
        actor: Option<String>,
        name: TextEdit,
    },
    Secret {
        actor: Option<String>,
        text: TextEdit,
        revealed: bool,
    },
}

struct PolicyForm {
    agent: String,
    description: TextEdit,
    tags: TextEdit,
    allowed: TextEdit,
}

impl PolicyForm {
    fn new(agent: &Actor) -> Self {
        let profile = agent.capability_profile.clone().unwrap_or_default();
        Self {
            agent: agent.handle.clone(),
            description: TextEdit::new(profile.description),
            tags: TextEdit::new(profile.tags.join(" ")),
            allowed: TextEdit::new(profile.allowed.join(" ")),
        }
    }

    fn profile(&self) -> CapabilityProfile {
        let tags = |value: &TextEdit| value.text.split(|c: char| c.is_whitespace() || c == ',')
            .filter(|tag| !tag.is_empty()).map(str::to_owned).collect();
        CapabilityProfile {
            description: self.description.text.trim().to_owned(),
            tags: tags(&self.tags),
            allowed: tags(&self.allowed),
        }
    }
}

#[derive(Default)]
pub struct Agents {
    pub(super) prompt: Option<(crate::i18n::Lang, String)>,
    setup: Option<Result<String>>,
    recent: Option<Result<Vec<HistoryEvent>>>,
    tokens: BTreeMap<Option<String>, Option<Result<Vec<Token>>>>,
    form: Option<Form>,
    error: Option<String>,
    manual: bool,
    guide: bool,
    armed: Option<(String, f64)>,
    pub(super) copied: Option<(String, f64)>,
    secret_feedback: Option<(rune::SecretCopy, f64)>,
    pub connect: super::agents_connect::Connect,
    pub runner: super::agents_runner::Runner,
    pub invites: super::invites::Invites,
    policy: Option<PolicyForm>,
    policy_error: Option<(Option<String>, bool, String)>,
    profile_saved: Option<String>,
}

/// Chips and buttons that wrap onto further lines.
pub(super) fn wrap_row() -> El {
    row().w_full().gap(6.0).flex_wrap()
}

impl Agents {
    pub fn form_error(&mut self, error: String) {
        self.error = Some(error);
    }
}

pub fn visible(data: &crate::api::Snapshot) -> Vec<&Actor> {
    let own = |actor: &Actor| actor.owner_id.as_deref() == Some(data.me.id.as_str());
    let mut agents: Vec<_> = data
        .actors
        .iter()
        .filter(|actor| {
            actor.agent() && actor.disabled_at.is_none() && (own(actor) || data.me.role == "owner")
        })
        .collect();
    agents.sort_by_key(|actor| (!own(actor), &actor.handle));
    agents
}

pub fn slugify(text: &str, taken: impl Fn(&str) -> bool) -> String {
    use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
    let text = text
        .to_lowercase()
        .replace('ä', "ae")
        .replace('ö', "oe")
        .replace('ü', "ue")
        .replace('ß', "ss");
    let mut base = String::new();
    for c in text.nfkd().filter(|c| !is_combining_mark(*c)) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            base.push(c);
        } else if !base.is_empty() && !base.ends_with('-') {
            base.push('-');
        }
        if base.len() == 60 {
            break;
        }
    }
    let base = base.trim_end_matches('-');
    let base = if base.is_empty() { "projekt" } else { base };
    let mut slug = base.to_owned();
    for suffix in 2.. {
        if !taken(&slug) {
            break;
        }
        slug = format!("{base}-{suffix}");
    }
    slug
}

impl State {
    pub fn agent_editor_open(&self) -> bool {
        self.agents.form.is_some()
    }

    pub(super) fn connect_prompt(&self) -> Option<&str> {
        self.agents.prompt.as_ref().and_then(|(language, prompt)|
            (*language == crate::i18n::lang()).then_some(prompt.as_str()))
    }

    pub fn refresh_connect_prompt(&mut self) {
        self.agents.prompt = None;
        if self.model.screen == Screen::Agents {
            self.load(Page::Agents(AgentsPage::Prompt(crate::i18n::lang())));
        }
    }

    pub fn load_agents(&mut self) {
        for page in [AgentsPage::Prompt(crate::i18n::lang()), AgentsPage::Setup, AgentsPage::Recent] {
            self.load(Page::Agents(page));
        }
        self.load_agent_tokens(true);
        self.load(Page::HistoryIndex);
        self.load_connections();
        self.load_runner();
        self.load_handoffs();
    }

    pub fn load_agent_tokens(&mut self, reload: bool) {
        let actors = self.model.data.as_ref().map(visible).unwrap_or_default();
        let scopes = [None]
            .into_iter()
            .chain(actors.into_iter().map(|actor| Some(actor.handle.clone())))
            .filter(|actor| reload || !self.agents.tokens.contains_key(actor))
            .collect::<Vec<_>>();
        for actor in scopes {
            self.agents.tokens.entry(actor.clone()).or_default();
            self.load(Page::Agents(AgentsPage::Tokens(actor)));
        }
    }

    pub fn agent_loaded(&mut self, page: AgentsPage, result: Result<Loaded>) {
        match (page, result) {
            (AgentsPage::Prompt(language), Ok(Loaded::Agents(AgentsData::Prompt(prompt)))) => {
                if language == crate::i18n::lang() {
                    self.agents.prompt = Some((language, prompt));
                }
            }
            (_, Ok(Loaded::Agents(AgentsData::Setup(setup)))) => {
                self.agents.setup = Some(Ok(setup))
            }
            (_, Ok(Loaded::Agents(AgentsData::Recent(recent)))) => {
                self.agents.recent = Some(Ok(recent))
            }
            (AgentsPage::Tokens(actor), Ok(Loaded::Agents(AgentsData::Tokens(tokens)))) => {
                self.agents.tokens.insert(actor, Some(Ok(tokens)));
            }
            (_, Ok(Loaded::Agents(AgentsData::Connections(rows)))) => {
                self.agents.connect.connections = Some(Ok(rows));
            }
            (_, Ok(Loaded::Agents(AgentsData::Workers(rows)))) => self.agents.runner.workers = Some(Ok(rows)),
            (_, Ok(Loaded::Agents(AgentsData::Defaults(rows)))) => self.agents.runner.defaults = Some(Ok(rows)),
            (_, Ok(Loaded::Agents(AgentsData::Delivery(rows)))) => self.agents.runner.delivery = Some(Ok(rows)),
            (_, Ok(Loaded::Agents(AgentsData::Ai(ai)))) => self.agents.runner.ai = Some(Ok(ai)),
            (_, Ok(Loaded::Agents(AgentsData::Invitations(list)))) => self.agents.invites.list = Some(Ok(list)),
            (AgentsPage::Request(code), Ok(Loaded::Agents(AgentsData::Request(request)))) => {
                self.request_loaded(code, Ok(request))
            }
            (AgentsPage::Request(code), Err(error)) => self.request_loaded(code, Err(error)),
            (AgentsPage::Authorization(query), Ok(Loaded::Agents(AgentsData::Request(request)))) => {
                self.request_loaded(query, Ok(request))
            }
            (AgentsPage::Authorization(query), Err(error)) => self.request_loaded(query, Err(error)),
            (AgentsPage::RunOutput(id), result) => {
                let output = match result {
                    Ok(Loaded::Agents(AgentsData::RunOutput(output))) => Ok(output),
                    Err(error) => Err(error),
                    _ => return,
                };
                if let Some(open) = self
                    .panel
                    .as_mut()
                    .and_then(|panel| panel.extra.run_output.as_mut())
                    .filter(|(open, _)| *open == id)
                {
                    open.1 = Some(output);
                }
            }
            (AgentsPage::Connections, Err(error)) => self.agents.connect.connections = Some(Err(error)),
            (AgentsPage::Workers, Err(error)) => self.agents.runner.workers = Some(Err(error)),
            (AgentsPage::Defaults, Err(error)) => self.agents.runner.defaults = Some(Err(error)),
            (AgentsPage::Delivery, Err(error)) => self.agents.runner.delivery = Some(Err(error)),
            (AgentsPage::Ai, Err(error)) => self.agents.runner.ai = Some(Err(error)),
            (AgentsPage::Invitations, Err(error)) => self.agents.invites.list = Some(Err(error)),
            (AgentsPage::Prompt(language), Err(_)) => {
                if language == crate::i18n::lang() {
                    self.agents.prompt = None;
                }
            }
            (AgentsPage::Setup, Err(error)) => self.agents.setup = Some(Err(error)),
            (AgentsPage::Recent, Err(error)) => self.agents.recent = Some(Err(error)),
            (AgentsPage::Tokens(actor), Err(error)) => {
                self.agents.tokens.insert(actor, Some(Err(error)));
            }
            _ => {}
        }
    }

    pub fn new_agent(&mut self, tx: &mut Tx) {
        if self.pending.is_some() || self.agents.form.is_some() {
            return;
        }
        self.agents.form = Some(Form::Create {
            name: TextEdit::default(),
            handle: TextEdit::default(),
            customized: false,
            initial_handle: String::new(),
        });
        self.agents.error = None;
        self.agent_auto_handle();
        if let Some(Form::Create { handle, initial_handle, .. }) = &mut self.agents.form {
            initial_handle.clone_from(&handle.text);
        }
        tx.focus("agent-name", true);
    }

    fn agent_auto_handle(&mut self) {
        let Some(Form::Create {
            name,
            handle,
            customized: false,
            ..
        }) = &mut self.agents.form
        else {
            return;
        };
        let Some(data) = &self.model.data else { return };
        let fallback = format!("claude-{}", data.me.handle);
        let text = if name.text.trim().is_empty() {
            &fallback
        } else {
            name.text.trim()
        };
        handle.text = slugify(text, |slug| {
            data.actors.iter().any(|actor| actor.handle == slug)
        });
    }

    fn new_agent_token(&mut self, actor: Option<String>, tx: &mut Tx) {
        if self.pending.is_some() || self.agents.form.is_some() {
            return;
        }
        self.agents.form = Some(Form::Token {
            actor,
            name: TextEdit::default(),
        });
        self.agents.error = None;
        tx.focus("new-token-name", true);
    }

    pub fn agent_page_escape(&mut self, tx: &mut Tx) {
        let dirty = self.agents.form.as_ref().is_some_and(|form| match form {
            Form::Create { name, handle, initial_handle, .. } =>
                crate::draft_changed(Some([name.text.as_str(), &handle.text]), ["", initial_handle]),
            Form::Token { name, .. } => !name.text.is_empty(),
            Form::Secret { .. } => false,
        });
        if dirty || !self.cancel_agent_form(tx) { tx.blur(); }
    }

    pub fn cancel_agent_form(&mut self, tx: &mut Tx) -> bool {
        if self.agents.form.is_none() {
            return false;
        }
        if self.pending.is_some() {
            return true;
        }
        let target = match self.agents.form.take() {
            Some(Form::Create { .. }) => "new-agent".into(),
            Some(Form::Token { actor, .. } | Form::Secret { actor, .. }) => token_button(&actor),
            None => unreachable!(),
        };
        self.agents.error = None;
        tx.focus(target, true);
        true
    }

    pub fn dismiss_agents(&mut self) {
        self.agents.form = None;
        self.agents.error = None;
        self.agents.armed = None;
        self.agents.secret_feedback = None;
        self.agents.connect.consent = None;
        self.agents.connect.capabilities = None;
        self.agents.runner.default_form = None;
        self.agents.runner.delivery_form = None;
        self.agents.runner.confirm = None;
    }

    fn submit_agent_form(&mut self, tx: &mut Tx) {
        let (edit, action) = match &self.agents.form {
            Some(Form::Create { name, handle, .. }) => {
                if !valid_handle(&handle.text) {
                    self.agents.error = Some(messages::desktop_agents_api_handle_rule().into());
                    return;
                }
                (
                    AgentsEdit::Create {
                        handle: handle.text.clone(),
                        name: name.text.trim().into(),
                    },
                    Action::Create,
                )
            }
            Some(Form::Token { actor, name }) if !name.text.trim().is_empty() => (
                AgentsEdit::Token {
                    actor: actor.clone(),
                    name: name.text.trim().into(),
                },
                Action::Token(actor.clone()),
            ),
            _ => return,
        };
        self.agents.error = None;
        self.submit(Edit::Agents(edit), Submitted::Agents(action), tx);
    }

    fn revoke_agent_token(&mut self, token: &Token, current: bool, tx: &mut Tx) {
        if self.pending.is_some() {
            return;
        }
        if self
            .agents
            .armed
            .as_ref()
            .is_some_and(|(id, at)| *id == token.id && *at > tx.clock())
        {
            self.agents.armed = None;
            self.submit(
                Edit::Agents(AgentsEdit::Revoke {
                    id: token.id.clone(),
                }),
                Submitted::Agents(Action::Revoke {
                    id: token.id.clone(),
                    name: token.name.clone(),
                    current,
                }),
                tx,
            );
        } else {
            let at = tx.clock() + 4.0;
            self.agents.armed = Some((token.id.clone(), at));
            tx.wake_at_key(ARM_WAKE, at);
        }
    }

    pub fn agent_edited(
        &mut self,
        action: Action,
        token: Option<FreshToken>,
        reply: Option<AgentsReply>,
        tx: &mut Tx,
    ) {
        let here = self.model.screen == Screen::Agents;
        match action {
            Action::Decide => {
                if let Some(AgentsReply::Decided(decided)) = reply {
                    self.decided(decided);
                }
            }
            Action::Saved { notice, reload } => {
                self.agents.connect.saving = None;
                if let Some(notice) = notice {
                    self.notice(notice, false);
                }
                for page in reload {
                    if page == AgentsPage::Ai {
                        self.agents.runner.budget = None;
                    }
                    self.load(Page::Agents(page));
                }
            }
            Action::Invited(email) => self.invited(&email),
            Action::Policy(agent, profile) => {
                self.agents.policy_error = None;
                if profile {
                    self.agents.profile_saved = agent;
                }
            }
            Action::Create => {
                if here {
                    self.cancel_agent_form(tx);
                }
            }
            Action::Token(actor) => {
                if let Some(token) = token {
                    let mut text = TextEdit::default();
                    text.text = token.token;
                    // A completed mint is the only chance to get the credential.
                    if !here {
                        self.show(Screen::Agents, tx);
                    }
                    self.agents.form = Some(Form::Secret {
                        actor: actor.clone(),
                        text,
                        revealed: false,
                    });
                    tx.focus("token-copy", true);
                }
                self.load(Page::Agents(AgentsPage::Tokens(actor)));
            }
            Action::Revoke { id, name, current } => {
                if current && self.config.as_ref().is_some_and(|config| config.id == id) {
                    self.finish_device_revocation();
                } else {
                    self.notice(messages::desktop_agents_token_revoked(name), false);
                    if here {
                        self.load_agent_tokens(true);
                    }
                }
            }
        }
    }

    /// A failed agents write shown where it happened; false leaves it to the error line.
    pub fn agent_failed(&mut self, action: &Action, error: &crate::api::ApiError) -> bool {
        match action {
            Action::Create | Action::Token(_) => {
                self.agents.form_error(error.one_line());
                false
            }
            Action::Policy(agent, profile) => {
                self.agents.policy_error = Some((agent.clone(), *profile, error.one_line()));
                true
            }
            Action::Decide => self.connect_failed(error),
            Action::Saved { reload, .. } => {
                self.agents.connect.saving = None;
                for page in reload {
                    self.load(Page::Agents(page.clone()));
                }
                false
            }
            Action::Invited(_) => {
                self.agents.invites.error = Some(error.one_line());
                true
            }
            Action::Revoke { .. } => false,
        }
    }

    pub fn poll_agents(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let armed = self.poll_connections(clock, tx) | self.agents.armed.take_if(|(_, at)| clock >= *at).is_some();
        let copied = self.agents.copied.take_if(|(_, at)| clock >= *at).is_some();
        let Some((copy, deadline)) = &self.agents.secret_feedback else {
            return armed || copied;
        };
        match copy.state() {
            rune::SecretState::Pending if clock < *deadline => {
                tx.wake_at_key(SECRET_WAKE, clock + 0.06);
                return armed || copied;
            }
            rune::SecretState::Holding => {
                let at = clock + 1.6;
                self.agents.copied = Some(("token-copy".into(), at));
                self.play_user_sound(crate::preferences::Sound::Copy);
                tx.wake_at_key(COPY_WAKE, at);
            }
            _ => {
                self.agents
                    .form_error(messages::desktop_agents_copy_failed().into());
                self.play_user_sound(crate::preferences::Sound::Error);
            }
        }
        self.agents.secret_feedback = None;
        true
    }
}

fn token_button(actor: &Option<String>) -> String {
    format!("new-token-{}", actor.as_deref().unwrap_or("@me"))
}

fn copy_button(state: &State, key: &str, caption: &str, value: &str, primary_button: bool) -> El {
    let copied = state
        .agents
        .copied
        .as_ref()
        .is_some_and(|(id, _)| id == key);
    let caption = if copied { messages::desktop_agents_copied() } else { caption };
    let value = value.to_owned();
    let id = key.to_owned();
    let press = move |_: &mut State, tx: &mut Tx| {
        let id = id.clone();
        tx.copy_then(value.clone(), move |s: &mut State, result, tx| {
            if result.is_ok() {
                let at = tx.clock() + 1.6;
                s.agents.copied = Some((id, at));
                tx.wake_at_key(COPY_WAKE, at);
                s.play_user_sound(crate::preferences::Sound::Copy);
            } else {
                s.error = Some(messages::desktop_agents_copy_manually().into());
                s.play_user_sound(crate::preferences::Sound::Error);
            }
        });
    };
    if primary_button {
        theme::chrome_face(state.art.as_ref(), 184.0, 40.0)
            .key(key)
            .role("button")
            .label(caption)
            .focusable(true)
            .press_on_return()
            .focus_ring(2.0, 3.0, strom().alpha(0.8))
            .press_scale(0.965)
            .on_press_tx(press)
            .child(label(caption, STRONG, on_chrome()))
    } else {
        ghost(key, caption, None, press)
    }
}

fn caption(title: &str, hint: &str) -> El {
    col()
        .w_full()
        .gap(4.0)
        .child(label(title, TITLE, text_1()))
        .child(label(hint, META, text_2()).wrap())
}
fn error_line(error: &str) -> El {
    label(error, META, glut()).wrap().role("status")
}

fn agent_form(state: &State, name: &TextEdit, handle: &TextEdit) -> El {
    tile(col().w_full().padding(16.0).gap(8.0).radius(18.0))
        .child(label(messages::settings_name(), META_STRONG, text_2()))
        .child(
            input(name, "agent-name", messages::settings_name(), messages::desktop_agents_name_example())
                .max_len(crate::text_limits::DISPLAY_NAME)
                .on_edit(|s: &mut State| match s.agents.form.as_mut().unwrap() {
                    Form::Create { name, .. } => name,
                    _ => unreachable!(),
                })
                .on_input_change(|s: &mut State, _| s.agent_auto_handle())
                .on_submit(State::submit_agent_form),
        )
        .child(label(messages::settings_handle(), META_STRONG, text_2()))
        .child(
            input(handle, "agent-handle", messages::settings_handle(), "")
                .on_edit(|s: &mut State| match s.agents.form.as_mut().unwrap() {
                    Form::Create { handle, .. } => handle,
                    _ => unreachable!(),
                })
                .on_input_change(|s: &mut State, _| {
                    if let Some(Form::Create {
                        handle, customized, ..
                    }) = &mut s.agents.form
                    {
                        *customized = true;
                        handle.text = typed_handle(&handle.text);
                    }
                })
                .on_submit(State::submit_agent_form),
        )
        .child(form_buttons(state, !handle.text.is_empty()))
}

fn form_buttons(state: &State, ready: bool) -> El {
    col()
        .gap(6.0)
        .children(state.agents.error.as_deref().map(error_line))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(
                    ghost("agents-cancel", messages::desktop_agents_cancel(), None, |s, tx| {
                        s.cancel_agent_form(tx);
                    })
                    .disabled(state.pending.is_some()),
                )
                .child(
                    ghost("agents-submit", messages::desktop_agents_create(), None, State::submit_agent_form)
                        .disabled(!ready || state.pending.is_some()),
                ),
        )
}

fn secret_once(state: &State, actor: &Option<String>, text: &TextEdit, revealed: bool) -> El {
    lit(col()
        .key("token-created")
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .radius(14.0))
    .child(
        label(
            messages::desktop_agents_one_time_token(),
            META,
            text_1(),
        )
        .wrap(),
    )
    .child(well(
        text_input(text, MONO)
            .single_line()
            .w_full()
            .h(36.0)
            .px(10.0)
            .py(7.0)
            .radius(10.0)
            .color(text_1())
            .key("token-secret")
            .label(messages::desktop_agents_new_token())
            .secure()
            .revealed(revealed)
            .read_only(true),
    ))
    .child(
        row()
            .w_full()
            .gap(6.0)
            .justify_end()
            .child(ghost(
                "token-reveal",
                if revealed { messages::desktop_agents_hide() } else { messages::desktop_agents_show() },
                None,
                |s, _| {
                    if let Some(Form::Secret { revealed, .. }) = &mut s.agents.form {
                        *revealed = !*revealed;
                    }
                },
            ))
            .child(ghost(
                "token-copy",
                if state
                    .agents
                    .copied
                    .as_ref()
                    .is_some_and(|(key, _)| key == "token-copy")
                {
                    messages::desktop_agents_copied()
                } else {
                    messages::desktop_agents_copy()
                },
                None,
                |s, tx| {
                    if let Some(Form::Secret { text, .. }) = &s.agents.form {
                        let copy = tx.copy_secret(text.text.clone(), Duration::from_secs(60));
                        let clock = tx.clock();
                        s.agents.error = None;
                        s.agents.secret_feedback = Some((copy, clock + 1.0));
                        tx.wake_at_key(SECRET_WAKE, clock + 0.06);
                    }
                },
            ))
            .child(ghost("token-done", messages::settings_areas_done(), None, |s, tx| {
                s.cancel_agent_form(tx);
            })),
    )
    .children(state.agents.error.as_deref().map(error_line))
    .label(actor.as_deref().map_or_else(
        || messages::desktop_agents_new_token().to_owned(),
        |actor| messages::desktop_agents_new_token_for(actor),
    ))
}

fn tokens(state: &State, actor: Option<String>) -> El {
    let mut list = col().w_full().gap(6.0);
    if let Some(Form::Secret {
        actor: scope,
        text,
        revealed,
    }) = &state.agents.form
    {
        if scope == &actor {
            list = list.child(secret_once(state, scope, text, *revealed));
        }
    }
    match state.agents.tokens.get(&actor).and_then(Option::as_ref) {
        Some(Ok(tokens)) => {
            for token in tokens {
                let armed = state
                    .agents
                    .armed
                    .as_ref()
                    .is_some_and(|(id, _)| *id == token.id);
                let current = state
                    .config
                    .as_ref()
                    .is_some_and(|config| config.id == token.id);
                let button_token = token.clone();
                let focus_id = token.id.clone();
                let last = ago(token.last_used_at.as_deref())
                    .map_or(messages::desktop_agents_never_used().into(), |ago| messages::desktop_agents_used(ago));
                let row = row()
                        .key(format!("token-row-{}", token.id))
                        .w_full()
                        .min_h(40.0)
                        .gap(8.0)
                        .center_y()
                        .py(4.0)
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(2.0)
                                .child(label(&token.name, META_STRONG, text_1()).wrap())
                                .child(
                                    label(
                                        messages::desktop_agents_token_usage(
                                            if current { "yes" } else { "no" },
                                            &last,
                                            &token.prefix,
                                        ),
                                        META,
                                        text_2(),
                                    )
                                    .wrap(),
                                ),
                        )
                        .child(
                            ghost(
                                &format!("revoke-{}", token.id),
                                if armed {
                                    messages::desktop_agents_really_revoke()
                                } else {
                                    messages::desktop_agents_revoke()
                                },
                                None,
                                move |s, tx| s.revoke_agent_token(&button_token, current, tx),
                            )
                            .children(current.then(|| label(messages::desktop_agents_sign_out(), META, glut())))
                            .on_focus_change(move |s: &mut State, focused, _| {
                                if !focused {
                                    s.agents.armed.take_if(|(id, _)| *id == focus_id);
                                }
                            })
                            .disabled(state.pending.is_some()),
                        );
                let token = token.clone();
                let (scope, id) = (actor.clone(), token.id.clone());
                list = list.child(super::context::with_checked_menu(
                    row.focusable(true).label(&token.name),
                    move |s| {
                        s.agents
                            .tokens
                            .get(&scope)
                            .and_then(Option::as_ref)
                            .and_then(|tokens| tokens.as_ref().ok())
                            .is_some_and(|tokens| tokens.iter().any(|token| token.id == id))
                    },
                    move |state| {
                        use super::context::{Item, references};
                        let mut items: Vec<_> = references(token.id.clone(), "/agents".into()).into();
                        if state.pending.is_none() {
                            let token = token.clone();
                            items.push(Item::new(messages::desktop_agents_revoke_more(), move |state, tx| {
                                // Always show the existing inline confirmation first.
                                state.agents.armed = None;
                                state.revoke_agent_token(&token, current, tx);
                                tx.focus(format!("revoke-{}", token.id), true);
                            }).danger());
                        }
                        items
                    },
                ));
            }
        }
        Some(Err(error)) => list = list.child(error_line(&error.one_line())),
        None => list = list.child(label(messages::desktop_agents_loading_tokens(), META, text_2())),
    }
    if let Some(Form::Token { actor: scope, name }) = &state.agents.form {
        if scope == &actor {
            return list
                .child(
                    input(
                        name,
                        "new-token-name",
                        messages::desktop_agents_token_name(),
                        messages::desktop_agents_token_name_example(),
                    )
                    .max_len(crate::text_limits::DISPLAY_NAME)
                    .on_edit(|s: &mut State| match s.agents.form.as_mut().unwrap() {
                        Form::Token { name, .. } => name,
                        _ => unreachable!(),
                    })
                    .on_submit(State::submit_agent_form),
                )
                .child(form_buttons(state, !name.text.trim().is_empty()));
        }
    }
    list.child(
        row().child(
            ghost(
                &token_button(&actor),
                messages::desktop_agents_create_token(),
                Some(&icons::PLUS),
                move |s, tx| s.new_agent_token(actor.clone(), tx),
            )
            .disabled(state.agents.form.is_some()),
        ),
    )
}

fn snippets(setup: &str) -> [Option<&str>; 4] {
    let urls = || {
        setup
            .split(|c: char| c.is_whitespace() || matches!(c, '`' | '"' | ')' | '('))
            .map(|s| s.trim_end_matches(['.', ',', ';']))
    };
    let url = |tail: &str| {
        urls()
            .find(|s| (s.starts_with("https://") || s.starts_with("http://")) && s.ends_with(tail))
    };
    let command = |prefix: &str, suffix: &str| {
        setup
            .split('`')
            .find(|s| s.starts_with(prefix) && s.ends_with(suffix))
    };
    [
        url("/mcp"),
        url("/mcp/readonly"),
        command("curl -fsSL ", "/install.sh | sh"), // i18n-ignore: command syntax
        command("irm ", "/install.ps1 | iex"), // i18n-ignore: command syntax
    ]
}

fn manual(state: &State) -> El {
    let mut manual = tile(col().w_full().radius(18.0).padding(14.0).gap(10.0)).child(
        row()
            .gap(8.0)
            .center_y()
            .child(
                ghost("agents-manual", messages::desktop_agents_manual_connect(), None, |s, _| {
                    s.agents.manual = !s.agents.manual
                })
                .a11y_selected(state.agents.manual),
            )
            .child(label(messages::desktop_agents_addresses_and_cli(), META, text_2())),
    );
    if !state.agents.manual {
        return manual;
    }
    match &state.agents.setup {
        Some(Ok(setup)) => {
            for (i, (name, value)) in [
                messages::desktop_agents_streamable_mcp(),
                messages::desktop_agents_read_only_mcp(),
                messages::desktop_agents_install_mac_linux(),
                messages::desktop_agents_install_windows(),
            ]
            .into_iter()
            .zip(snippets(setup))
            .enumerate()
            {
                if let Some(value) = value {
                    manual = manual.child(
                        col()
                            .w_full()
                            .gap(4.0)
                            .child(label(name, META, text_2()))
                            .child(
                                row()
                                    .w_full()
                                    .gap(8.0)
                                    .center_y()
                                    .child(well(
                                        label(value, MONO, text_1())
                                            .grow(1.0)
                                            .min_w(0.0)
                                            .wrap()
                                            .padding(8.0)
                                            .radius(10.0),
                                    ))
                                    .child(copy_button(
                                        state,
                                        &format!("copy-snippet-{i}"),
                                        messages::desktop_agents_copy(),
                                        value,
                                        false,
                                    )),
                            ),
                    );
                }
            }
        }
        Some(Err(error)) => manual = manual.child(error_line(&error.one_line())),
        None => manual = manual.child(label(messages::desktop_agents_loading_guide(), META, text_2())),
    }
    if let Some(Ok(setup)) = &state.agents.setup {
        manual = manual.child(
            row().child(
                ghost(
                    "setup-guide",
                    if state.agents.guide {
                        messages::desktop_agents_hide_guide()
                    } else {
                        messages::desktop_agents_full_guide()
                    },
                    None,
                    |s, _| s.agents.guide = !s.agents.guide,
                )
                .a11y_selected(state.agents.guide),
            ),
        );
        if state.agents.guide {
            let title = setup
                .lines()
                .find_map(|line| line.strip_prefix("# "))
                .unwrap_or(messages::desktop_agents_guide());
            manual = manual
                .child(super::markdown::render_titled(state, setup, title).key("native-setup-guide"));
        }
    }
    manual
}

pub(super) fn context_menu(card: El, agent: &Actor) -> El {
    let id = agent.id.clone();
    let handle = agent.handle.clone();
    let (live_id, live_handle) = (id.clone(), handle.clone());
    super::context::with_checked_menu(
        card.key(format!("agent-{id}"))
            .focusable(true)
            .label(agent.display()),
        move |s| {
            s.model.data.as_ref().is_some_and(|data| {
                data.actors.iter().any(|agent| {
                    agent.id == live_id
                        && agent.handle == live_handle
                        && agent.disabled_at.is_none()
                })
            })
        },
        move |state| {
            use super::context::{Item, references};
            let mut items = Vec::new();
            if state.model.screen != Screen::Agents {
                let key = format!("agent-{id}");
                items.push(Item::new(messages::desktop_agents_open_agent(), move |s, tx| {
                    s.show(Screen::Agents, tx);
                    tx.focus(key.clone(), true);
                }));
            }
            if state.pending.is_none() && state.agents.form.is_none() {
                let handle = handle.clone();
                items.push(Item::new(messages::desktop_agents_create_token_more(), move |s, tx| {
                    if s.model.screen != Screen::Agents { s.show(Screen::Agents, tx); }
                    s.new_agent_token(Some(handle.clone()), tx);
                }));
            }
            items.extend(references(id.clone(), "/agents".into()));
            items
        },
    )
}

fn submit_policy(state: &mut State, edit: AgentsEdit, agent: Option<String>, profile: bool, tx: &mut Tx) {
    state.agents.policy_error = None;
    if profile {
        state.agents.profile_saved = None;
    }
    state.submit(Edit::Agents(edit), Submitted::Agents(Action::Policy(agent, profile)), tx);
}

fn policy_error(state: &State, agent: Option<&str>, profile: bool) -> Option<El> {
    state.agents.policy_error.as_ref().filter(|(scope, form, _)| scope.as_deref() == agent && *form == profile)
        .map(|(_, _, error)| label(error, META, glut()).wrap().role("alert"))
}

fn autonomy(state: &State, preset: &str) -> El {
    let mut choices = wrap_row();
    for (mode, caption) in AUTONOMY {
        let caption = caption();
        choices = choices.child(
            ghost(&format!("autonomy-{mode}"), caption, (preset == mode).then_some(&icons::CHECK), move |state, tx| {
                submit_policy(state, AgentsEdit::Autonomy(mode), None, false, tx);
            }).checked(preset == mode)
                .fill(if preset == mode { strom().alpha(0.16) } else { fill_1() })
                .disabled(state.pending.is_some()),
        );
    }
    tile(col().key("agent-autonomy").w_full().gap(8.0).padding(12.0).radius(18.0))
        .child(label(messages::desktop_agents_what_can_agents_do(), STRONG, text_1()).wrap())
        .child(choices)
        .children((preset == "approval").then(|| {
            label(crate::i18n::messages::memory_upkeep_approval_note(), META, text_2()).wrap()
        }))
        .children(policy_error(state, None, false))
}

fn save_capabilities(state: &mut State, tx: &mut Tx) {
    let Some(form) = &state.agents.policy else { return };
    let profile = form.profile();
    if profile.description.is_empty() {
        return;
    }
    let agent = form.agent.clone();
    submit_policy(state, AgentsEdit::Capability { agent: agent.clone(), profile }, Some(agent), true, tx);
}

fn capabilities(state: &State, agent: &Actor, preset: &str) -> El {
    let key = format!("agent-policy-{}", agent.handle);
    let form = state.agents.policy.as_ref().filter(|form| form.agent == agent.handle);
    let handle = agent.handle.clone();
    let toggle = ghost(&key, messages::desktop_agents_capabilities_and_approvals(), None, move |state, tx| {
        if state.agents.policy.as_ref().is_some_and(|form| form.agent == handle) {
            state.agents.policy = None;
        } else if let Some(actor) = state.model.data.as_ref().and_then(|data| data.actor(None, Some(&handle))) {
            state.agents.policy = Some(PolicyForm::new(actor));
            state.agents.policy_error = None;
            state.agents.profile_saved = None;
            tx.focus("agent-capability-description", true);
        }
    }).checked(form.is_some()).disabled(state.pending.is_some());
    let mut group = col().w_full().gap(8.0).child(toggle);
    let Some(form) = form else { return group };
    let fields = [
        ("agent-capability-description", messages::desktop_agents_capability_description(), &form.description),
        ("agent-capability-tags", messages::desktop_agents_capability_tags(), &form.tags),
        ("agent-capability-allowed", messages::desktop_agents_allowed_capabilities(), &form.allowed),
    ];
    for (key, caption, value) in fields {
        let mut field = input(value, key, caption, "").disabled(state.pending.is_some());
        if key == "agent-capability-description" {
            field = field.max_len(crate::text_limits::AGENT_PROFILE);
        }
        group = group.child(label(caption, META, text_2()).wrap()).child(
            field.on_edit(move |state: &mut State| {
                let profile = state.agents.policy.as_mut().unwrap();
                match key {
                    "agent-capability-description" => &mut profile.description,
                    "agent-capability-tags" => &mut profile.tags,
                    _ => &mut profile.allowed,
                }
            }).on_submit(save_capabilities),
        );
    }
    group = group.child(
        ghost("agent-capability-save", messages::settings_save(), None, save_capabilities)
            .disabled(state.pending.is_some() || form.description.text.trim().is_empty()),
    );
    group = group.children(policy_error(state, Some(&agent.handle), true));
    if state.agents.profile_saved.as_deref() == Some(&agent.handle) {
        group = group.child(label(messages::settings_saved(), META, text_2()).role("status"));
    }
    for (kind, caption) in ACTION_KINDS {
        let caption = caption();
        if kind == "run-task" && !state.area_on("runner") {
            continue;
        }
        let current = action_mode(agent, preset, kind);
        let mut modes = wrap_row();
        for (mode, label) in [("self", messages::desktop_agents_self()), ("approval", messages::desktop_agents_approval()), ("never", messages::desktop_agents_never())] {
            let agent = agent.handle.clone();
            let disabled = state.pending.is_some() || (mode == "self" && preset == "approval");
            modes = modes.child(ghost(&format!("action-policy-{kind}-{mode}"), label, (current == mode).then_some(&icons::CHECK), move |state, tx| {
                let edit = AgentsEdit::ActionPolicy { agent: agent.clone(), kind, mode };
                submit_policy(state, edit, Some(agent.clone()), false, tx);
            }).checked(current == mode)
                .fill(if current == mode { strom().alpha(0.16) } else { fill_1() })
                .focusable(!disabled)
                .disabled(disabled));
        }
        group = group.child(label(caption, META, text_2()).wrap()).child(modes);
    }
    if state.area_on("keys") {
        group = group.child(label(messages::desktop_agents_keys_policy(), META, text_2()).wrap());
    }
    group.children(policy_error(state, Some(&agent.handle), false))
}

pub fn view(state: &State, _look: Look) -> El {
    let data = state.model.data.as_ref().unwrap();
    let hero = super::agents_connect::hero(state);
    let visible = visible(data);
    let no_agent_tokens = visible.iter().all(|agent| {
        matches!(
            state.agents.tokens.get(&Some(agent.handle.clone())),
            Some(Some(Ok(tokens))) if tokens.is_empty()
        )
    });
    let preset = data.me.autonomy_preset.as_deref().unwrap_or("safe");
    let mut agents = col().w_full().gap(9.0)
        .child(caption(messages::desktop_agents_your_agents(), messages::desktop_agents_connections_description()))
        .child(super::agents_connect::connections(state, no_agent_tokens))
        .child(caption(messages::labels_agents(), messages::desktop_agents_agent_identity()));
    for agent in &visible {
        let owner = agent
            .owner_id
            .as_ref()
            .and_then(|id| data.actor(Some(id), None));
        let owner = match owner {
            Some(owner) if owner.id == data.me.id => messages::desktop_agents_you_own().into(),
            Some(owner) => messages::desktop_agents_owner(&owner.name),
            None => messages::desktop_agents_no_owner().into(),
        };
        let byline = if agent.name == agent.handle {
            owner
        } else {
            format!("{} · {owner}", agent.name)
        };
        let card = tile(col().w_full().gap(8.0).padding(12.0).radius(18.0))
                .child(
                    row()
                        .w_full()
                        .gap(10.0)
                        .center_y()
                        .child(avatar(Some(agent), 34.0))
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .child(label(&agent.handle, MONO, text_1()).wrap())
                                .child(label(byline, META, text_2()).wrap()),
                        ),
                )
            .child(tokens(state, Some(agent.handle.clone())))
            .children(super::agents_runner::delivery(state, &agent.handle))
            .children((agent.owner_id.as_deref() == Some(data.me.id.as_str())).then(|| capabilities(state, agent, preset)));
        agents = agents.child(context_menu(card, agent));
    }
    if let Some(Form::Create { name, handle, .. }) = &state.agents.form {
        agents = agents.child(agent_form(state, name, handle));
    } else {
        let new = ghost(
            "new-agent",
            messages::desktop_agents_create_agent(),
            Some(&icons::PLUS),
            State::new_agent,
        )
        .help(crate::keys::hint("agent.new"))
        .disabled(state.agents.form.is_some());
        agents = if visible.is_empty() {
            agents.child(
                tile(
                    col()
                        .w_full()
                        .padding(18.0)
                        .gap(8.0)
                        .items_center()
                        .radius(18.0),
                )
                .child(label(messages::desktop_agents_no_agents(), META, text_2()))
                .child(new),
            )
        } else {
            agents.child(row().child(new))
        };
    }
    agents = agents.child(autonomy(state, preset));
    let mut recent = col()
        .w_full()
        .gap(8.0)
        .child(label(messages::desktop_agents_recent_agents(), TITLE, text_1()));
    match &state.agents.recent {
        Some(Ok(events)) if events.is_empty() => {
            recent = recent.child(
                label(
                    messages::desktop_agents_no_activity(),
                    META,
                    text_2(),
                )
                .wrap(),
            )
        }
        Some(Ok(events)) => {
            for event in events {
                let actor = event.actor.as_deref().unwrap_or("Zack");
                let text =
                    super::history::event_text(event, Some(data), state.history_index_tasks());
                let entry = row().key(format!("agent-event-{}", event.id)).focusable(true)
                        .w_full()
                        .gap(8.0)
                        .py(7.0)
                        .pl(10.0)
                        .border_sides([0.0, 0.0, 0.0, 2.0], hex(SCHIMMER[1]))
                        .child(
                            label(format!("{actor} {text}"), META, text_1())
                                .grow(1.0)
                                .min_w(0.0)
                                .wrap(),
                        )
                        .children(ago(Some(&event.at)).map(|at| label(at, META, text_3())));
                let id = event.id.clone();
                let path = format!("/verlauf?von={actor}");
                let live_id = id.clone();
                recent = recent.child(super::context::with_checked_menu(
                    entry,
                    move |s| matches!(&s.agents.recent, Some(Ok(events)) if
                        events.iter().any(|event| event.id == live_id)),
                    move |_| super::context::references(id.clone(), path.clone()).into(),
                ));
            }
        }
        Some(Err(error)) => recent = recent.child(error_line(&error.one_line())),
        None => recent = recent.child(label(messages::desktop_agents_loading_history(), META, text_2())),
    }
    recent = recent.child(row().child(ghost(
        "agents-history",
        messages::desktop_agents_all_history(),
        None,
        |s, tx| {
            s.history.filter = crate::api::history::HistoryFilter {
                agents_only: true,
                ..Default::default()
            };
            s.show(Screen::Verlauf, tx);
        },
    )));
    recent = recent.child(super::handoffs::view(state));
    col().key("agents").w_full().grow(1.0).min_h(0.0).px(28.0).items_center()
        .child(col().w_full().max_w(COLUMN).grow(1.0).min_h(0.0)
            .child(header(messages::labels_agents(), Some(messages::desktop_agents_agents_intro().into()), Some(browser_button())))
            .child(col().key("agents-list").w_full().grow(1.0).min_h(0.0).gap(24.0).pb(24.0)
                .scroll(rune::ScrollSpec { stick_bottom: false })
                .child(hero)
                .children(super::agents_connect::consent(state))
                .child(agents)
                .child(recent)
                .child(col().w_full().gap(8.0)
                    .child(caption(messages::desktop_agents_your_tokens(), messages::desktop_agents_your_tokens_help()))
                    .child(tile(col().w_full().padding(12.0).radius(18.0)).child(tokens(state, None))))
                .children(super::agents_runner::machines(state))
                .children(super::agents_runner::background_ai(state))
                .child(manual(state))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_follow_web_rules() {
        assert_eq!(
            slugify("  Äfý und Ömer · groß! ", |s| s
                == "aefy-und-oemer-gross"),
            "aefy-und-oemer-gross-2"
        );
        assert!(valid_handle("claude-toni"));
        assert!(!valid_handle("-claude"));
        assert!(!valid_handle("ä"));
    }

    #[test]
    fn snippets_distinguish_mcp_from_read_only() {
        let raw = "Use https://host/mcp/readonly and https://host/mcp.\n`irm https://host/install.ps1 | iex`";
        assert_eq!(
            snippets(raw),
            [
                Some("https://host/mcp"),
                Some("https://host/mcp/readonly"),
                None,
                Some("irm https://host/install.ps1 | iex")
            ]
        );
    }
}
