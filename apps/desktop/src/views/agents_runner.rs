//! The runner area as on the web's Agents page: machines (`worker.list`,
//! `worker.control`), the default for agent tasks (`worker.defaults`,
//! `worker.set-default`), an agent's delivery (`worker.delivery-settings`,
//! `worker.delivery`) and the owner's background AI (`ai.settings`).
use crate::i18n::messages;
use super::*;
use crate::{
    Submitted,
    api::{Edit, Page, Result, agents::*},
};
use serde_json::json;

const HARNESSES: [&str; 4] = ["claude", "codex", "gemini", "t3"];

pub struct DefaultForm {
    pub scope: String,
    pub agent: Option<String>,
    pub harness: TextEdit,
    pub model: TextEdit,
    pub effort: TextEdit,
}

pub struct DeliveryForm {
    pub agent: String,
    pub mode: String,
    pub destination: TextEdit,
    pub slack_user: TextEdit,
}

#[derive(Default)]
pub struct Runner {
    pub workers: Option<Result<Vec<Worker>>>,
    pub defaults: Option<Result<WorkerDefaults>>,
    pub delivery: Option<Result<Vec<DeliverySetting>>>,
    pub ai: Option<Result<AiSettings>>,
    pub default_form: Option<DefaultForm>,
    pub delivery_form: Option<DeliveryForm>,
    /// A machine whose "Trennen" waits for its confirmation.
    pub confirm: Option<String>,
    /// The budget being typed; None shows the saved one.
    pub budget: Option<TextEdit>,
}

fn text(value: &str) -> TextEdit {
    let mut edit = TextEdit::default();
    edit.text = value.into();
    edit
}

/// Keep the runner's German currency spacing while using the shared number formatter.
pub fn money(usd: f64) -> String {
    crate::api::time::format_money((usd * 100.0).round() as i64, Some("USD")).replace('\u{00a0}', " ") // i18n-ignore: ISO currency code
}

impl State {
    pub fn load_runner(&mut self) {
        if self.area_on("runner") {
            for page in [AgentsPage::Workers, AgentsPage::Defaults, AgentsPage::Delivery] {
                self.load(Page::Agents(page));
            }
        }
        if self.model.data.as_ref().is_some_and(|data| data.me.role == "owner") {
            self.load(Page::Agents(AgentsPage::Ai));
        }
    }

    fn runner_write(&mut self, edit: AgentsEdit, notice: Option<String>, reload: AgentsPage, tx: &mut Tx) {
        if self.pending.is_some() {
            return;
        }
        self.submit(
            Edit::Agents(edit),
            Submitted::Agents(super::agents::Action::Saved { notice, reload: vec![reload] }),
            tx,
        );
    }

    fn control_worker(&mut self, id: &str, state: &str, tx: &mut Tx) {
        if state == "disconnected" && self.agents.runner.confirm.as_deref() != Some(id) {
            self.agents.runner.confirm = Some(id.into());
            return;
        }
        self.agents.runner.confirm = None;
        self.runner_write(
            AgentsEdit::Worker { id: id.into(), state: state.into() },
            None,
            AgentsPage::Workers,
            tx,
        );
    }

    fn current_default(&self) -> Option<&RunPreference> {
        let Some(Ok(defaults)) = &self.agents.runner.defaults else { return None };
        defaults.personal.as_ref().or(defaults.workspace.as_ref())
    }

    fn handle_of(&self, id: &str) -> Option<String> {
        let data = self.model.data.as_ref()?;
        data.actors.iter().find(|actor| actor.id == id).map(|actor| actor.handle.clone())
    }

    fn toggle_default_form(&mut self, tx: &mut Tx) {
        if self.agents.runner.default_form.take().is_some() {
            return;
        }
        let current = self.current_default().cloned();
        self.agents.runner.default_form = Some(DefaultForm {
            scope: "personal".into(),
            agent: current.as_ref().and_then(|pref| self.handle_of(&pref.agent_id)),
            harness: text(current.as_ref().map_or("claude", |pref| pref.harness.as_str())),
            model: text(current.as_ref().and_then(|pref| pref.model.as_deref()).unwrap_or("")),
            effort: text(current.as_ref().and_then(|pref| pref.effort.as_deref()).unwrap_or("")),
        });
        tx.focus("default-harness", true);
    }

