//! Everything an agent is told before it asks. The limits stand in `what_an_agent_reads_stays_small`.
pub const MCP_TOOLS_LIST_JSON: &str = r##"{"tools":[{"name":"zack_read","description":"Read Zack. ops names every operation, ops with {\"name\":op} shows the input of op: look before its first use.","inputSchema":{"type":"object","properties":{"op":{"type":"string"},"input":{"type":"object"}},"required":["op"]},"annotations":{"readOnlyHint":true,"destructiveHint":false}},{"name":"zack_write","description":"Change Zack. zack_read ops names what is there. Text only, never a secret. Repeat a lost call with the same idempotency_key.","inputSchema":{"type":"object","properties":{"op":{"type":"string"},"input":{"type":"object"},"idempotency_key":{"type":"string"}},"required":["op","input"]}}]}"##;

pub const BASE_SKILL_MD: &str = r##"---
name: zack
description: Use a key stored in Zack, or Zack without its tools.
---
You never see a key. Request it with key.request for the installation that uses it. Then `zack keys call collection/NAME GET /path` for a web API, or `zack keys run collection/NAME -- command`.
Without the tools: `zack prime`, `zack ops --name issue.update`, `zack op issue.update` with the input on stdin.
"##;

/// What a client shows its model when a session starts. The text never changes, because clients
/// keep the first one they saw. What waits right now is in `prime`.
pub fn instructions(woken: bool) -> String {
    let answer = match woken {
        true => "Zack wakes this session with the answer.",
        false => "The answer waits in prime when this session continues.",
    };
    format!(
        "Zack holds this team's issues, decisions, approvals and knowledge. Start with zack_read op prime: it lists what waits for you. If a person or another agent has to decide, send the request, save where you stand in the issue's stand and end your turn. {answer} Only request.list with its id proves an answer. If Zack fails, ask your person: feedback.send."
    )
}

/// The instructions with the house rules below, when somebody wrote some.
pub fn instructed(woken: bool, rules: &str) -> String {
    match rules {
        "" => instructions(woken),
        rules => format!("{}\n\n{rules}", instructions(woken)),
    }
}

/// A `prime` reply of a running session says the rules it started with: a change is for the next one.
pub fn keep_rules(data: &mut serde_json::Value, rules: &str) {
    if let Some(data) = data.as_object_mut() {
        data.remove("rules");
        if !rules.is_empty() {
            data.insert("rules".into(), rules.into());
        }
    }
}

/// What an agent has to send with a page, in `ops` and in the refusal.
pub const PAGE_PROOF: &str = "An agent sends evidence for a suggestion. Optional on a direct save. Evidence is a note and as source_ref an issue, comment, page, fact, project or contact it can read. A request is no source. A quote is word for word from the source.";

/// The answer to a tool of an earlier version.
pub const OLD_TOOL: &str = "Zack has two tools now: zack_read and zack_write. Start a new session.";
pub fn is_old_tool(name: &str) -> bool {
    name.starts_with("zack_") && !matches!(name, "zack_read" | "zack_write")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Kind, WebAccess, parts, registry::*};
    use serde_json::Value;
    #[test]
    fn the_contract_quotes_what_is_sent() {
        let doc = include_str!("../../../docs/API_CONTRACT.md");
        for text in [
            MCP_TOOLS_LIST_JSON,
            BASE_SKILL_MD,
            &instructions(true),
            &instructions(false),
        ] {
            assert!(doc.contains(text), "{text}");
        }
    }
    /// The list names no operation and leaves that to `ops`, so it does not grow with them. A client may allow `zack_read` once for good, so nothing that writes may
    /// stand there.
    #[test]
    fn the_tools_leave_every_name_to_ops() {
        let list: Value = serde_json::from_str(MCP_TOOLS_LIST_JSON).unwrap();
        let tools = list["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 2);
        for tool in tools {
            let own = described().filter(|op| op.tool() == tool["name"].as_str());
            assert!(own.clone().count() > 0);
            let reads = own.clone().all(|op| op.kind == Kind::Read);
            assert_eq!(tool["annotations"]["readOnlyHint"] == true, reads);
            assert_eq!(tool["annotations"]["destructiveHint"] == false, reads);
        }
        // Whatever there is, `ops` names it, and the web only where the server has it.
        let all = serde_json::from_str("{}").unwrap();
        for web in [WebAccess::None, WebAccess::Reads, WebAccess::Browses] {
            let all = ops_for_agents(&all, web, &[]).unwrap();
            let all: Vec<String> = serde_json::from_value(all["names"].clone()).unwrap();
            let listed = offered(web).filter(|op| op.listed).map(|op| op.name);
            assert_eq!(all, listed.collect::<Vec<_>>());
        }
        // The list is the same for every company, and one may have switched a part off. `ops` knows.
        let parted = described().filter(|op| parts::Part::of(op.name).is_some());
        for op in parted {
            assert!(!MCP_TOOLS_LIST_JSON.contains(op.name), "{}", op.name);
        }
    }
}
