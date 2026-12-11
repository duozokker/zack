//! Agent approval and connection management on the native Agents page.
use super::*;
use crate::{
    Submitted,
    api::{ApiError, Edit, Page, Result, agents::*},
};
use crate::i18n::messages;
use serde_json::json;

const POLL_WAKE: rune::WakeKey = rune::WakeKey::new(36);
const ARM_WAKE: rune::WakeKey = rune::WakeKey::new(37);

pub enum Stage {
    Entering,
    Loading(String),
    Ready(String, ConnectRequest),
    /// A browser authorization: it returns to the agent through the browser, so it is
    /// confirmed there. The app shows who asks and opens the page.
    Browser { url: String, request: Option<ConnectRequest> },
    Done { approved: bool, handle: Option<String> },
    Failed(String),
}

/// The approval of a code an agent showed, with the web page's choices.
pub struct Consent {
    pub code: TextEdit,
    pub stage: Stage,
    /// Reconnect this agent of mine; None makes a new one named `name`.
    pub agent: Option<String>,
    pub name: TextEdit,
    pub access: String,
    pub days: Option<u32>,
    pub error: Option<String>,
    /// The consent page to open for the browser authorization being loaded.
    pub browser: Option<String>,
}

#[derive(Default)]
pub struct Connect {
    pub connections: Option<Result<Vec<Connection>>>,
    pub consent: Option<Consent>,
    /// The capability list being edited: connection, chosen items, free text.
    pub capabilities: Option<(String, Vec<String>, TextEdit)>,
    /// A level chosen and not yet saved, per connection: the control shows it and waits.
    pub saving: Option<(String, String)>,
    pub armed_all: Option<f64>,
    /// An older or ended sign-in needs to be renewed before approving an agent.
    pub reauth: Option<fn() -> &'static str>,
    next_poll: f64,
    refresh_until: f64,
}

/// The local day and short month shown by the web's connection table.
pub fn short_date(iso: &str) -> String {
    crate::api::parse_time(iso)
        .map(|at| {
            use chrono::Datelike;
            let at = at.with_timezone(&chrono::Local);
            let month = if at.month() == 9 { messages::desktop_agents_connect_sept_short() } else { crate::i18n::short_month(at.month()) };
            messages::desktop_dates_short_with_month(at.day(), month)
        })
        .unwrap_or_default()
}

/// What the code field took: a code, or a link an agent sent.
#[derive(Debug, PartialEq)]
pub enum Entered {
    Code(String),
    /// The signed query of a browser authorization (the consent page's search string).
    Authorization(String),
    /// The authorization endpoint itself, not yet signed: the browser goes there first.
    Authorize(String),
}