    fn save_default(&mut self, tx: &mut Tx) {
        let Some(form) = &self.agents.runner.default_form else { return };
        let optional = |edit: &TextEdit| {
            let value = edit.text.trim();
            (!value.is_empty()).then(|| value.to_owned())
        };
        let selection = form.agent.as_ref().map(|agent| {
            let mut selection = json!({"agent": agent, "harness": form.harness.text.trim()});
            if let Some(model) = optional(&form.model) {
                selection["model"] = json!(model);
            }
            if let Some(effort) = optional(&form.effort) {
                selection["effort"] = json!(effort);
            }
            selection
        });
        let scope = form.scope.clone();
        self.agents.runner.default_form = None;
        self.runner_write(
            AgentsEdit::Default { scope, selection },
            Some(messages::settings_saved().into()),
            AgentsPage::Defaults,
            tx,
        );
    }

    fn toggle_delivery_form(&mut self, agent: &str) {
        if self
            .agents
            .runner
            .delivery_form
            .take()
            .is_some_and(|form| form.agent == agent)
        {
            return;
        }
        let current = match &self.agents.runner.delivery {
            Some(Ok(rows)) => rows.iter().find(|row| row.agent == agent).and_then(|row| row.delivery.clone()),
            _ => None,
        };
        self.agents.runner.delivery_form = Some(DeliveryForm {
            agent: agent.into(),
            mode: current.as_ref().map_or("runner".into(), |delivery| delivery.mode.clone()),
            destination: text(current.as_ref().and_then(|d| d.destination.as_deref()).unwrap_or("")),
            slack_user: text(current.as_ref().and_then(|d| d.slack_user.as_deref()).unwrap_or("")),
        });
    }

    fn save_delivery(&mut self, tx: &mut Tx) {
        let Some(form) = &self.agents.runner.delivery_form else { return };
        let optional = |edit: &TextEdit| {
            let value = edit.text.trim();
            (!value.is_empty()).then(|| value.to_owned())
        };
        let edit = AgentsEdit::Delivery {
            agent: form.agent.clone(),
            mode: form.mode.clone(),
            destination: (form.mode != "runner").then(|| optional(&form.destination)).flatten(),
            slack_user: (form.mode == "slack").then(|| optional(&form.slack_user)).flatten(),
        };
        self.agents.runner.delivery_form = None;
        self.runner_write(edit, Some(messages::settings_saved().into()), AgentsPage::Delivery, tx);
    }

    fn save_budget(&mut self, tx: &mut Tx) {
        let Some(budget) = &self.agents.runner.budget else { return };
        let Ok(amount) = budget.text.trim().replace(',', ".").parse::<f64>() else { return };
        if !amount.is_finite() || amount < 0.0 {
            return;
        }
        self.runner_write(
            AgentsEdit::AiBudget(amount),
            Some(messages::desktop_runner_budget_saved().into()),
            AgentsPage::Ai,
            tx,
        );
    }
}

fn line(text: impl Into<String>) -> El {
    label(text.into(), META, text_2()).wrap()
}

