//! The parts of Zack that a company can switch off. Everything asks here what belongs to which part,
//! so the window, Cmd K, the search and what agents are told never disagree.
use crate::{EntityKind, SearchInput, Time};
use serde_json::{Value, json};

/// When a draft, a suggestion or a backlog issue ends while [`Part::Expiry`] is off: on a day that
/// nobody reaches. An issue then has no `expires_at`, and a proposal, which always has one, says this.
pub const NEVER: Time = Time::from_timestamp(253_402_300_799, 0).unwrap();

/// REST and sync need the timestamp. Omit it when showing proposals in the CLI, MCP or an export.
pub fn show_proposals(data: &mut Value) {
    let marker = json!(NEVER);
    let show = |row: &mut Value| {
        if matches!(row["kind"].as_str(), Some("draft" | "suggestion"))
            && row["expires_at"] == marker
            && let Some(fields) = row.as_object_mut()
        {
            fields.remove("expires_at");
        }
    };
    if let Some(items) = data.get_mut("items").and_then(Value::as_array_mut) {
        items.iter_mut().for_each(show);
    } else if data["type"] == "proposal" {
        show(&mut data["value"]);
    } else if let Some(proposal) = data.get_mut("proposal") {
        show(proposal);
    } else {
        show(data);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Part {
    Contacts,
    Time,
    Wiki,
    Cycles,
    Services,
    /// Drafts, suggestions and backlog issues end after a week that nobody answers.
    Expiry,
}
impl Part {
    pub const ALL: [Self; 6] = [
        Self::Contacts,
        Self::Time,
        Self::Wiki,
        Self::Cycles,
        Self::Services,
        Self::Expiry,
    ];
    /// Its name on the wire and in the database.
    pub fn name(self) -> &'static str {
        match self {
            Self::Contacts => "contacts",
            Self::Time => "time",
            Self::Wiki => "wiki",
            Self::Cycles => "cycles",
            Self::Services => "services",
            Self::Expiry => "expiry",
        }
    }
    /// Its name in a sentence of an answer.
    pub fn title(self) -> &'static str {
        match self {
            Self::Contacts => "Contacts",
            Self::Time => "Time",
            Self::Wiki => "Wiki",
            Self::Cycles => "Cycles",
            Self::Services => "Services",
            Self::Expiry => "Expiry",
        }
    }
    /// What everybody hears who asks for something of it while it is off.
    pub fn switched_off(self) -> String {
        format!("{} is switched off in this workspace.", self.title())
    }
    /// `None` for a part of a newer server.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|part| part.name() == name)
    }
    /// The part an operation belongs to. Everything else is always there.
    pub fn of(op: &str) -> Option<Self> {
        Some(match op.split_once('.')?.0 {
            "contact" | "note" | "company" | "deal" | "crm" => Self::Contacts,
            "time" => Self::Time,
            "page" | "fact" => Self::Wiki,
            "cycle" => Self::Cycles,
            "tool" => Self::Services,
            _ => return None,
        })
    }
    fn holds(self, kind: EntityKind) -> bool {
        match self {
            Self::Contacts => {
                matches!(
                    kind,
                    EntityKind::Contact
                        | EntityKind::ContactNote
                        | EntityKind::Company
                        | EntityKind::Deal
                )
            }
            Self::Wiki => matches!(kind, EntityKind::Page | EntityKind::Fact),
            Self::Time | Self::Cycles | Self::Services | Self::Expiry => false,
        }
    }
}
pub fn known(names: &[String]) -> Vec<Part> {
    names.iter().filter_map(|name| Part::parse(name)).collect()
}

