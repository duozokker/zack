//! Programs that people have installed read the answers of a newer server, and stop at a field they do
//! not know. `old_clients.json` holds what each version knows by the header it sends.
//! The last pre-CRM schema was captured from e3bd30d4e. `a(b c)` is a field `a` that holds `b` and
//! `c`, and `> page.save` is an input.
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use zack_proto::*;

type Fields = BTreeSet<Vec<String>>;

/// Every field of a schema, as the path to it.
fn walk(root: &Value, schema: &Value, at: &[String], open: &mut Vec<String>, out: &mut Fields) {
    if let Some(name) = schema["$ref"].as_str().map(str::to_owned)
        && !open.contains(&name)
    {
        open.push(name.clone());
        let to = root.pointer(name.strip_prefix('#').unwrap()).unwrap();
        walk(root, to, at, open, out);
        open.pop();
    }
    for all in ["anyOf", "oneOf", "allOf"].map(|k| schema[k].as_array()) {
        for one in all.into_iter().flatten() {
            walk(root, one, at, open, out);
        }
    }
    for (name, field) in schema["properties"].as_object().into_iter().flatten() {
        let at = [at, std::slice::from_ref(name)].concat();
        out.insert(at.clone());
        walk(root, field, &at, open, out);
    }
    if let Some(items) = schema.get("items") {
        walk(root, items, at, open, out);
    }
    if let Some(any) = schema.get("additionalProperties").filter(|a| a.is_object()) {
        walk(root, any, &[at, &["*".to_owned()]].concat(), open, out);
    }
}
fn fields(schema: Map<String, Value>) -> Fields {
    let (root, mut out) = (Value::Object(schema), Fields::new());
    walk(&root, &root, &[], &mut vec![], &mut out);
    out
}
fn known(text: &str) -> Fields {
    let (mut at, mut word, mut out) = (vec![], String::new(), Fields::new());
    for c in text.chars().chain([' ']) {
        if !matches!(c, '(' | ')' | ' ') {
            word.push(c);
            continue;
        }
        let name = std::mem::take(&mut word);
        if !name.is_empty() {
            at.push(name);
            out.insert(at.clone());
            if c != '(' {
                at.pop();
            }
        }
        if c == ')' {
            at.pop();
        }
    }
    out
}
fn old_clients() -> BTreeMap<String, BTreeMap<String, String>> {
    serde_json::from_str(include_str!("old_clients.json")).unwrap()
}