fn decoded(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |at: usize| bytes.get(at).and_then(|b| char::from(*b).to_digit(16));
        match (bytes[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 3;
            }
            (b'+', ..) => {
                out.push(b' ');
                i += 1;
            }
            (byte, ..) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A pasted link from an agent, or the code it showed.
pub fn entered(text: &str) -> Entered {
    let text = text.trim();
    let Some((path, query)) = text.split_once('?') else {
        return Entered::Code(clean_code(text));
    };
    let query = query.split('#').next().unwrap_or_default();
    let param = |name: &str| {
        query
            .split('&')
            .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
            .map(decoded)
    };
    if path.ends_with("/oauth2/authorize") {
        Entered::Authorize(query.into())
    } else if param("sig").is_some() {
        Entered::Authorization(query.into())
    } else {
        Entered::Code(clean_code(&param("user_code").unwrap_or_default()))
    }
}

/// Codes as the web's code page takes them: letters and digits, upper case.
pub fn clean_code(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

impl State {
    fn app_refused(&self, error: &ApiError) -> bool {
        error.code == "forbidden" && self.config.as_ref().is_some_and(|config| !config.app)
    }

    pub fn load_connections(&mut self) {
        self.load(Page::Agents(AgentsPage::Connections));
    }

    pub fn copy_connect_prompt(&mut self, tx: &mut Tx) {
        let Some(prompt) = self.connect_prompt() else { return };
        tx.copy_then(prompt.to_owned(), |s: &mut State, result, tx| {
            if result.is_ok() {
                let clock = tx.clock();
                let at = clock + 1.6;
                s.agents.copied = Some(("copy-prompt".into(), at));
                tx.wake_at_key(super::agents::COPY_WAKE, at);
                s.play_user_sound(crate::preferences::Sound::Copy);
                s.agents.connect.refresh_until = clock + 600.0;
                s.agents.connect.next_poll = clock + 4.0;
                tx.wake_at_key(POLL_WAKE, s.agents.connect.next_poll);
            } else {
                s.error = Some(messages::agents_connect_copy_error().into());
                s.play_user_sound(crate::preferences::Sound::Error);
            }
        });
    }

    /// Refresh connections while an agent may be finishing setup after a copied prompt.
    pub(super) fn poll_connections(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let connect = &mut self.agents.connect;
        let armed = connect.armed_all.take_if(|at| clock >= *at).is_some();
        if clock >= connect.refresh_until || self.model.screen != Screen::Agents {
            return armed;
        }
        let due = clock >= connect.next_poll;
        if due {
            connect.next_poll = clock + 4.0;
        }
        tx.wake_at_key(POLL_WAKE, connect.next_poll);
        if due {
            self.load_connections();
        }
        armed
    }

    pub fn enter_code(&mut self, tx: &mut Tx) {
        self.agents.connect.consent = Some(Consent {
            code: TextEdit::default(),
            stage: Stage::Entering,
            agent: None,
            name: TextEdit::default(),
            access: "work".into(),
            days: Some(90),
            error: None,
            browser: None,
        });
        tx.focus("consent-code", true);
    }

    fn submit_code(&mut self, _: &mut Tx) {
        let origin = self.origin().unwrap_or_default();
        let Some(consent) = &mut self.agents.connect.consent else { return };
        consent.error = None;
        consent.browser = None;
        match entered(&consent.code.text) {
            Entered::Code(code) if code.len() < 6 => {
                consent.error = Some(messages::desktop_agents_connect_enter_agent_code().into());
            }
            Entered::Code(code) => {
                consent.stage = Stage::Loading(code.clone());
                self.load(Page::Agents(AgentsPage::Request(code)));
            }
            Entered::Authorization(query) => {
                consent.browser = Some(format!("{origin}/verbinden?{query}"));
                consent.stage = Stage::Loading(query.clone());
                self.load(Page::Agents(AgentsPage::Authorization(query)));
            }
            Entered::Authorize(query) => {
                consent.stage = Stage::Browser {
                    url: format!("{origin}/api/auth/oauth2/authorize?{query}"),
                    request: None,
                };
            }
        }
    }

    fn reauth_for(&self, error: &ApiError) -> Option<fn() -> &'static str> {
        if error.code == "unauthorized" {
            Some(messages::login_device_expired)
        } else {
            self.app_refused(error).then_some(messages::desktop_agents_connect_reauth)
        }
    }

    pub(super) fn request_loaded(&mut self, code: String, result: Result<ConnectRequest>) {
        let reauth = result.as_ref().err().and_then(|error| self.reauth_for(error));
        let Some(consent) = self
            .agents
            .connect
            .consent
            .as_mut()
            .filter(|consent| matches!(&consent.stage, Stage::Loading(c) if *c == code))
        else {
            return;
        };
        match result {
            Ok(request) if consent.browser.is_some() => {
                let url = consent.browser.take().unwrap_or_default();
                consent.stage = Stage::Browser { url, request: Some(request) };
            }
            Ok(request) => {
                consent.agent = request.current_agent.clone();
                consent.name.text = request.suggested_name.clone();
                consent.access = if request.access.is_empty() { "work".into() } else { request.access.clone() };
                consent.days = request.days;
                consent.stage = Stage::Ready(code, request);
            }
            Err(_) if reauth.is_some() => {
                self.agents.connect.consent = None;
                self.agents.connect.reauth = reauth;
            }
            Err(error) => consent.stage = Stage::Failed(error.one_line()),
        }
    }

    fn decide(&mut self, approve: bool, tx: &mut Tx) {
        if self.pending.is_some() {
            return;
        }
        let Some(consent) = &mut self.agents.connect.consent else { return };
        let Stage::Ready(code, _) = &consent.stage else { return };
        consent.error = None;
        let name = consent.name.text.trim();
        let edit = AgentsEdit::Decide {
            code: code.clone(),
            approve,
            agent: consent.agent.clone(),
            // An empty name takes the harness name on the server.
            name: (consent.agent.is_none() && !name.is_empty()).then(|| name.chars().take(crate::text_limits::CONNECTION_NAME).collect()),
            access: consent.access.clone(),
            days: consent.days,
        };
        self.submit(Edit::Agents(edit), Submitted::Agents(super::agents::Action::Decide), tx);
    }

    pub(super) fn decided(&mut self, decided: Decided) {
        if let Some(consent) = &mut self.agents.connect.consent {
            consent.stage = Stage::Done {
                approved: decided.decision == "approved",
                handle: decided.agent.map(|agent| agent.handle),
            };
        }
        self.load_connections();
    }

    /// Shown where the action was: the consent sheet, or the sentence that asks to sign in again.
    pub(super) fn connect_failed(&mut self, error: &ApiError) -> bool {
        if let Some(reauth) = self.reauth_for(error) {
            self.agents.connect.consent = None;
            self.agents.connect.reauth = Some(reauth);
            return true;
        }
        match &mut self.agents.connect.consent {
            Some(consent) => {
                consent.error = Some(error.one_line());
                true
            }
            None => false,
        }
    }

    fn update_connection(&mut self, row: &Connection, change: serde_json::Value, notice: Option<String>, tx: &mut Tx) {
        if self.pending.is_some() {
            return;
        }
        self.submit(
            Edit::Agents(AgentsEdit::Connection { id: row.id.clone(), change }),
            Submitted::Agents(super::agents::Action::Saved { notice, reload: vec![AgentsPage::Connections] }),
            tx,
        );
    }

    fn disconnect(&mut self, id: Option<String>, notice: String, tx: &mut Tx) {
        if self.pending.is_some() {
            return;
        }
        self.submit(
            Edit::Agents(AgentsEdit::Disconnect(id)),
            Submitted::Agents(super::agents::Action::Saved {
                notice: Some(notice),
                reload: vec![AgentsPage::Connections],
            }),
            tx,
        );
    }

    fn save_capabilities(&mut self, tx: &mut Tx) {
        let Some((id, mut items, text)) = self.agents.connect.capabilities.take() else { return };
        let extra = text.text.trim();
        if !extra.is_empty() && items.len() < CAPABILITY_ITEMS {
            items.push(extra.chars().take(CAPABILITY_LENGTH).collect());
        }
        let mut unique = Vec::new();
        for item in items {
            if !unique.contains(&item) {
                unique.push(item);
            }
        }
        let row = Connection { id, ..Connection::default() };
        self.update_connection(&row, json!({"capabilities": unique}), None, tx);
    }

    fn add_capability(&mut self) {
        let Some((_, items, text)) = &mut self.agents.connect.capabilities else { return };
        let item: String = text.text.trim().chars().take(CAPABILITY_LENGTH).collect();
        if !item.is_empty() && !items.contains(&item) && items.len() < CAPABILITY_ITEMS {
            items.push(item);
        }
        text.text.clear();
    }
}

fn line(text: impl Into<String>) -> El {
    label(text.into(), META, text_2()).wrap()
}

/// One segment of a pill-shaped choice, as the list's view switch.
pub fn segment(
    key: &str,
    caption: &str,
    help: &str,
    active: bool,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let mut button = row()
        .key(key)
        .role("button")
        .label(caption)
        .help(help)
        .a11y_selected(active)
        .focusable(true)
        .press_on_return()
        .h(28.0)
        .px(10.0)
        .center_y()
        .radius(999.0)
        .hover_fill(fill_1())
        .on_press_tx(press)
        .child(label(caption, META_STRONG, if active { text_1() } else { text_2() }));
    if active {
        button = lit(button.fill(contrast().alpha(0.06)));
    }
    button
}

pub fn segments(children: Vec<El>) -> El {
    row()
        .padding(2.0)
        .gap(2.0)
        .radius(999.0)
        .fill(shade(0.3))
        .border(1.0, line_color())
        .children(children)
}

fn line_color() -> Color {
    theme::line()
}

/// The connect panel stays at the top as the list grows.
pub fn hero(state: &State) -> El {
    let connect = &state.agents.connect;
    let copied = state.agents.copied.as_ref().is_some_and(|(id, _)| id == "copy-prompt");
    let caption = if copied {
        messages::agents_connect_copied()
    } else {
        messages::agents_connect_copy()
    };
    let button = theme::chrome_face(state.art.as_ref(), 220.0, 40.0)
        .key("copy-prompt")
        .role("button")
        .label(caption)
        .focusable(true)
        .press_on_return()
        .focus_ring(2.0, 3.0, strom().alpha(0.8))
        .press_scale(0.965)
        .disabled(state.connect_prompt().is_none())
        .on_press_tx(State::copy_connect_prompt)
        .child(label(caption, STRONG, on_chrome()));
    let reauth = connect.reauth.map(|sentence| {
        col()
            .key("agents-reauth")
            .items_center()
            .gap(8.0)
            .child(label(sentence(), META, glut()).wrap().max_w(460.0).role("status"))
            .child(ghost("agents-sign-in-again", messages::agents_connect_sign_in_again(), None, |s, tx| s.sign_out(tx)))
    });
    let enter = ghost("enter-code", messages::agents_connect_enter_code(), None, |s, tx| s.enter_code(tx))
        .disabled(connect.consent.is_some());
    let link = state.origin().map(|origin| format!("{origin}/a"));
    tile(col().w_full().items_center().padding(22.0).gap(12.0).radius(24.0))
        .key("connect-hero")
        .border_sides([0.0, 0.0, 0.0, 2.0], hex(SCHIMMER[1]))
        .child(label(messages::agents_connect_title(), PANEL, text_1()))
        .child(
            label(
                messages::agents_connect_instructions(),
                BODY,
                text_2(),
            )
            .max_w(460.0)
            .wrap(),
        )
        .child(button)
        .children(reauth)
        .child(
            col()
                .items_center()
                .gap(6.0)
                .max_w(460.0)
                .child(line(messages::agents_connect_share_link()))
                .children(link.map(|link| label(link, MONO, text_1()).key("generic-link")))
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(label(messages::agents_connect_code_question(), META, text_2()))
                        .child(enter),
                ),
        )
}

/// The approval sheet: the code, then who, what and how long, then approve or decline.
pub fn consent(state: &State) -> Option<El> {
    let consent = state.agents.connect.consent.as_ref()?;
    let close = ghost("consent-close", messages::common_close(), None, |s, tx| {
        s.agents.connect.consent = None;
        tx.focus("enter-code", true);
    });
    let mut sheet = tile(col().w_full().padding(18.0).gap(12.0).radius(22.0)).key("consent");
    let error = consent.error.as_deref().map(|error| label(error, META, glut()).wrap().role("status"));
    sheet = match &consent.stage {
        Stage::Entering | Stage::Loading(_) => sheet
            .child(label(messages::desktop_agents_connect_connect_agent(), TITLE, text_1()))
            .child(line(messages::desktop_agents_connect_enter_agent_code_or_link()))
            .child(
                input(&consent.code, "consent-code", messages::desktop_agents_connect_code_or_link(), "ABCD-EFGH") // i18n-ignore: example only shows approval code syntax
                    .on_edit(|s: &mut State| &mut s.agents.connect.consent.as_mut().unwrap().code)
                    .on_submit(State::submit_code),
            )
            .children(error)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .justify_end()
                    .child(close)
                    .child(
                        ghost("consent-next", messages::desktop_agents_connect_next(), None, State::submit_code)
                            .disabled(matches!(consent.stage, Stage::Loading(_))),
                    ),
            ),
        Stage::Browser { url, request } => {
            let url = url.clone();
            let who = request
                .as_ref()
                .and_then(|request| request.client_name.as_deref())
                .unwrap_or(messages::desktop_agents_connect_an_agent());
            let mut sheet = sheet
                .child(label(messages::desktop_agents_connect_confirm_browser(), TITLE, text_1()))
                .child(line(messages::desktop_agents_connect_browser_explanation(who)));
            if let Some(request) = request {
                let claimed = request
                    .verified_host
                    .as_ref()
                    .map_or(messages::desktop_agents_connect_unverified_sender().into(), |host| messages::desktop_agents_connect_verified_sender(host));
                sheet = sheet.child(line(messages::desktop_agents_connect_sender(claimed)));
            }
            sheet.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .justify_end()
                    .child(close)
                    .child(ghost("consent-browser", messages::desktop_agents_connect_confirm_browser(), None, move |s, tx| {
                        s.open_url(&url, tx);
                        s.agents.connect.consent = None;
                    })),
            )
        }
        Stage::Failed(message) => sheet
            .child(label(messages::desktop_agents_connect_cannot_connect(), TITLE, text_1()))
            .child(line(message.clone()))
            .child(row().w_full().justify_end().child(close)),
        Stage::Done { approved, handle } => sheet
            .child(label(if *approved { messages::desktop_agents_connect_connected() } else { messages::desktop_agents_connect_declined() }, TITLE, text_1()))
            .child(line(if *approved {
                messages::desktop_agents_connect_agent_now_working(handle.as_deref().unwrap_or("agent"))
            } else {
                messages::desktop_agents_connect_no_access().into()
            }))
            .child(row().w_full().justify_end().child(close)),
        Stage::Ready(code, request) if request.status != "pending" => sheet
            .child(label(messages::desktop_agents_connect_already_decided(), TITLE, text_1()))
            .child(line(messages::desktop_agents_connect_request_decided(&request.status)))
            .child(label(messages::desktop_agents_connect_code(code), META, text_3()))
            .child(row().w_full().justify_end().child(close)),
        Stage::Ready(code, request) => {
            let claimed = request
                .verified_host
                .as_ref()
                .map_or(messages::desktop_agents_connect_unverified_sender().into(), |host| messages::desktop_agents_connect_verified_sender(host));
            let mut facts = col()
                .gap(4.0)
                .child(line(messages::desktop_agents_connect_sender(claimed)));
            if let Some(at) = ago(request.requested_at.as_deref()) {
                facts = facts.child(line(match request.ip.as_deref() {
                    Some(ip) => messages::desktop_agents_connect_requested_from(ip, &at),
                    None => messages::desktop_agents_connect_requested(&at),
                }));
            }
            let shown = if code.len() > 4 { format!("{}-{}", &code[..4], &code[4..]) } else { code.clone() };
            facts = facts.child(line(messages::desktop_agents_connect_shown_code(shown)));
            if let Some(data) = &state.model.data {
                facts = facts.child(line(messages::desktop_agents_connect_for_person(&data.me.name)));
            }
            if request.replacement_agent.is_some() && consent.agent == request.replacement_agent {
                facts = facts.child(line(messages::agents_connect_replaces_connection()));
            }
            let mut who = col()
                .gap(6.0)
                .child(label(messages::desktop_agents_connect_who(), META_STRONG, text_1()))
                .child(super::time::checkbox("consent-new-agent", messages::desktop_agents_connect_new_agent(), consent.agent.is_none(), |s, _| {
                    if let Some(consent) = &mut s.agents.connect.consent {
                        consent.agent = None;
                    }
                }));
            if consent.agent.is_none() {
                who = who.child(
                    input(&consent.name, "consent-name", messages::desktop_agents_connect_agent_name(), &request.suggested_name)
                        .max_len(crate::text_limits::CONNECTION_NAME)
                        .on_edit(|s: &mut State| &mut s.agents.connect.consent.as_mut().unwrap().name),
                );
            }
            for agent in &request.agents {
                let handle = agent.handle.clone();
                who = who.child(super::time::checkbox(
                    &format!("consent-agent-{}", agent.handle),
                    &format!("{} @{}", agent.name, agent.handle),
                    consent.agent.as_deref() == Some(agent.handle.as_str()),
                    move |s, _| {
                        if let Some(consent) = &mut s.agents.connect.consent {
                            consent.agent = Some(handle.clone());
                        }
                    },
                ));
            }
            let mut access = col().gap(6.0).child(label(messages::desktop_agents_connect_agent_access(), META_STRONG, text_1()));
            for level in ACCESS_LEVELS {
                let (title, detail, _) = access_label(level);
                access = access.child(
                    col()
                        .gap(2.0)
                        .child(super::time::checkbox(
                            &format!("consent-access-{level}"),
                            title,
                            consent.access == level,
                            move |s, _| {
                                if let Some(consent) = &mut s.agents.connect.consent {
                                    consent.access = level.into();
                                }
                            },
                        ))
                        .child(label(detail, META, text_2()).wrap().pl(32.0)),
                );
            }
            let spans = SPANS
                .iter()
                .map(|(days, caption)| {
                    let days = *days;
                    let caption = caption();
                    segment(
                        &format!("consent-days-{}", days.map_or("none".into(), |d| d.to_string())),
                        caption,
                        caption,
                        consent.days == days,
                        move |s, _| {
                            if let Some(consent) = &mut s.agents.connect.consent {
                                consent.days = days;
                            }
                        },
                    )
                })
                .collect();
            sheet
                .child(label(messages::desktop_agents_connect_connect_question(), TITLE, text_1()))
                .child(
                    label(
                        messages::desktop_agents_connect_wants_access(request.client_name.as_deref().unwrap_or(messages::desktop_agents_connect_unnamed_agent())),
                        BODY,
                        text_1(),
                    )
                    .wrap(),
                )
                .child(facts)
                .child(
                    label(
                        messages::desktop_agents_connect_approval_warning(),
                        META,
                        bernstein(),
                    )
                    .wrap(),
                )
                .child(who)
                .child(access)
                .child(col().gap(6.0).child(label(messages::desktop_agents_connect_how_long(), META_STRONG, text_1())).child(segments(spans)))
                .children(error)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .justify_end()
                        .child(close)
                        .child(
                            ghost("consent-decline", messages::desktop_agents_connect_decline(), None, |s, tx| s.decide(false, tx))
                                .disabled(state.pending.is_some()),
                        )
                        .child(
                            ghost("consent-approve", messages::desktop_agents_connect_connect(), None, |s, tx| s.decide(true, tx))
                                .disabled(state.pending.is_some()),
                        ),
                )
                .child(label(messages::desktop_agents_connect_manage_help(), META, text_3()))
        }
    };
    Some(sheet)
}