/// Leaves out what belongs to a hidden part. `false`: nothing is left to look for.
pub fn narrow(search: &mut SearchInput, off: &[Part]) -> bool {
    use EntityKind::*;
    let hidden = |kind: &EntityKind| off.iter().any(|part| part.holds(*kind));
    let asked = search.kinds.clone().filter(|kinds| !kinds.is_empty());
    let all = || {
        vec![
            Issue,
            Project,
            Page,
            Fact,
            Actor,
            Comment,
            Contact,
            ContactNote,
            Company,
            Deal,
        ]
    };
    let mut kinds = asked.unwrap_or_else(all);
    if !kinds.iter().any(hidden) {
        return true;
    }
    kinds.retain(|kind| !hidden(kind));
    let left = !kinds.is_empty();
    search.kinds = Some(kinds);
    left
}
/// Whether this operation is there. Lists and answers ask here.
pub fn has(op: &str, off: &[Part]) -> bool {
    Part::of(op).is_none_or(|part| !off.contains(&part))
}
/// The same for a record as the log names its kind, such as `contact_note`.
pub fn has_kind(kind: &str, off: &[Part]) -> bool {
    let word = kind.trim_start_matches("memory_");
    let word = word.split('_').next().unwrap_or_default();
    Part::of(&format!("{word}.")).is_none_or(|part| !off.contains(&part))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::OpsInput;

    #[test]
    fn a_name_leads_back_to_its_part() {
        for part in Part::ALL {
            assert_eq!(Part::parse(part.name()), Some(part));
        }
        assert_eq!(known(&["wiki".into(), "later".into()]), [Part::Wiki]);
    }

    /// It is a clock and holds nothing, so nothing is hidden while it stands still.
    #[test]
    fn without_expiry_everything_is_still_there() {
        let off = [Part::Expiry];
        assert_eq!(NEVER.to_rfc3339(), "9999-12-31T23:59:59+00:00");
        assert!(crate::OPERATIONS.iter().all(|op| has(op.name, &off)));
        assert!(has_kind("proposal", &off) && has_kind("issue", &off));
        let mut all: SearchInput = serde_json::from_str(r#"{"query":"x"}"#).unwrap();
        assert!(narrow(&mut all, &off) && all.kinds.is_none());
    }

    #[test]
    fn only_proposals_without_an_end_lose_the_marker() {
        let draft = json!({"kind":"draft","expires_at":NEVER});
        let dated = json!({"kind":"draft","expires_at":"2030-01-01T00:00:00Z"});
        let other = json!({"kind":"request","expires_at":NEVER});
        let mut list = json!({"items":[draft,dated,other]});
        show_proposals(&mut list);
        assert_eq!(list, json!({"items":[{"kind":"draft"},dated,other]}));
        let mut write = json!({"type":"proposal","value":{"kind":"suggestion","expires_at":NEVER}});
        show_proposals(&mut write);
        assert_eq!(write["value"], json!({"kind":"suggestion"}));
        let mut row = draft;
        show_proposals(&mut row);
        assert_eq!(row, json!({"kind":"draft"}));
    }

    #[test]
    fn a_hidden_part_is_not_searched() {
        let mut all: SearchInput = serde_json::from_str(r#"{"query":"x"}"#).unwrap();
        assert!(narrow(&mut all, &[]) && all.kinds.is_none());
        assert!(narrow(&mut all, &[Part::Time]) && all.kinds.is_none());
        assert!(narrow(&mut all, &[Part::Wiki]));
        let kinds = all.kinds.clone().unwrap();
        assert!(kinds.contains(&EntityKind::Issue) && !kinds.contains(&EntityKind::Page));
        let mut pages: SearchInput =
            serde_json::from_str(r#"{"query":"x","kinds":["page"]}"#).unwrap();
        assert!(!narrow(&mut pages, &[Part::Wiki]));
    }

    #[test]
    fn a_hidden_part_is_not_named_to_agents() {
        let names: OpsInput = serde_json::from_str("{}").unwrap();
        let told =
            crate::ops_for_agents(&names, crate::WebAccess::None, &[Part::Contacts]).unwrap();
        let has = |op: &str| told["names"].as_array().unwrap().iter().any(|n| n == op);
        assert!(!has("contact.save") && !has("note.save") && has("issue.create"));
        let one: OpsInput = serde_json::from_str(r#"{"name":"contact.save"}"#).unwrap();
        assert!(crate::ops_for_agents(&one, crate::WebAccess::None, &[Part::Contacts]).is_none());
        assert!(crate::ops_for_agents(&one, crate::WebAccess::None, &[Part::Wiki]).is_some());
    }

    #[test]
    fn a_record_belongs_to_the_part_of_its_operations() {
        for kind in ["page", "fact", "memory_fact"] {
            assert!(!has_kind(kind, &[Part::Wiki]), "{kind}");
        }
        for kind in ["contact", "contact_note", "company", "deal", "crm_field"] {
            assert!(!has_kind(kind, &[Part::Contacts]), "{kind}");
        }
        assert!(has_kind("issue", &Part::ALL) && has_kind("workspace_parts", &Part::ALL));
    }
}
