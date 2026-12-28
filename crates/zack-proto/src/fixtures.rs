pub const MCP_GROUPED_TOOLS_LIST_JSON: &str = r##"{"tools":[{"name":"zack_workspace","description":"Brief, discover ops, find evidence and inspect changes. Use ops for fields.","inputSchema":{"type":"object","properties":{"op":{"type":"string","enum":["prime","ops","search","directory","session.beat","inbox.list","event.list","event.undo"]},"input":{"type":"object"},"idempotency_key":{"type":"string"}},"required":["op","input"],"additionalProperties":false}},{"name":"zack_project","description":"Read and maintain projects, labels, cycles, views and contacts. Use ops for fields.","inputSchema":{"type":"object","properties":{"op":{"type":"string","enum":["project.list","project.save","milestone.save","cycle.save","label.save","view.save","contact.list","contact.save","note.save"]},"input":{"type":"object"},"idempotency_key":{"type":"string"}},"required":["op","input"],"additionalProperties":false}},{"name":"zack_issue","description":"Track work and review proposals. Use ops for fields.","inputSchema":{"type":"object","properties":{"op":{"type":"string","enum":["issue.list","issue.get","issue.create","issue.update","issue.transition","issue.relate","issue.comment","proposal.list","proposal.resolve"]},"input":{"type":"object"},"idempotency_key":{"type":"string"}},"required":["op","input"],"additionalProperties":false}},{"name":"zack_memory","description":"Read, cite and maintain shared knowledge. Use ops for fields.","inputSchema":{"type":"object","properties":{"op":{"type":"string","enum":["page.get","page.save","page.history","fact.list","fact.record","graph.get","graph.link","memory.embed","skill.export"]},"input":{"type":"object"},"idempotency_key":{"type":"string"}},"required":["op","input"],"additionalProperties":false}},{"name":"zack_request","description":"Hand off work and resume on outcomes. Send text only. Use ops for fields.","inputSchema":{"type":"object","properties":{"op":{"type":"string","enum":["request.list","request.ask","request.handoff","request.claim","request.answer","request.takeover","request.deliver","request.stop","request.wait","request.ack"]},"input":{"type":"object"},"idempotency_key":{"type":"string"}},"required":["op","input"],"additionalProperties":false}},{"name":"zack_key","description":"Inspect references and request timed access. Metadata only. Use ops for fields.","inputSchema":{"type":"object","properties":{"op":{"type":"string","enum":["key.list","key.get","key.collection","key.request","key.grant","key.extend","key.revoke","key.ssh"]},"input":{"type":"object"},"idempotency_key":{"type":"string"}},"required":["op","input"],"additionalProperties":false}},{"name":"zack_connector","description":"Inspect and configure GitHub or Slack. Use ops for fields.","inputSchema":{"type":"object","properties":{"op":{"type":"string","enum":["connector.list","connector.save"]},"input":{"type":"object"},"idempotency_key":{"type":"string"}},"required":["op","input"],"additionalProperties":false}}]}"##;

pub const MCP_CODE_TOOLS_LIST_JSON: &str = r##"{"tools":[{"name":"execute","description":"Batch reads. Use ops for schemas. Results keep order.","inputSchema":{"type":"object","properties":{"reads":{"type":"array","minItems":1,"maxItems":20,"items":{"type":"object","properties":{"op":{"type":"string"},"input":{"type":"object"}},"required":["op","input"],"additionalProperties":false}}},"required":["reads"],"additionalProperties":false}},{"name":"apply","description":"Submit typed writes for review. Retry with same key.","inputSchema":{"type":"object","properties":{"writes":{"type":"array","minItems":1,"maxItems":20,"items":{"type":"object","properties":{"op":{"type":"string"},"input":{"type":"object"}},"required":["op","input"],"additionalProperties":false}},"idempotency_key":{"type":"string"}},"required":["writes","idempotency_key"],"additionalProperties":false}}]}"##;

pub const BASE_SKILL_MD: &str = r##"---
name: zack
description: Shared issues, decisions, handoffs and scoped knowledge for this workspace.
---
Use `zack prime --since last` to resume. Search with `zack search "words"`. Open the cited page or issue for context. `zack ops --name issue.update` shows exact fields.
Keep the issue's Stand current when handing over work. Cite the source when recording a decision or correction. Use an existing issue for an open commitment and close it with evidence.
A decision can go to its owner through request.ask. For another agent use request.handoff. Wait from the saved cursor. A key_ref identifies a stored version. Request access for the installation running the command and use `zack keys run collection/NAME -- command`.
In Code Mode batch reads with execute. Submit typed changes through apply and reuse the same idempotency key on retry.
"##;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::*;
    use serde_json::Value;
    #[test]
    fn frozen_contract() {
        assert_eq!(
            [
                MCP_GROUPED_TOOLS_LIST_JSON.len(),
                MCP_CODE_TOOLS_LIST_JSON.len(),
                BASE_SKILL_MD.len()
            ],
            [2918, 830, 847]
        );
        let doc = include_str!("../../../docs/API_CONTRACT.md");
        for s in [
            MCP_GROUPED_TOOLS_LIST_JSON,
            MCP_CODE_TOOLS_LIST_JSON,
            BASE_SKILL_MD,
        ] {
            assert!(doc.contains(s));
        }
        assert!(BASE_SKILL_MD.ends_with('\n'));
    }
    #[test]
    fn catalogs_agree() {
        let grouped: Value = serde_json::from_str(MCP_GROUPED_TOOLS_LIST_JSON).unwrap();
        let code: Value = serde_json::from_str(MCP_CODE_TOOLS_LIST_JSON).unwrap();
        let mut names = std::collections::BTreeSet::new();
        for tool in grouped["tools"].as_array().unwrap() {
            for op in tool["inputSchema"]["properties"]["op"]["enum"]
                .as_array()
                .unwrap()
            {
                let name = op.as_str().unwrap();
                assert!(names.insert(name));
                assert_eq!(operation(name).unwrap().group, tool["name"].as_str());
            }
        }
        assert_eq!(names.len(), 55);
        for op in OPERATIONS {
            assert_eq!(names.contains(op.name), op.group.is_some());
            if let Some(t) = op.code_tool {
                assert!(
                    code["tools"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|v| v["name"] == t)
                );
                assert_eq!(
                    t,
                    if op.kind == crate::Kind::Read {
                        "execute"
                    } else {
                        "apply"
                    }
                );
            } else {
                assert!(op.group.is_none());
            }
        }
    }
}