fn capabilities(state: &State, conn: &Connection, editable: bool) -> El {
    if let Some((id, items, text)) = &state.agents.connect.capabilities {
        if *id == conn.id {
            let mut chips = super::agents::wrap_row();
            for item in items {
                let remove = item.clone();
                let caption = capability_caption(item, crate::i18n::lang());
                chips = chips.child(ghost(&format!("capability-{item}"), &format!("{caption} ×"), None, move |s, _| {
                    if let Some((_, items, _)) = &mut s.agents.connect.capabilities {
                        items.retain(|other| *other != remove);
                    }
                }));
            }
            for (id, caption) in open_suggestions(items, crate::i18n::lang()) {
                let add = id.to_owned();
                chips = chips.child(ghost(&format!("suggest-{id}"), &format!("+ {caption}"), None, move |s, _| {
                    if let Some((_, items, _)) = &mut s.agents.connect.capabilities {
                        if items.len() < CAPABILITY_ITEMS {
                            items.push(add.clone());
                        }
                    }
                }));
            }
            return col()
                .w_full()
                .gap(6.0)
                .child(chips)
                .child(
                    input(text, "capability-text", messages::desktop_agents_connect_capability(), messages::desktop_agents_connect_capability())
                        .max_len(CAPABILITY_LENGTH)
                        .on_edit(|s: &mut State| &mut s.agents.connect.capabilities.as_mut().unwrap().2)
                        .on_submit(|s: &mut State, _| s.add_capability()),
                )
                .child(
                    row()
                        .gap(8.0)
                        .justify_end()
                        .child(ghost("capabilities-cancel", messages::desktop_agents_connect_cancel(), None, |s, _| {
                            s.agents.connect.capabilities = None
                        }))
                        .child(ghost("capabilities-save", messages::settings_save(), None, State::save_capabilities)),
                );
        }
    }
    let mut chips = super::agents::wrap_row();
    if conn.capabilities.is_empty() {
        chips = chips.child(label(messages::desktop_agents_connect_no_capabilities(), META, text_3()));
    }
    for item in &conn.capabilities {
        chips = chips.child(chip(label(capability_caption(item, crate::i18n::lang()), META, text_1())));
    }
    if editable {
        let (id, items) = (conn.id.clone(), conn.capabilities.clone());
        chips = chips.child(
            ghost(&format!("capabilities-{}", conn.id), messages::desktop_agents_connect_edit(), None, move |s, tx| {
                s.agents.connect.capabilities = Some((id.clone(), items.clone(), TextEdit::default()));
                tx.focus("capability-text", true);
            })
            .label(messages::desktop_agents_connect_edit_capabilities(&conn.agent))
            .disabled(state.agents.connect.capabilities.is_some()),
        );
    }
    chips
}