fn worker_card(state: &State, worker: &Worker) -> El {
    let status = match worker.state.as_str() {
        "disconnected" => messages::desktop_runner_disconnected(),
        "paused" => messages::desktop_runner_paused(),
        _ if worker.online => messages::desktop_runner_online(),
        _ => messages::desktop_runner_offline(),
    };
    let mut card = tile(col().w_full().padding(12.0).gap(4.0).radius(16.0))
        .key(format!("worker-{}", worker.id))
        .child(
            row()
                .gap(6.0)
                .child(label(&worker.machine, META_STRONG, text_1()))
                .child(label(format!("@{}", worker.handle), MONO, text_2())),
        )
        .child(line(messages::desktop_runner_worker_status(&worker.platform, status, &worker.version)))
        .child(line(if worker.online {
            messages::desktop_runner_online_since(ago(Some(&worker.online_since)).unwrap_or_default())
        } else {
            messages::desktop_runner_last_online(ago(Some(&worker.last_seen)).unwrap_or_default())
        }))
        .child(line(messages::desktop_runner_worker_capacity(worker.daily_cap, worker.allowed_directories as i64, if worker.harnesses.is_empty() { messages::desktop_runner_no_harness().into() } else { worker.harnesses.join(", ") }, worker.concurrency)));
    let mut capabilities: Vec<&String> = Vec::new();
    for item in worker.capabilities.values().flatten() {
        if !capabilities.contains(&item) {
            capabilities.push(item);
        }
    }
    if !capabilities.is_empty() {
        card = card.child(line(capabilities.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
    }
    for problem in &worker.update_problems {
        card = card.child(label(
            match problem.as_str() {
                "insecure" => messages::desktop_runner_updates_need_https(),
                "skill" => messages::desktop_runner_skill_update_failed(),
                _ => messages::desktop_runner_cli_update_failed(),
            },
            META,
            bernstein(),
        ));
    }
    if !worker.tasks.is_empty() {
        let mut tasks = super::agents::wrap_row();
        for num in &worker.tasks {
            let num = *num;
            tasks = tasks.child(ghost(&format!("worker-task-{}-{num}", worker.id), &format!("#{num}"), None, move |s, tx| {
                s.open_task(num, tx);
            }));
        }
        card = card.child(tasks);
    }
    if worker.controls && worker.state != "disconnected" {
        let (pause_id, stop_id) = (worker.id.clone(), worker.id.clone());
        let paused = worker.state == "paused";
        let confirming = state.agents.runner.confirm.as_deref() == Some(worker.id.as_str());
        card = card.child(
            row()
                .gap(8.0)
                .pt(4.0)
                .child(
                    ghost(
                        &format!("worker-pause-{}", worker.id),
                        if paused { messages::desktop_runner_resume() } else { messages::desktop_runner_pause() },
                        None,
                        move |s, tx| s.control_worker(&pause_id, if paused { "ready" } else { "paused" }, tx),
                    )
                    .disabled(state.pending.is_some()),
                )
                .child(
                    ghost(
                        &format!("worker-stop-{}", worker.id),
                        if confirming { messages::desktop_runner_confirm_disconnect() } else { messages::desktop_runner_disconnect() },
                        None,
                        move |s, tx| s.control_worker(&stop_id, "disconnected", tx),
                    )
                    .disabled(state.pending.is_some()),
                ),
        );
    }
    card
}

fn default_form(state: &State, form: &DefaultForm, agents: &[&crate::api::Actor], harnesses: Vec<String>) -> El {
    let owner = state.model.data.as_ref().is_some_and(|data| data.me.role == "owner");
    let mut scopes = vec![super::agents_connect::segment(
        "default-scope-personal",
        messages::desktop_runner_personal(),
        messages::desktop_runner_personal_scope(),
        form.scope == "personal",
        |s, _| {
            if let Some(form) = &mut s.agents.runner.default_form {
                form.scope = "personal".into();
            }
        },
    )];
    if owner {
        scopes.push(super::agents_connect::segment(
            "default-scope-workspace",
            messages::desktop_runner_workspace(),
            messages::desktop_runner_workspace_scope(),
            form.scope == "workspace",
            |s, _| {
                if let Some(form) = &mut s.agents.runner.default_form {
                    form.scope = "workspace".into();
                }
            },
        ));
    }
    let mut choices = super::agents::wrap_row().child(super::agents_connect::segment(
        "default-agent-none",
        messages::desktop_runner_no_default(),
        messages::desktop_runner_no_default(),
        form.agent.is_none(),
        |s, _| {
            if let Some(form) = &mut s.agents.runner.default_form {
                form.agent = None;
            }
        },
    ));
    for agent in agents {
        let handle = agent.handle.clone();
        choices = choices.child(super::agents_connect::segment(
            &format!("default-agent-{}", agent.handle),
            &agent.handle,
            messages::desktop_runner_default_agent(),
            form.agent.as_deref() == Some(agent.handle.as_str()),
            move |s, _| {
                if let Some(form) = &mut s.agents.runner.default_form {
                    form.agent = Some(handle.clone());
                }
            },
        ));
    }
    let mut suggestions = super::agents::wrap_row();
    for harness in harnesses {
        let value = harness.clone();
        suggestions = suggestions.child(super::agents_connect::segment(
            &format!("default-harness-{harness}"),
            &harness,
            messages::desktop_runner_harness(),
            form.harness.text.trim() == harness,
            move |s, _| {
                if let Some(form) = &mut s.agents.runner.default_form {
                    form.harness.text = value.clone();
                }
            },
        ));
    }
    col()
        .w_full()
        .gap(8.0)
        .child(super::agents_connect::segments(scopes))
        .child(choices)
        .child(
            input(&form.harness, "default-harness", messages::desktop_runner_harness(), "claude")
                .on_edit(|s: &mut State| &mut s.agents.runner.default_form.as_mut().unwrap().harness),
        )
        .child(suggestions)
        .child(
            input(&form.model, "default-model", messages::desktop_runner_model(), messages::desktop_runner_optional_model())
                .on_edit(|s: &mut State| &mut s.agents.runner.default_form.as_mut().unwrap().model),
        )
        .child(
            input(&form.effort, "default-effort", messages::desktop_runner_effort(), messages::desktop_runner_optional_effort())
                .on_edit(|s: &mut State| &mut s.agents.runner.default_form.as_mut().unwrap().effort)
                .on_submit(State::save_default),
        )
        .child(
            row().w_full().justify_end().child(
                ghost("default-save", messages::settings_save(), None, State::save_default).disabled(
                    state.pending.is_some() || (form.agent.is_some() && form.harness.text.trim().is_empty()),
                ),
            ),
        )
}

/// "Rechner für Agent-Aufgaben": machines and the default for agent tasks.
pub fn machines(state: &State) -> Option<El> {
    if !state.area_on("runner") {
        return None;
    }
    let runner = &state.agents.runner;
    let mut section = col().key("runner").w_full().gap(8.0).child(
        col()
            .w_full()
            .gap(4.0)
            .child(label(messages::desktop_runner_machines(), TITLE, text_1()))
            .child(line(messages::desktop_runner_machines_help())),
    );
    let workers = match &runner.workers {
        Some(Ok(workers)) => workers.as_slice(),
        Some(Err(error)) => return Some(section.child(label(error.one_line(), META, glut()).wrap())),
        None => return Some(section.child(line(messages::desktop_runner_loading_machines()))),
    };
    if workers.is_empty() {
        section = section.child(line(messages::desktop_runner_no_machine()));
    }
    for worker in workers {
        section = section.child(worker_card(state, worker));
    }
    let data = state.model.data.as_ref()?;
    let agents: Vec<_> = data.actors.iter().filter(|actor| actor.agent() && actor.disabled_at.is_none()).collect();
    if data.me.kind == "human" && !agents.is_empty() {
        let current = state.current_default();
        let summary = current.map_or(String::new(), |pref| {
            format!(" · @{} · {}", state.handle_of(&pref.agent_id).unwrap_or_else(|| "?".into()), pref.harness)
        });
        let mut harnesses: Vec<String> = HARNESSES.iter().map(|s| (*s).to_owned()).collect();
        for worker in workers {
            for harness in &worker.harnesses {
                if !harnesses.contains(harness) {
                    harnesses.push(harness.clone());
                }
            }
        }
        let mut defaults = tile(col().w_full().padding(12.0).gap(8.0).radius(16.0))
            .key("runner-defaults")
            .child(
                ghost(
                    "runner-default",
                    &messages::desktop_runner_default_tasks(summary),
                    None,
                    State::toggle_default_form,
                )
                .a11y_selected(runner.default_form.is_some()),
            );
        if let Some(form) = &runner.default_form {
            defaults = defaults.child(default_form(state, form, &agents, harnesses));
        }
        section = section.child(defaults);
    }
    Some(section)
}

/// Under an agent's card: how it learns about work (runner, webhook, Slack).
pub fn delivery(state: &State, agent: &str) -> Option<El> {
    if !state.area_on("runner") {
        return None;
    }
    let current = match &state.agents.runner.delivery {
        Some(Ok(rows)) => rows.iter().find(|row| row.agent == agent).and_then(|row| row.delivery.as_ref()),
        _ => None,
    };
    let shown = match current.map(|d| d.mode.as_str()) {
        Some("slack") => messages::desktop_runner_slack(),
        Some("webhook") => messages::desktop_runner_webhook(),
        _ => messages::desktop_runner_runner(),
    };
    let target = agent.to_owned();
    let mut block = col().w_full().gap(6.0).child(
        row().child(
            ghost(&format!("delivery-{agent}"), &messages::desktop_runner_delivery(shown), None, move |s, _| {
                s.toggle_delivery_form(&target)
            })
            .a11y_selected(state.agents.runner.delivery_form.as_ref().is_some_and(|form| form.agent == agent)),
        ),
    );
    let Some(form) = state.agents.runner.delivery_form.as_ref().filter(|form| form.agent == agent) else {
        return Some(block);
    };
    let modes = [("runner", messages::desktop_runner_runner()), ("webhook", messages::desktop_runner_webhook()), ("slack", messages::desktop_runner_slack_mention())]
        .into_iter()
        .map(|(mode, caption)| {
            super::agents_connect::segment(
                &format!("delivery-{agent}-{mode}"),
                caption,
                messages::desktop_runner_delivery_mode(),
                form.mode == mode,
                move |s, _| {
                    if let Some(form) = &mut s.agents.runner.delivery_form {
                        if form.mode != mode {
                            form.destination.text.clear();
                        }
                        form.mode = mode.into();
                    }
                },
            )
        })
        .collect();
    block = block.child(super::agents_connect::segments(modes));
    if form.mode != "runner" {
        block = block.child(
            input(
                &form.destination,
                "delivery-destination",
                messages::desktop_runner_destination(),
                if form.mode == "slack" { messages::desktop_runner_slack_channel() } else { messages::desktop_runner_webhook_name() },
            )
            .on_edit(|s: &mut State| &mut s.agents.runner.delivery_form.as_mut().unwrap().destination),
        );
    }
    if form.mode == "slack" {
        block = block.child(
            input(&form.slack_user, "delivery-slack-user", messages::desktop_runner_bot_id(), messages::desktop_runner_bot_id())
                .on_edit(|s: &mut State| &mut s.agents.runner.delivery_form.as_mut().unwrap().slack_user),
        );
    }
    let missing = (form.mode != "runner" && form.destination.text.trim().is_empty())
        || (form.mode == "slack" && form.slack_user.text.trim().is_empty());
    Some(block.child(
        row().w_full().justify_end().child(
            ghost("delivery-save", messages::settings_save(), None, State::save_delivery)
                .disabled(missing || state.pending.is_some()),
        ),
    ))
}

fn ai_tier_label(tier: &AiTier) -> &str {
    match tier.tier.as_str() {
        "fast" => messages::server_ai_tier_fast(),
        "balanced" => messages::server_ai_tier_balanced(),
        "deep" => messages::server_ai_tier_deep(),
        _ => &tier.label,
    }
}

fn ai_job_label(job: &AiJob) -> &str {
    match job.job.as_str() {
        "source.extract" => messages::server_ai_job_source_extract(),
        "source.voice" => messages::server_ai_job_source_voice(),
        "agent.chat" => messages::server_ai_job_agent_chat(),
        "agent.authorize" => messages::server_ai_job_agent_authorize(),
        "memory.stand" => messages::server_ai_job_memory_stand(),
        "memory.merge" => messages::server_ai_job_memory_merge(),
        "memory.check" => messages::server_ai_job_memory_check(),
        "memory.playbook" => messages::server_ai_job_memory_playbook(),
        "memory.intake" => messages::server_ai_job_memory_intake(),
        "meeting.summary" => messages::server_ai_job_meeting_summary(),
        "meeting.extract" => messages::server_ai_job_meeting_extract(),
        "meeting.match" => messages::server_ai_job_meeting_match(),
        "meeting.briefing" => messages::server_ai_job_meeting_briefing(),
        _ => &job.label,
    }
}

/// "KI im Hintergrund" for the owner: this month's spend, the model per tier, a problem, the budget.
pub fn background_ai(state: &State) -> Option<El> {
    let owner = state.model.data.as_ref().is_some_and(|data| data.me.role == "owner");
    if !owner {
        return None;
    }
    let section = col().key("background-ai").w_full().gap(8.0).child(
        col()
            .w_full()
            .gap(4.0)
            .child(label(messages::desktop_runner_background_ai(), TITLE, text_1()))
            .child(line(messages::desktop_runner_background_ai_help())),
    );
    let ai = match &state.agents.runner.ai {
        Some(Ok(ai)) => ai,
        Some(Err(error)) => return Some(section.child(label(error.one_line(), META, glut()).wrap())),
        None => return Some(section.child(line(messages::desktop_runner_loading()))),
    };
    let share = if ai.budget_usd > 0.0 { (ai.spent_usd / ai.budget_usd).min(1.0) } else { 0.0 };
    let color = match ai.state.as_str() {
        "stopped" => glut(),
        "soft" => bernstein(),
        _ => strom(),
    };
    let bar = well(
        row()
            .w_full()
            .h(6.0)
            .radius(999.0)
            .child(el().h(6.0).w_frac(share.max(0.02) as f32).radius(999.0).fill(color)),
    );
    let mut tiers = col().gap(2.0);
    for tier in &ai.tiers {
        tiers = tiers.child(
            row()
                .key(format!("ai-tier-{}", tier.tier))
                .gap(12.0)
                .child(label(ai_tier_label(tier), META, text_2()).w(140.0).wrap())
                .child(label(
                    if tier.pinned.is_some() { messages::desktop_runner_pinned_model(&tier.name) } else { tier.name.clone() },
                    META,
                    text_1(),
                )),
        );
    }
    let mut jobs = col().gap(2.0);
    for job in ai.jobs.iter().filter(|job| job.calls > 0) {
        jobs = jobs.child(
            row()
                .key(format!("ai-job-{}", job.job))
                .w_full()
                .gap(12.0)
                .child(label(ai_job_label(job), META, text_2()).grow(1.0).min_w(0.0).wrap())
                .child(label(money(job.spent_usd), META, text_1())),
        );
    }
    let typed = state.agents.runner.budget.as_ref();
    let shown = typed.cloned().unwrap_or_else(|| text(&format!("{}", ai.budget_usd)));
    let budget = col()
        .gap(6.0)
        .child(label(messages::desktop_runner_monthly_budget(), META_STRONG, text_2()))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    input(&shown, "ai-budget", messages::desktop_runner_monthly_budget(), "")
                        .grow(1.0)
                        .on_edit(|s: &mut State| {
                            if s.agents.runner.budget.is_none() {
                                let saved = match &s.agents.runner.ai {
                                    Some(Ok(ai)) => format!("{}", ai.budget_usd),
                                    _ => String::new(),
                                };
                                s.agents.runner.budget = Some(text(&saved));
                            }
                            s.agents.runner.budget.as_mut().unwrap()
                        })
                        .on_submit(State::save_budget),
                )
                .child(
                    ghost("ai-budget-save", messages::settings_save(), None, State::save_budget)
                        .disabled(typed.is_none() || state.pending.is_some()),
                ),
        )
        .child(line(messages::desktop_runner_exhausted_help()));
    Some(
        section.child(
            tile(col().w_full().padding(14.0).gap(10.0).radius(18.0))
                .child(
                    row()
                        .gap(6.0)
                        .child(label(messages::desktop_runner_spending(money(ai.budget_usd), money(ai.spent_usd)), BODY, text_1()))
                        .child(label(messages::desktop_runner_this_month(), BODY, text_2())),
                )
                .child(bar)
                .children(ai.problem_text().map(|problem| label(problem, META, glut()).wrap().role("status")))
                .child(tiers)
                .child(jobs)
                .child(budget),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_reads_as_on_the_web() {
        assert_eq!(money(0.0), "0,00 $");
        assert_eq!(money(12.5), "12,50 $");
        assert_eq!(money(1234.0), "1.234,00 $");
        assert_eq!(money(0.004), "0,00 $");
    }
}
