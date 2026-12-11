use crate::i18n::messages;
use super::*;
use crate::api::agents::*;

pub(super) fn seed_tokens() -> Vec<(Option<String>, Token)> {
    vec![(
        None,
        Token {
            id: "demo-token".into(),
            name: messages::desktop_mock_agents_desktop_token_name().into(),
            prefix: "demo_desktop".into(),
            last_used_at: Some(Utc::now().to_rfc3339()),
        },
    )]
}

/// Connections, machines, invitations and the AI budget of `--mock`.
pub(super) struct MockAgents {
    connections: Vec<Connection>,
    workers: Vec<Worker>,
    defaults: WorkerDefaults,
    delivery: Vec<DeliverySetting>,
    budget: f64,
    invitations: Vec<Invitation>,
}

fn ago(minutes: i64) -> String {
    (Utc::now() - chrono::Duration::minutes(minutes)).to_rfc3339()
}

impl MockAgents {
    pub(super) fn seed() -> Self {
        Self {
            connections: vec![Connection {
                id: "connection-1".into(),
                agent: "claude-toni".into(),
                agent_name: "Claude (Toni)".into(), // i18n-ignore: fixture names, code snippets or command output
                owner: "toni".into(),
                client: Some(messages::desktop_mock_agents_claude_on_device().into()),
                verified_host: None,
                access: Some("work".into()),
                created_at: ago(60 * 26),
                last_used_at: Some(ago(4)),
                expires_at: None,
                capabilities: vec![messages::desktop_agents_api_shell_capability().into(), messages::desktop_agents_api_coding_capability().into()],
                work_from: "owner".into(),
                sessions: vec![],
                wake_status: Some("active".into()),
                wake_enabled: Some(true),
                agent_wake_enabled: Some(true),
                hooks: vec![("claude-code".into(), "ready".into())],
            }],
            workers: vec![Worker {
                id: "worker-1".into(),
                agent_id: "claude-toni".into(),
                handle: "claude-toni".into(),
                machine: "testbox".into(),
                platform: "linux".into(),
                version: super::MOCK_VERSION.into(),
                harnesses: vec!["claude".into(), "codex".into()],
                concurrency: 1,
                daily_cap: 20,
                allowed_directories: 2,
                online_since: ago(90),
                last_seen: ago(0),
                state: "ready".into(),
                online: true,
                controls: true,
                tasks: vec![],
                ..Worker::default()
            }],
            defaults: WorkerDefaults {
                personal: Some(RunPreference {
                    agent_id: "claude-toni".into(),
                    worker_id: None,
                    harness: "claude".into(),
                    model: None,
                    effort: None,
                }),
                workspace: None,
            },
            delivery: vec![DeliverySetting { agent: "claude-toni".into(), delivery: None }],
            budget: 20.0,
            invitations: vec![Invitation {
                id: "invitation-1".into(),
                email: "neu@example.test".into(),
                invited_by: Some("toni".into()),
                issued_at: ago(60 * 30),
                delivery: "sent".into(),
                expired: false,
            }],
        }
    }

    pub(super) fn set_connection_count(&mut self, data: &mut Snapshot, count: usize) {
        if count == 0 {
            self.connections.clear();
            data.actors.retain(|actor| actor.kind != "agent");
            return;
        }
        let template = self.connections[0].clone();
        for number in 2..=count {
            let handle = format!("agent-{number}-toni");
            let name = messages::desktop_mock_agents_numbered_agent(number);
            let mut connection = Connection {
                id: format!("connection-{number}"),
                agent: handle.clone(),
                agent_name: name.clone(),
                client: Some(messages::desktop_mock_agents_on_device(&name)),
                ..template.clone()
            };
            if number == 2 {
                connection.client = Some(messages::desktop_mock_agents_on_device("Codex"));
                connection.hooks = vec![("codex".into(), "review".into())];
                connection.wake_status = Some("hooks_untrusted".into());
            }
            self.connections.push(connection);
            data.actors.push(Actor {
                id: handle.clone(),
                handle,
                name,
                kind: "agent".into(),
                owner_id: Some(data.me.id.clone()),
                ..Actor::default()
            });
        }
    }

    fn ai(&self) -> AiSettings {
        let spent = 3.42;
        AiSettings {
            budget_usd: self.budget,
            spent_usd: spent,
            state: if spent >= self.budget { "stopped".into() } else { "ok".into() },
            problem: Some(messages::desktop_mock_agents_provider_quota().into()),
            problem_code: None,
            tiers: vec![
                AiTier { tier: "fast".into(), label: messages::server_ai_tier_fast().into(), name: "Claude Haiku 5.5".into(), pinned: None }, // i18n-ignore: fixture names, code snippets or command output
                AiTier {
                    tier: "smart".into(),
                    label: messages::desktop_mock_agents_thorough().into(),
                    name: "Claude Sonnet 5.5".into(), // i18n-ignore: fixture names, code snippets or command output
                    pinned: Some("claude-sonnet-5-5".into()),
                },
            ],
            jobs: vec![
                AiJob { job: "extract".into(), label: messages::desktop_mock_agents_tasks_from_notes().into(), calls: 41, spent_usd: 2.9 },
                AiJob { job: "memory".into(), label: messages::desktop_mock_agents_maintain_memory().into(), calls: 12, spent_usd: 0.52 },
                AiJob { job: "idle".into(), label: messages::desktop_mock_agents_unused().into(), calls: 0, spent_usd: 0.0 },
            ],
        }
    }
}