/// Operations of the released version that the next one took away. Whoever calls them hears that.
const GONE: [&str; 6] = [
    "graph.get",
    "graph.link",
    "memory.embed",
    "request.ack",
    "request.takeover",
    "skill.export",
];
#[test]
fn an_older_client_gets_exactly_the_fields_it_knows() {
    let mut now: BTreeMap<String, Fields> = OPERATIONS
        .iter()
        .map(|op| (op.name.to_owned(), fields(op.output())))
        .collect();
    for (kind, schema) in replica_schemas() {
        let schema = schema.to_value().as_object().unwrap().clone();
        now.insert(format!("row.{kind}"), fields(schema));
    }
    let mut wrong = vec![];
    for (header, places) in old_clients() {
        // What it has never heard of it does not ask for, and it skips such records.
        for (place, text) in places.iter().filter(|(p, _)| !p.starts_with('>')) {
            if GONE.contains(&&**place) {
                assert!(header.is_empty() && !now.contains_key(place), "{place}");
                continue;
            }
            let (Some(now), knows) = (now.get(place), known(text)) else {
                wrong.push(format!("{place} is gone, and {header:?} still reads it"));
                continue;
            };
            let gone = unknown_fields(place, &header);
            let stripped = |path: &[String]| {
                (0..path.len()).any(|n| {
                    let parents = path[..n].iter().rev();
                    let parent = parents.map(String::as_str).find(|p| *p != "*");
                    gone.iter()
                        .any(|f| is_field(f, parent.unwrap_or_default(), &path[n]))
                })
            };
            for path in now {
                match (knows.contains(path), stripped(path)) {
                    (false, false) => wrong.push(format!(
                        "{place}: a client that sends {header:?} stops at {}. Name it in ADDITIONS.",
                        path.join(".")
                    )),
                    (true, true) => wrong.push(format!(
                        "{place}: a client that sends {header:?} knows {} and does not get it.",
                        path.join(".")
                    )),
                    _ => {}
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(names(&knows(), NEWEST));
    for op in OPERATIONS {
        assert!(unknown_fields(op.name, &knows()).is_empty());
    }
}

/// What a suggestion holds is no part of its schema, so it is compared on its own. The released
/// version knew three of these.
#[test]
fn a_suggestion_holds_only_what_an_older_client_knows() {
    let ops = [
        "issue.create",
        "issue.update",
        "page.save",
        "issue.transition",
        "project.save",
        "label.save",
    ];
    for (header, places) in old_clients() {
        for op in &ops[..if header.is_empty() { 3 } else { 6 }] {
            let old = known(&places[&format!("> {op}")]);
            let mut all = fields(operation(op).unwrap().input(false));
            all.retain(|path| !path.contains(&"*".to_owned()));
            // One value in every field, and what is left of it.
            let mut input = json!({});
            for path in &all {
                let at = path.iter().fold(&mut input, |at, name| {
                    if !at.is_object() {
                        *at = json!({});
                    }
                    &mut at[name]
                });
                *at = json!(1);
            }
            for place in ["proposal.list", "row.proposal"] {
                let mut row = json!({"op": op, "input": input});
                leave_out(place, &header, &mut row);
                for path in &all {
                    let there = row.pointer(&format!("/input/{}", path.join("/")));
                    let knows = old.contains(path);
                    assert_eq!(there.is_some(), knows, "{header:?} {op} {path:?}");
                }
            }
        }
    }
}

#[test]
fn an_installation_without_project_numbers_keeps_workspace_numbers() {
    let old = "key-call,2026-12";
    let mut issue = json!({"key":"WEB-1", "aliases":["WEB-1"], "number":7, "position":2});
    leave_out("issue.get", old, &mut issue);
    assert_eq!(issue, json!({"number":7, "position":2}));
    let mut project = json!({"prefix":"WEB", "color":"blue"});
    leave_out("row.project", old, &mut project);
    assert_eq!(project, json!({"color":"blue"}));
}

#[test]
fn customers_and_project_numbers_are_independent() {
    let issue = json!({"key":"WEB-1", "aliases":["WEB-1"], "number":7, "task":"call"});
    let mut old = issue.clone();
    leave_out(
        "row.issue",
        "key-call,2026-12,contact-details,crm",
        &mut old,
    );
    assert_eq!(old, json!({"number":7, "task":"call"}));
    let mut partial = issue;
    leave_out("row.issue", "key-call,2026-12,issue-keys", &mut partial);
    assert_eq!(
        partial,
        json!({"key":"WEB-1", "aliases":["WEB-1"], "number":7})
    );
}

#[test]
fn feedback_and_project_numbers_are_independent() {
    let page = json!({"objects": [
        {"kind":"request", "data":{"body":{"notice":true, "feedback":"bug"}}},
        {"kind":"issue", "data":{"number":7, "key":"WEB-1"}}
    ]});
    let mut released = page.clone();
    leave_out_of_page(
        "key-call,2026-12,contact-details,crm,feedback",
        &mut released,
    );
    assert_eq!(released["objects"][0], page["objects"][0]);
    assert_eq!(released["objects"][1]["data"], json!({"number":7}));

    let mut partial = page.clone();
    leave_out_of_page(
        "key-call,2026-12,contact-details,crm,issue-keys",
        &mut partial,
    );
    assert_eq!(
        partial["objects"][0]["data"]["body"],
        json!({"notice":true})
    );
    assert_eq!(partial["objects"][1], page["objects"][1]);
}

/// Every record of a sync page is stripped by its kind.
#[test]
fn a_sync_page_is_cut_for_an_older_client() {
    let row = |kind: &str, data: Value| json!({"kind": kind, "id": "x", "rev": "1", "data": data});
    let project = |color: &str| row("project", json!({"name": "A", "color": color}));
    let link = row("pr_link", json!({"url": "u", "issue": "i"}));
    let edge = row("issue_relation", json!({"issue": "i", "position": 1}));
    let page = json!({"mode": "snapshot", "objects": [project("red"), link, edge],
        "frames": [{"seq": "1", "changes": [{"type": "upsert", "row": project("blue")},
            {"type": "remove", "kind": "project", "id": "x", "rev": "2"}]}]});
    let mut old = page.clone();
    leave_out_of_page("key-call", &mut old);
    let plain = row("project", json!({"name": "A"}));
    assert_eq!(old["objects"][0], plain);
    assert_eq!(old["objects"][1]["data"], json!({"url": "u"}));
    assert_eq!(old["objects"][2], page["objects"][2]);
    assert_eq!(old["frames"][0]["changes"][0]["row"], plain);
    assert_eq!(
        old["frames"][0]["changes"][1],
        page["frames"][0]["changes"][1]
    );
    let mut new = page.clone();
    leave_out_of_page(&knows(), &mut new);
    assert_eq!(new, page);
}

/// This version reads what a newer server says, however deep the new field is.
#[test]
fn an_answer_of_a_newer_server_is_read() {
    let id = "00000000-0000-4000-8000-000000000001";
    let view = json!({"id": id, "rev": "1", "name": "Mine", "owner": id, "layout": "list",
        "visibility": "private", "filter": {"status": ["todo"]}, "display": {"sort": "manual"}});
    let plain: View = read_reply(&view).unwrap();
    let mut newer = view.clone();
    newer["mood"] = json!({"any": [1]});
    newer["filter"]["mood"] = json!("new");
    newer["display"]["mood"] = json!(["new"]);
    assert!(serde_json::from_value::<View>(newer.clone()).is_err());
    assert_eq!(read_reply::<View>(&newer).unwrap(), plain);
    let list = json!({"items": [newer], "total_count": 1, "mood": 1});
    assert_eq!(read_reply::<List<View>>(&list).unwrap().items, [plain]);
    // A value that is wrong stays wrong.
    newer = view;
    newer["layout"] = json!("sphere");
    assert!(read_reply::<View>(&newer).is_err());
}

#[test]
fn old_replicas_drop_unrepresentable_contacts_notes_and_new_kinds() {
    let rows = json!([
        {"kind":"contact","data":{"project":null}},
        {"kind":"contact","data":{"project":"p","mobile":"number"}},
        {"kind":"contact_note","data":{"contact":"c","kind":"meeting","title":"lunch"}},
        {"kind":"contact_note","data":{"contact":"c","kind":"call"}},
        {"kind":"contact_note","data":{"contact":"c","kind":"email"}},
        {"kind":"contact_note","data":{"contact":null,"kind":"note"}},
        {"kind":"deal","data":{}}, {"kind":"company","data":{}},
        {"kind":"crm_settings","data":{}}, {"kind":"crm_field","data":{}},
        {"kind":"saved_view","data":{"customers":{"step":"late"}}}, {"kind":"crm_pipeline","data":{}},
        {"kind":"saved_view","data":{"name":"Mine"}}
    ]);
    let mut changes: Vec<_> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|r| json!({"type":"upsert","row":r}))
        .collect();
    changes.push(json!({"type":"remove","kind":"deal"}));
    let page = json!({"objects":rows,"frames":[{"changes":changes}]});
    let mut old = page.clone();
    leave_out_of_page("key-call,2026-12", &mut old);
    assert_eq!(
        old["objects"],
        json!([
            {"kind":"contact","data":{"project":"p"}},
            {"kind":"contact_note","data":{"contact":"c","kind":"meeting"}},
            {"kind":"saved_view","data":{"name":"Mine"}}
        ])
    );
    let changes = old["frames"][0]["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 8);
    for i in [0, 3, 4, 5, 6] {
        assert_eq!(changes[i]["type"], "remove");
    }
    let mut current = page.clone();
    leave_out_of_page(&knows(), &mut current);
    assert_eq!(current, page);
    let mut hits = json!({"items":[{"source":{"ref":"company:c"}},{"source":{"ref":"deal:d"}},{"source":{"ref":"contact_note:n"}},{"source":{"ref":"issue:i"}}]});
    leave_out("search", "key-call,2026-12", &mut hits);
    assert_eq!(hits["items"], json!([{"source":{"ref":"issue:i"}}]));
}

/// It would stop at a word it does not know, and lose every view.
#[test]
fn a_view_by_customer_has_no_groups_for_an_older_client() {
    let view = json!({"id":"v","filter":{"customer":true,"status":["todo"]},
        "display":{"group":"customer","lanes":"status","sort":"customer"}});
    let page = json!({"objects":[{"kind":"saved_view","data":view}]});
    let mut old = page.clone();
    leave_out_of_page("key-call,2026-12", &mut old);
    assert_eq!(
        old["objects"][0]["data"],
        json!({"id":"v","filter":{"status":["todo"]},"display":{"lanes":"status"}})
    );
    let mut current = page.clone();
    leave_out_of_page(&knows(), &mut current);
    assert_eq!(current, page);
}
