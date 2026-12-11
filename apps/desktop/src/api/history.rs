use crate::i18n::messages;
use super::*;

pub const PAGE_SIZE: usize = 100;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryFilter {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub agents_only: bool,
    /// A day range (`YYYY-MM-DD`), as the web's `/verlauf?ab=&bis=`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryQuery {
    pub filter: HistoryFilter,
    pub before: Option<String>,
    pub through: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct HistoryPage {
    pub events: Vec<HistoryEvent>,
    pub next: Option<String>,
}

impl HistoryPage {
    /// Include the loaded boundary and use it as the next-page cursor, even when
    /// the server page also contains older events.
    pub fn include(&mut self, mut page: Vec<HistoryEvent>, through: Option<&str>) -> bool {
        let full = page.len() == PAGE_SIZE;
        let boundary = through.and_then(|id| page.iter().position(|event| event.id == id));
        let more = full || boundary.is_some_and(|index| index + 1 < page.len());
        if let Some(index) = boundary {
            page.truncate(index + 1);
        }
        self.next = if more {
            page.last().map(|event| event.id.clone())
        } else {
            None
        };
        self.events.extend(page);
        through.is_none() || boundary.is_some() || !full
    }
}

impl Http {
    pub(super) fn load_history(&self, query: &HistoryQuery) -> Result<HistoryPage> {
        let mut history = HistoryPage::default();
        let mut body = json!(query.filter);
        body["limit"] = json!(PAGE_SIZE);
        if let Some(cursor) = &query.before {
            body["before"] = json!(cursor);
        }
        loop {
            let page = self.call("history.list", &body)?;
            if history.include(page, query.through.as_deref()) {
                return Ok(history);
            }
            body["before"] = json!(history.next);
        }
    }

    pub(super) fn load_history_index(&self) -> Result<Vec<Task>> {
        self.call(
            "task.list",
            json!({
                "statuses": ["draft", "backlog", "todo", "doing", "review", "done", "trash"],
                "limit": 500
            }),
        )
    }

    pub(super) fn revert_event(&mut self, id: &str) -> Result<()> {
        self.write("history.revert", json!({ "id": id }))?;
        Ok(())
    }
}

pub(super) fn revert_error(mut error: ApiError) -> ApiError {
    for (prefix, translation) in [
        (
            "This record changed after the event", // i18n-ignore: server error discriminator
            messages::desktop_history_changed_since(),
        ),
        (
            "This event has already been reverted", // i18n-ignore: server error discriminator
            messages::desktop_history_already_undone(),
        ),
        (
            "Agents may only revert", // i18n-ignore: server error discriminator
            messages::desktop_history_agent_only(),
        ),
    ] {
        if error.message.starts_with(prefix) {
            error.message = translation.into();
            error.hint = None;
            break;
        }
    }
    error
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_retains_oldest_loaded_event_and_cursor() {
        let page = |start, end| {
            (start..end)
                .map(|id: u32| HistoryEvent {
                    id: id.to_string(),
                    ..HistoryEvent::default()
                })
                .collect()
        };

        let mut history = HistoryPage::default();
        // One new event at the head shifts the old boundary onto the next server page.
        assert!(!history.include(page(0, 100), Some("200")));
        assert!(!history.include(page(100, 200), Some("200")));
        assert!(history.include(page(200, 300), Some("200")));
        assert_eq!(history.events.len(), 201);
        assert_eq!(history.events.last().unwrap().id, "200");
        assert_eq!(history.next.as_deref(), Some("200"));
    }
}