impl Mock {
    pub(super) fn load_agents(&self, page: &AgentsPage) -> Result<AgentsData> {
        let origin = "https://zack.farnquadrat.example";
        Ok(match page {
            AgentsPage::Prompt(language) => AgentsData::Prompt(
                crate::i18n::messages::agents_connect_prompt_in(*language, origin),
            ),
            AgentsPage::Setup => AgentsData::Setup(
                format!("`{origin}/mcp`\n`{origin}/mcp/readonly`\n`curl -fsSL {origin}/install.sh | sh`\n`irm {origin}/install.ps1 | iex`"), // i18n-ignore: fixture names, code snippets or command output
            ),
            AgentsPage::Recent => AgentsData::Recent(self.history.iter()
                .filter(|event| event.actor_kind.as_deref() == Some("agent")).take(6).cloned().collect()),
            AgentsPage::Tokens(actor) => AgentsData::Tokens(self.agent_tokens.iter()
                .filter(|(owner, _)| owner == actor).map(|(_, token)| token.clone()).collect()),
            AgentsPage::Connections => AgentsData::Connections(self.agents.connections.clone()),
            AgentsPage::Workers => AgentsData::Workers(self.agents.workers.clone()),
            AgentsPage::Defaults => AgentsData::Defaults(self.agents.defaults.clone()),
            AgentsPage::Delivery => AgentsData::Delivery(self.agents.delivery.clone()),
            AgentsPage::Ai => AgentsData::Ai(self.agents.ai()),
            AgentsPage::Invitations => AgentsData::Invitations(Invitations {
                language: "de".into(),
                invitations: self.agents.invitations.clone(),
            }),
            AgentsPage::RunOutput(_) => AgentsData::RunOutput(
                "$ cargo test\n   Compiling zack-desktop\n    Finished in 41s\ntest result: ok. 212 passed".into(), // i18n-ignore: fixture names, code snippets or command output
            ),
            AgentsPage::Authorization(query) => {
                if !query.split('&').any(|pair| pair.starts_with("sig=")) {
                    return Err(ApiError::local(messages::desktop_mock_agents_request_expired()));
                }
                AgentsData::Request(ConnectRequest {
                    client_name: Some("Claude Desktop".into()), // i18n-ignore: fixture names, code snippets or command output
                    verified_host: Some("claude.ai".into()),
                    status: "pending".into(),
                    ..ConnectRequest::default()
                })
            }
            AgentsPage::Request(code) => {
                if code.len() != 8 {
                    return Err(ApiError::local(messages::desktop_mock_agents_request_gone()));
                }
                let replacement = (code == "REPLACE1").then(|| "claude-toni".to_owned());
                AgentsData::Request(ConnectRequest {
                    client_name: Some(messages::desktop_mock_agents_codex_on_device().into()),
                    verified_host: None,
                    requested_at: Some(ago(1)),
                    ip: Some("192.0.2.10".into()),
                    status: "pending".into(),
                    suggested_name: "Codex".into(),
                    agents: vec![RequestAgent { handle: "claude-toni".into(), name: "Claude (Toni)".into() }], // i18n-ignore: fixture names, code snippets or command output
                    current_agent: replacement.clone(),
                    replacement_agent: replacement,
                    access: "work".into(),
                    days: Some(90),
                })
            }
        })
    }

