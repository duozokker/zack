use serde_json::{from_str, from_value, json, to_string, to_value};
use zack_proto::*;
use zeroize::Zeroize;

#[test]
fn decimal_wire() {
    for s in ["0", "42", "9223372036854775807"] {
        let wire = format!(r#""{s}""#);
        assert_eq!(to_string(&from_str::<Seq>(&wire).unwrap()).unwrap(), wire);
        assert_eq!(to_string(&from_str::<Rev>(&wire).unwrap()).unwrap(), wire);
    }
    for s in [
        "0",
        "1.1",
        "true",
        "null",
        r#""""#,
        r#""+1""#,
        r#""01""#,
        r#""-1""#,
        r#"" 42""#,
        r#""9223372036854775808""#,
    ] {
        assert!(from_str::<Seq>(s).is_err());
        assert!(from_str::<Rev>(s).is_err());
    }
}
#[test]
fn references_and_names() {
    for s in [
        "Z-12",
        "wiki:how-to/ship",
        "issue:00000000-0000-4000-8000-000000000001",
    ] {
        assert_eq!(s.parse::<Ref>().unwrap().to_string(), s);
    }
    for s in [
        "Z-0",
        "Z--1",
        "Z-+1",
        "wiki:",
        "wiki:../private",
        "project:slug",
        "a:123",
    ] {
        assert!(s.parse::<Ref>().is_err())
    }
    for s in ["mail/MAIL_KEY", "team-1/_A2"] {
        assert_eq!(s.parse::<KeyName>().unwrap().to_string(), s)
    }
    for s in ["/A", "Mail/ABC", "mail/2FA", "a/a", "a/A/B", "a/", "a/Ü"] {
        assert!(s.parse::<KeyName>().is_err())
    }
}
#[test]
fn secrets_redact_and_zeroize() {
    let mut value = Secret::new("canary".into()).unwrap();
    assert_eq!(format!("{value:#?}"), "[REDACTED]");
    assert_eq!(to_value(&value).unwrap(), "canary");
    value.zeroize();
    assert_eq!(value.expose(), "");
    assert!(Secret::new("a".repeat(8193)).is_err());
    assert!(
        !from_str::<Secret>(r#""canary\u0000""#)
            .unwrap_err()
            .to_string()
            .contains("canary")
    );
}
#[test]
fn patches_distinguish_omission_and_clear() {
    let clear: Patch = from_value(json!({"body":null})).unwrap();
    assert_eq!(clear.body, Some(None));
    assert_eq!(clear.project, None);
    assert_eq!(to_value(clear).unwrap(), json!({"body":null}));
    for s in [
        r#"{"priority":null}"#,
        r#"{"scope":null}"#,
        r#"{"body":null,"body":"dup"}"#,
        r#"{"title":"t","extra":false}"#,
        r#"{"stand":{"goal":"g"}}"#,
    ] {
        assert!(from_str::<Patch>(s).is_err())
    }
}
#[test]
fn registry_is_closed_and_complete() {
    let ops = list_ops(None, None, false);
    assert_eq!(ops.len(), 58);
    for (kind, n) in [(Kind::Read, 21), (Kind::Write, 33), (Kind::Destructive, 4)] {
        assert_eq!(ops.iter().filter(|o| o.kind == kind).count(), n)
    }
    for op in &ops {
        assert_eq!(
            op.input_schema["additionalProperties"], false,
            "{}",
            op.name
        );
        assert!(op.input_schema.contains_key("properties"));
        assert!(!op.output_schema.is_empty());
        assert!(
            operation(&op.name)
                .unwrap()
                .parse(br#"{"unknown":true}"#, true)
                .is_err()
        );
    }
    let public = list_ops(None, None, true);
    assert_eq!(public.len(), 55);
    let delivery = public.iter().find(|o| o.name == "request.deliver").unwrap();
    assert!(
        !to_string(&delivery.input_schema)
            .unwrap()
            .contains("credential")
    );
    let schema = op_spec("issue.update").unwrap().input_schema;
    let patch = &schema["$defs"]["Patch"];
    assert_eq!(patch["properties"]["title"]["type"], "string");
    assert!(patch.get("required").is_none());
}
#[test]
fn private_operations_reject_public_channel() {
    let op = operation("request.deliver").unwrap();
    let wire=serde_json::to_vec(&json!({"id":Id::nil(),"expected":"1","result":{"type":"credential","value":"canary"},"evidence":{"note":"ok","source_ref":"Z-1"}})).unwrap();
    assert!(matches!(op.parse(&wire, false), Err(ErrorCode::Forbidden)));
    assert!(op.parse(&wire, true).is_ok());
    for name in ["key.redeem", "key.receive", "key.set"] {
        assert!(matches!(
            operation(name).unwrap().parse(b"{}", false),
            Err(ErrorCode::Forbidden)
        ))
    }
}
#[test]
fn reject_wrong_variants_and_bad_fields() {
    for s in [
        r#"{"type":"approve","text":"x"}"#,
        r#"{"type":"approve","type":"reject"}"#,
        r#"{"type":"other"}"#,
    ] {
        assert!(from_str::<Reply>(s).is_err())
    }
    assert!(
        operation("request.wait")
            .unwrap()
            .parse(br#"{"since":"0","seconds":13}"#, false)
            .is_err()
    );
    assert!(
        operation("search")
            .unwrap()
            .parse(br#"{"query":"foo","limit":0}"#, false)
            .is_err()
    );
    assert!(
        operation("search")
            .unwrap()
            .parse(
                br#"{"query":"foo","vector":{"model":"a","values":[0,0]}}"#,
                false
            )
            .is_err()
    );
    assert_eq!(to_value(Minutes::Fifteen).unwrap(), 15);
    assert!(from_str::<Minutes>("45").is_err());
}
#[test]
fn error_recovery_matches_contract() {
    let doc = include_str!("../../../docs/API_CONTRACT.md");
    let mut count = 0;
    for line in doc.lines().filter(|s| s.starts_with("| ")) {
        let fields: Vec<_> = line.split('|').map(str::trim).collect();
        if fields.len() != 5 || fields[1].parse::<u16>().is_err() {
            continue;
        }
        let code: ErrorCode = from_value(json!(fields[2])).unwrap();
        assert_eq!(code.http_status().to_string(), fields[1]);
        assert_eq!(code.next_step(), fields[3]);
        count += 1;
    }
    assert_eq!(count, 15);
    assert!(from_str::<ErrorCode>(r#""unknown""#).is_err());
}
#[test]
fn sync_roundtrip() {
    let wire = json!({"mode":"delta","epoch":"1","through":"9","high_water":"9","more":false,"frames":[{"seq":"9","event_ids":[],"changes":[{"type":"remove","kind":"page","id":Id::nil(),"rev":"3"}],"signals":[]}]});
    assert_eq!(
        to_value(from_value::<SyncPage>(wire.clone()).unwrap()).unwrap(),
        wire
    );
}

#[test]
fn typed_validation_and_text_limits() {
    assert!(operation("prime").unwrap().parse(b"[]", false).is_err());
    let issue = operation("issue.create").unwrap();
    for title in [" ".into(), "ä".repeat(181)] {
        let body =
            serde_json::to_vec(&json!({"id":Id::nil(),"mode":"draft","fields":{"title":title}}))
                .unwrap();
        assert!(issue.parse(&body, false).is_err());
    }
    let ok = serde_json::to_vec(
        &json!({"id":Id::nil(),"mode":"commit","fields":{"title":"ä".repeat(180)}}),
    )
    .unwrap();
    assert!(issue.parse(&ok, false).is_ok());
    let update = operation("issue.update").unwrap();
    for invalid in [
        json!({"id":Id::nil(),"expected":"0","patch":{"title":"hello"}}),
        json!({"id":Id::nil(),"expected":"1","patch":{"body":"x".repeat(4001)}}),
        json!({"id":Id::nil(),"expected":"1","patch":{},"evidence":{"note":" ","source_ref":"Z-1"}}),
    ] {
        assert!(
            update
                .parse(&serde_json::to_vec(&invalid).unwrap(), false)
                .is_err()
        );
    }
}

#[tear_pbt::test(profile = "pr", seed = 606)]
fn migrated_issue_references_are_canonical(number: u32) {
    let alias = format!("ZCK-{number}").parse::<Ref>();
    if number == 0 {
        assert!(alias.is_err());
    } else {
        assert_eq!(alias.unwrap().to_string(), format!("Z-{number}"));
    }
}

#[test]
fn aligned_handoffs_and_replies() {
    for minutes in [15, 30, 60, 480, 1440] {
        assert_eq!(
            to_value(from_value::<Minutes>(json!(minutes)).unwrap()).unwrap(),
            minutes
        );
    }
    for wire in [
        json!({"type":"release_with_key","minutes":1440}),
        json!({"type":"release_with_key"}),
        json!({"type":"release_without_key"}),
        json!({"type":"snooze","until":"2027-01-02T03:04:05Z"}),
    ] {
        assert_eq!(
            to_value(from_value::<Reply>(wire.clone()).unwrap()).unwrap(),
            wire
        );
    }
    assert!(from_value::<Reply>(json!({"type":"release_without_key","minutes":15})).is_err());
    let mut body = json!({"id":Id::nil(), "target":Id::nil(), "domain":"repo", "need":"release",
        "reason":"ready","success":"shipped","form":"text","deadline":"2027-01-02T03:04:05Z"});
    let op = operation("request.handoff").unwrap();
    let parse = |v: &serde_json::Value| op.parse(&serde_json::to_vec(v).unwrap(), false);
    assert!(parse(&body).is_ok());
    let key = json!({"ref":"deploy/API_KEY","version":"1"});
    body["key_batch"] = json!({"refs":[key],"minutes":480});
    assert!(parse(&body).is_ok());
    for refs in [
        json!([]),
        json!([key, key]),
        json!([{"ref":"deploy/API_KEY","version":"0"}]),
    ] {
        body["key_batch"]["refs"] = refs;
        assert!(parse(&body).is_err());
    }
}

#[test]
fn project_and_workspace_cycle_fields() {
    let project = json!({"id":Id::nil(),"expected":"0","name":"Beta","slug":"beta","tier":"firma",
        "health":"unknown","archived":false,"goal":"ship","lead_id":Id::nil(),
        "start_date":"2027-01-01","target_date":"2027-02-01"});
    assert_eq!(
        to_value(from_value::<ProjectSaveInput>(project.clone()).unwrap()).unwrap(),
        project
    );
    let cycle = json!({"id":Id::nil(),"expected":"0","name":"January","start":"2027-01-01","end":"2027-02-01"});
    assert_eq!(
        to_value(from_value::<CycleSaveInput>(cycle.clone()).unwrap()).unwrap(),
        cycle
    );
    let filter = json!({"include_drafts":false,"assignee_kind":"agent"});
    assert_eq!(
        to_value(from_value::<Filter>(filter.clone()).unwrap()).unwrap(),
        filter
    );
}

/// Released listeners refuse a field they do not know. So the new fields travel only when there
/// is something in them, and the reply to a beat never has any.
#[test]
fn receipts_and_lines_are_optional() {
    let session = json!({"id":Id::nil(),"rev":"1","connection":Id::nil(),"actor":Id::nil(),
        "state":"idle","listener":true,"last_seen":"2027-01-02T03:04:05Z","acked":"0"});
    assert_eq!(
        to_value(from_value::<AgentSession>(session.clone()).unwrap()).unwrap(),
        session
    );
    let receipt = json!({"request":Id::nil(),"state":"open_session",
        "at":"2027-01-02T03:04:05Z","client":"codex"});
    let mut row = session;
    row["receipts"] = json!([receipt]);
    assert_eq!(
        to_value(from_value::<AgentSession>(row.clone()).unwrap()).unwrap(),
        row
    );
    let beat = json!({"session_id":Id::nil(),"state":"working","listener":false});
    assert_eq!(
        to_value(from_value::<SessionBeatInput>(beat.clone()).unwrap()).unwrap(),
        beat
    );
    let brief =
        json!({"actor":Id::nil(),"through":"0","open":[],"unread":[],"changes":[],"more":false});
    assert_eq!(
        to_value(from_value::<Brief>(brief.clone()).unwrap()).unwrap(),
        brief
    );
}
