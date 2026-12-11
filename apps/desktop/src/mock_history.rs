use crate::i18n::messages;
use super::*;
use crate::api::history::{HistoryPage, HistoryQuery, PAGE_SIZE};

impl Mock {
    pub(super) fn load_history(&self, query: &HistoryQuery) -> HistoryPage {
        let mut events = self.history.iter();
        if let Some(before) = &query.before {
            events.by_ref().find(|event| &event.id == before);
        }
        let project = query.filter.project.as_ref().and_then(|slug| {
            self.data
                .projects
                .iter()
                .find(|project| &project.slug == slug)
        });
        let mut filtered = events
            .filter(|event| {
                !query.filter.agents_only || event.actor_kind.as_deref() == Some("agent")
            })
            .filter(|event| query.filter.actor.is_none() || query.filter.actor == event.actor)
            .filter(|event| {
                project.is_none_or(|project| {
                    let snapshot = if event.after.is_object() {
                        &event.after
                    } else {
                        &event.before
                    };
                    snapshot["projectId"].as_str() == Some(&project.id)
                        || self.data.tasks.iter().chain(&self.data.done).any(|task| {
                            snapshot["num"].as_u64() == Some(u64::from(task.num))
                                && task.project_id.as_deref() == Some(&project.id)
                        })
                })
            })
            .cloned();
        let mut history = HistoryPage::default();
        loop {
            let page = filtered.by_ref().take(PAGE_SIZE).collect();
            if history.include(page, query.through.as_deref()) {
                return history;
            }
        }
    }

    pub(super) fn revert_history(&mut self, id: &str) -> Result<Outcome> {
        let event = self
            .history
            .iter()
            .find(|event| event.id == id)
            .cloned()
            .ok_or_else(|| ApiError::local(messages::desktop_mock_projects_missing_change()))?;
        if self
            .history
            .iter()
            .any(|event| event.reverts_id.as_deref() == Some(id))
        {
            return Err(ApiError::local(messages::desktop_mock_projects_already_undone()));
        }
        let row = if event.after.is_object() {
            &event.after
        } else {
            &event.before
        };
        if let Some(num) = row["num"].as_u64() {
            if let Some(task) = self
                .data
                .tasks
                .iter_mut()
                .chain(&mut self.data.done)
                .find(|task| u64::from(task.num) == num)
            {
                if let Ok(status) = serde_json::from_value(event.before["status"].clone()) {
                    task.status = status;
                }
                if event.before.is_null() && event.op == "task.create" {
                    task.status = Status::Trash;
                }
            }
        }
        self.history.insert(
            0,
            HistoryEvent {
                id: format!("revert-{id}"),
                at: Utc::now().to_rfc3339(),
                actor: Some(self.data.me.handle.clone()),
                actor_id: Some(self.data.me.id.clone()),
                actor_kind: Some(self.data.me.kind.clone()),
                op: "history.revert".into(),
                entity: event.entity,
                before: event.after,
                after: event.before,
                reverts_id: Some(id.into()),
                ..HistoryEvent::default()
            },
        );
        Ok(Outcome::default())
    }
}