    pub(super) fn edit_agents(&mut self, edit: AgentsEdit) -> Result<Outcome> {
        let mut outcome = Outcome::default();
        match edit {
            AgentsEdit::Autonomy(preset) => {
                self.data.me.autonomy_preset = Some(preset.into());
                if let Some(person) = self.data.actors.iter_mut().find(|row| row.id == self.data.me.id) {
                    person.autonomy_preset = Some(preset.into());
                }
            }
            AgentsEdit::ActionPolicy { agent, kind, mode } => {
                let actor = self.data.actors.iter_mut().find(|row| row.handle == agent && row.owner_id.as_deref() == Some(self.data.me.id.as_str()))
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_agents_owned_agent_not_found()))?;
                actor.action_policy.get_or_insert_with(Default::default).insert(kind.into(), mode.into());
            }
            AgentsEdit::Capability { agent, profile } => {
                if profile.allowed.iter().any(|tag| !profile.tags.contains(tag)) {
                    return Err(ApiError::local(messages::desktop_mock_agents_approval_needs_tag()));
                }
                let actor = self.data.actors.iter_mut().find(|row| row.handle == agent && row.owner_id.as_deref() == Some(self.data.me.id.as_str()))
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_agents_owned_agent_not_found()))?;
                actor.capability_profile = Some(profile);
            }
            AgentsEdit::Create { handle, name } => {
                if self.data.actors.iter().any(|actor| actor.handle == handle) {
                    return Err(ApiError::local(messages::desktop_mock_agents_handle_taken()));
                }
                self.data.actors.push(Actor {
                    id: handle.clone(),
                    name: if name.is_empty() {
                        handle.clone()
                    } else {
                        name
                    },
                    handle,
                    kind: "agent".into(),
                    owner_id: Some(self.data.me.id.clone()),
                    ..Actor::default()
                });
            }
            AgentsEdit::Token { actor, name } => {
                self.next += 1;
                self.agent_tokens.push((
                    actor,
                    Token {
                        id: format!("demo-token-{}", self.next),
                        name,
                        prefix: "demo_new".into(),
                        last_used_at: None,
                    },
                ));
                outcome.fresh_token = Some(FreshToken {
                    token: messages::desktop_mock_agents_demo_token().into(),
                });
            }
            AgentsEdit::Revoke { id } => self.agent_tokens.retain(|(_, token)| token.id != id),
            AgentsEdit::Connection { id, change } => {
                let row = self.agents.connections.iter_mut().find(|row| row.id == id)
                    .ok_or_else(|| ApiError::local(messages::desktop_mock_agents_connection_gone()))?;
                if let Some(access) = change["access"].as_str() {
                    row.access = Some(access.into());
                }
                if let Some(from) = change["workFrom"].as_str() {
                    row.work_from = from.into();
                }
                if let Some(items) = change["capabilities"].as_array() {
                    row.capabilities = items.iter().filter_map(|item| item.as_str().map(Into::into)).collect();
                }
            }
            AgentsEdit::Disconnect(id) => match id {
                Some(id) => self.agents.connections.retain(|row| row.id != id),
                None => self.agents.connections.retain(|row| row.owner != self.data.me.handle),
            },
            AgentsEdit::Worker { id, state } => {
                if let Some(worker) = self.agents.workers.iter_mut().find(|worker| worker.id == id) {
                    worker.state = state;
                }
            }
            AgentsEdit::Default { scope, selection } => {
                let pref = selection.map(|selection| RunPreference {
                    agent_id: selection["agent"].as_str().unwrap_or_default().into(),
                    worker_id: None,
                    harness: selection["harness"].as_str().unwrap_or_default().into(),
                    model: selection["model"].as_str().map(Into::into),
                    effort: selection["effort"].as_str().map(Into::into),
                });
                if scope == "workspace" {
                    self.agents.defaults.workspace = pref;
                } else {
                    self.agents.defaults.personal = pref;
                }
            }
            AgentsEdit::Delivery { agent, mode, destination, slack_user } => {
                let delivery = (mode != "runner").then(|| Delivery { mode, destination, slack_user });
                match self.agents.delivery.iter_mut().find(|row| row.agent == agent) {
                    Some(row) => row.delivery = delivery,
                    None => self.agents.delivery.push(DeliverySetting { agent, delivery }),
                }
            }
            AgentsEdit::AiBudget(budget) => self.agents.budget = budget,
            AgentsEdit::Invite { email, .. } => {
                self.next += 1;
                self.agents.invitations.push(Invitation {
                    id: format!("invitation-{}", self.next),
                    email,
                    invited_by: Some(self.data.me.handle.clone()),
                    issued_at: Utc::now().to_rfc3339(),
                    delivery: "sent".into(),
                    expired: false,
                });
            }
            AgentsEdit::InviteResend(email) => {
                if let Some(invitation) = self.agents.invitations.iter_mut().find(|i| i.email == email) {
                    invitation.issued_at = Utc::now().to_rfc3339();
                    invitation.expired = false;
                }
            }
            AgentsEdit::InviteWithdraw(email) => self.agents.invitations.retain(|i| i.email != email),
            AgentsEdit::Decide { approve, agent, name, .. } => {
                let handle = agent.unwrap_or_else(|| {
                    slug(name.as_deref().unwrap_or("Codex"))
                });
                outcome.agents = Some(AgentsReply::Decided(Decided {
                    decision: if approve { "approved".into() } else { "declined".into() },
                    agent: approve.then(|| RequestAgent { handle, name: String::new() }),
                }));
            }
        }
        Ok(outcome)
    }
}

fn slug(name: &str) -> String {
    crate::views::agents::slugify(name, |_| false)
}