/// Everything connected: who, from where, since when, last use and access, each changeable.
pub fn connections(state: &State, no_agent_tokens: bool) -> El {
    let mut list = col().key("connections").w_full().gap(8.0);
    let rows = match &state.agents.connect.connections {
        Some(Ok(rows)) => rows,
        Some(Err(error)) => return list.child(label(error.one_line(), META, glut()).wrap()),
        None => return list.child(line(messages::desktop_agents_connect_load_connections())),
    };
    if rows.is_empty() {
        return if no_agent_tokens {
            list.child(line(messages::agents_connect_nothing_connected()))
        } else {
            list
        };
    }
    let me = state.model.data.as_ref().map(|data| (data.me.handle.clone(), data.me.role == "owner"));
    let (me, owner) = me.unwrap_or_default();
    for conn in rows {
        let editable = conn.owner == me || owner;
        let mut facts = Vec::new();
        if let Some(host) = &conn.verified_host {
            facts.push(host.clone());
        }
        facts.push(messages::desktop_agents_connect_connected_when(ago(Some(&conn.created_at)).unwrap_or_default()));
        facts.push(ago(conn.last_used_at.as_deref()).map_or_else(
            || messages::desktop_agents_connect_never_used().into(),
            |at| messages::desktop_agents_connect_last_used(at),
        ));
        if let Some(expires) = &conn.expires_at {
            facts.push(messages::desktop_agents_connect_expires(short_date(expires)));
        }
        if conn.owner != me {
            facts.push(messages::desktop_agents_connect_by_agent(&conn.owner));
        }
        let meta = facts.join(" · ");
        let shown = state
            .agents
            .connect
            .saving
            .as_ref()
            .filter(|(id, _)| *id == conn.id)
            .map(|(_, level)| level.clone())
            .or_else(|| conn.access.clone())
            .unwrap_or_default();
        let saving = state.agents.connect.saving.as_ref().is_some_and(|(id, _)| *id == conn.id);
        let levels = ACCESS_LEVELS
            .iter()
            .map(|level| {
                let (title, detail, short) = access_label(level);
                let target = conn.clone();
                let level = *level;
                segment(
                    &format!("access-{}-{level}", conn.id),
                    short,
                    detail,
                    shown == level,
                    move |s, tx| {
                        let current = s.agents.connect.saving.is_some();
                        if current || target.access.as_deref() == Some(level) {
                            return;
                        }
                        s.agents.connect.saving = Some((target.id.clone(), level.into()));
                        s.update_connection(
                            &target,
                            json!({"access": level}),
                            Some(format!("@{}: {title}", target.agent)),
                            tx,
                        );
                    },
                )
                .disabled(saving || !editable)
            })
            .collect();
        let anyone = conn.work_from == "anyone";
        let target = conn.clone();
        let work_from = super::time::checkbox(
            &format!("work-from-{}", conn.id),
            messages::desktop_agents_connect_starts_others(),
            anyone,
            move |s, tx| {
                let next = if anyone { "owner" } else { "anyone" };
                let notice = if anyone {
                    messages::desktop_agents_connect_start_only_yours(&target.agent)
                } else {
                    messages::desktop_agents_connect_start_others_too(&target.agent)
                };
                s.update_connection(&target, json!({"workFrom": next}), Some(notice), tx);
            },
        );
        let target = conn.clone();
        let item = tile(col().w_full().padding(12.0).gap(8.0).radius(16.0))
            .key(format!("connection-{}", conn.id))
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .child(label(conn.client.as_deref().unwrap_or(&conn.agent_name), META_STRONG, text_1()).wrap())
                    .child(label(format!("@{}", conn.agent), MONO, text_2())),
            )
            .child(line(meta))
            .children(conn.wake_status.as_deref().map(|state| line(messages::agents_connect_wake_mode(state))))
            .children(conn.sessions.iter().map(|session| {
                let activity = messages::agents_connect_session(
                    &session.harness,
                    &session.machine,
                    &session.last_seen,
                    &session.state,
                );
                let id: String = session.session.chars().take(12).collect();
                col()
                    .child(line(format!("{activity} · {id}")))
                    .children(session.task_num.map(|n| line(format!("Z-{n}"))))
                    .children(session.wakes.iter().map(|wake| {
                        let mut summary = messages::agents_connect_wake(
                            &wake.at, &wake.kind, wake.reason_code.as_ref().unwrap_or(&wake.status),
                        );
                        if let Some(reason) = &wake.output_path {
                            summary.push_str(" · ");
                            summary.push_str(reason);
                        }
                        line(summary)
                    }))
            }))
            .children(conn.hooks.iter().filter_map(|(harness, state)| {
                hook_note(state).map(|note| {
                    label(format!("{}: {note}", hook_harness(harness)), META, text_1())
                        .wrap()
                        .key(format!("hooks-{}-{harness}", conn.id))
                })
            }))
            .child(capabilities(state, conn, editable))
            .children(editable.then_some(work_from))
            .children([
                ("wakeEnabled", messages::agents_connect_machine_wakes(), conn.wake_enabled),
                ("agentWakeEnabled", messages::agents_connect_agent_wakes(), conn.agent_wake_enabled),
            ].into_iter().filter(|_| conn.owner == me).map(|(field, title, enabled)| {
                let target = conn.clone();
                let enabled = enabled.unwrap_or(true);
                super::time::checkbox(&format!("{field}-{}", conn.id), title, enabled, move |s, tx| {
                    s.update_connection(&target, json!({(field): !enabled}), None, tx);
                })
            }))
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(segments(levels))
                    .child(el().grow(1.0))
                    .children(editable.then(|| {
                        ghost(&format!("disconnect-{}", conn.id), messages::desktop_agents_connect_disconnect(), None, move |s, tx| {
                            s.disconnect(Some(target.id.clone()), messages::desktop_agents_connect_agent_disconnected(&target.agent), tx)
                        })
                        .disabled(state.pending.is_some())
                    })),
            );
        list = list.child(item);
    }
    let mine = rows.iter().filter(|conn| conn.owner == me).count();
    if mine > 1 {
        let armed = state.agents.connect.armed_all.is_some();
        list = list.child(
            row().child(
                ghost(
                    "disconnect-all",
                    &if armed { messages::desktop_agents_connect_confirm_disconnect_all(mine) } else { messages::desktop_agents_connect_disconnect_all().into() },
                    None,
                    |s, tx| {
                        if s.agents.connect.armed_all.take().is_some() {
                            s.disconnect(None, messages::desktop_agents_connect_disconnected_all().into(), tx);
                        } else {
                            let at = tx.clock() + 4.0;
                            s.agents.connect.armed_all = Some(at);
                            tx.wake_at_key(ARM_WAKE, at);
                        }
                    },
                )
                .on_focus_change(|s: &mut State, focused, _| {
                    if !focused {
                        s.agents.connect.armed_all = None;
                    }
                })
                .disabled(state.pending.is_some()),
            ),
        );
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_typed_as_on_the_web() {
        assert_eq!(clean_code(" abcd-efgh "), "ABCDEFGH");
        assert_eq!(clean_code("ab"), "AB");
    }

    #[test]
    fn a_pasted_link_is_a_code_or_a_browser_authorization() {
        assert_eq!(entered("abcd-efgh"), Entered::Code("ABCDEFGH".into()));
        assert_eq!(
            entered("https://zack.example.test/verbinden?user_code=ABCD-EFGH"),
            Entered::Code("ABCDEFGH".into())
        );
        assert_eq!(
            entered(" https://zack.example.test/verbinden?client_id=x&scope=zack%3Awork&exp=9&sig=a%2Bb#top "),
            Entered::Authorization("client_id=x&scope=zack%3Awork&exp=9&sig=a%2Bb".into())
        );
        assert_eq!(
            entered("https://zack.example.test/api/auth/oauth2/authorize?response_type=code&client_id=x"),
            Entered::Authorize("response_type=code&client_id=x".into())
        );
        assert_eq!(decoded("a%2Bb+c%3"), "a+b c%3");
    }

    #[test]
    fn dates_read_as_the_server_writes_them() {
        // Rows come back as Postgres writes timestamps, results of a write as ISO.
        assert_eq!(short_date("2026-12-09 12:41:33.123+00"), "9. Dez.");
        assert_eq!(short_date("2026-03-02T12:00:00.000Z"), "2. März");
        assert_eq!(short_date("gestern"), "");
    }
}
