//! A made-up team for the Inbox scenes: what agents ask, what a colleague and a colleague's
//! agent put on your plate, and what your agents noted for themselves. Every name, company and
//! address here is invented.

use super::Mock;
use crate::api::*;
use crate::i18n::messages as m;
use crate::requests::Request;
use chrono::{TimeDelta, Utc};
use serde_json::json;

fn ago(minutes: i64) -> String {
    (Utc::now() - TimeDelta::minutes(minutes)).to_rfc3339()
}

fn hence(hours: i64) -> String {
    (Utc::now() + TimeDelta::hours(hours)).to_rfc3339()
}

/// Replace the demo with the made-up team. Your own id stays the mock's, so every other
/// mock operation keeps working.
pub fn fragen(mock: &mut Mock) {
    let me_id = mock.data.me.id.clone();
    let person = |id: &str, name: &str| Actor {
        id: id.into(),
        handle: id.into(),
        name: name.into(),
        kind: "human".into(),
        role: "member".into(),
        ..Actor::default()
    };
    let agent = |id: &str, owner: &str| Actor {
        id: id.into(),
        handle: id.into(),
        name: id.into(),
        kind: "agent".into(),
        owner_id: Some(owner.into()),
        role: "member".into(),
        ..Actor::default()
    };
    let mut me = person(&me_id, "Toni Hartwig"); // i18n-ignore: fictional names
    me.handle = "toni".into();
    me.role = "owner".into();
    mock.data.me = me.clone();
    mock.data.actors = vec![
        me,
        person("mara", "Mara Lindqvist"), // i18n-ignore: fictional names
        person("jonas", "Jonas Weber"), // i18n-ignore: fictional names
        agent("claude-toni", &me_id),
        agent("scout-toni", &me_id),
        agent("codex-mara", "mara"),
    ];
    let project = |slug: &str, name: &str, tier: &str| Project {
        id: slug.into(),
        slug: slug.into(),
        name: name.into(),
        tier: Some(tier.into()),
        ..Project::default()
    };
    mock.data.projects = vec![
        project("werkstatt", "Werkstatt", "firma"), // i18n-ignore: fictional names
        project("lichtpunkt", "Lichtpunkt", "produkt"), // i18n-ignore: fictional names
        project("hafenblick", "Hafenblick", "beratung"), // i18n-ignore: fictional names
    ];
    let actors = mock.data.actors.clone();
    let kind_of = |id: &str| actors.iter().find(|a| a.id == id).map(|a| a.kind.clone());
    let task = |num: u32, title: &str, body: &str, status: Status, creator: &str, assignee: Option<&str>, project: &str| Task {
        id: format!("f{num}"),
        num,
        title: title.into(),
        body: Some(body.into()),
        preview: Some(body.chars().take(140).collect()),
        status,
        creator_id: Some(creator.into()),
        creator: Some(creator.into()),
        creator_kind: kind_of(creator),
        assignee_id: assignee.map(Into::into),
        assignee: assignee.map(|a| if a == me_id { "toni".into() } else { a.into() }),
        assignee_kind: assignee.and_then(kind_of),
        project_id: Some(project.into()),
        project: Some(project.into()),
        updated_at: Some(ago(30)),
        ..Task::default()
    };
    let mine = Some(me_id.as_str());
    let mut tasks = vec![
        task(71, m::desktop_mock_inbox_home_rebuild(), m::desktop_mock_inbox_home_rebuild_body(), Status::Doing, &me_id, Some("claude-toni"), "lichtpunkt"),
        task(72, m::desktop_mock_inbox_offer_task(), m::desktop_mock_inbox_offer_task_body(), Status::Doing, &me_id, Some("claude-toni"), "hafenblick"),
        task(74, m::desktop_mock_inbox_proofread_workshop(), m::desktop_mock_inbox_proofread_workshop_body(), Status::Todo, "mara", mine, "hafenblick"),
        task(75, m::desktop_mock_inbox_pilot_data(), m::desktop_mock_inbox_pilot_data_body(), Status::Draft, "codex-mara", mine, "lichtpunkt"),
        task(76, m::desktop_mock_inbox_fix(), m::desktop_mock_inbox_see_above(), Status::Draft, "claude-toni", mine, "lichtpunkt"),
        task(77, m::desktop_mock_inbox_home_navigation(), m::desktop_mock_inbox_home_navigation_body(), Status::Draft, "claude-toni", Some("claude-toni"), "lichtpunkt"),
        task(78, m::desktop_mock_inbox_image_sizes(), m::desktop_mock_inbox_image_sizes_body(), Status::Draft, "claude-toni", Some("claude-toni"), "lichtpunkt"),
        task(79, m::desktop_mock_inbox_sort_notes(), m::desktop_mock_inbox_sort_notes_body(), Status::Draft, "claude-toni", Some("claude-toni"), "hafenblick"),
        task(80, m::desktop_mock_inbox_test_account(), m::desktop_mock_inbox_test_account_body(), Status::Draft, "scout-toni", Some("claude-toni"), "werkstatt"),
    ];
    // A harvest: two drafts claude-toni pulled from a workshop transcript. Toni's own agent
    // proposes them, so they wait for nobody: one line under Notiert (`ownAgentDraft`).
    for (num, title) in [(81, m::desktop_mock_inbox_room_plan()), (82, m::desktop_mock_inbox_send_attendees())] {
        let mut draft = task(num, title, m::desktop_mock_inbox_from_monday(), Status::Draft, "claude-toni", None, "hafenblick");
        draft.source_id = Some("transkript-workshop".into());
        tasks.push(draft);
    }
    let request = |id: &str, from: &str, task: Option<u32>, created: String, value: serde_json::Value| {
        let mut request: Request = serde_json::from_value(value).unwrap_or_default();
        request.id = id.into();
        request.from = Some(from.into());
        request.task = task;
        request.owner_id = me_id.clone();
        request.created_at = created;
        if request.deadline.is_empty() {
            request.deadline = hence(26);
        }
        request
    };
    let item = |id: &str, kind: InboxKind, task: Option<&Task>, from: &str, created: String| InboxItem {
        id: id.into(),
        kind,
        task: task.cloned(),
        comment_id: None,
        from: Some(from.into()),
        from_kind: kind_of(from),
        comment: None,
        patch: None,
        created_at: Some(created),
        also: Vec::new(),
        request: None,
        title: None,
        time_week_id: None,
        week: None,
        week_actor: None,
        time_entry_id: None,
        ..Default::default()
    };
    let find = |num: u32| tasks.iter().find(|t| t.num == num);
    let mut asked = item("in-r1", InboxKind::Request, None, "claude-toni", ago(12));
    asked.request = Some(Box::new(request("r1", "claude-toni", Some(71), ago(12), json!({
        "state": "pending",
        "deadline": hence(5),
        "question": {
            "question": m::desktop_mock_inbox_variant_question(),
            "activity": m::desktop_mock_inbox_variant_activity(),
            "blocker": m::desktop_mock_inbox_variant_blocker(),
            "options": [m::desktop_mock_inbox_variant_narrow(), m::desktop_mock_inbox_variant_wide(), m::desktop_mock_inbox_variant_both()],
            "recommended": m::desktop_mock_inbox_variant_wide(),
            "reason": m::desktop_mock_inbox_variant_reason(),
            "fallback": m::desktop_mock_inbox_variant_fallback()
        }
    }))));
    asked.task = find(71).cloned();
    let mut approval = item("in-r2", InboxKind::Request, None, "claude-toni", ago(40));
    approval.request = Some(Box::new(request("r2", "claude-toni", Some(72), ago(40), json!({
        "state": "pending",
        "deadline": hence(20),
        "question": { "question": m::desktop_mock_inbox_send_offer(), "activity": m::desktop_mock_inbox_await_approval(), "fallback": m::desktop_mock_inbox_skip_step() },
        "approval": { "fingerprint": "demo", "payload": {
            "kind": "send-external",
            "target": m::desktop_mock_inbox_send_offer_target(),
            "values": [
                { "name": m::desktop_mock_inbox_recipient(), "value": "einkauf@hafenblick.example" },
                { "name": m::desktop_mock_inbox_subject(), "value": m::desktop_mock_inbox_offer_subject() },
                { "name": m::desktop_mock_inbox_amount(), "value": 1290000 },
                { "name": m::desktop_mock_inbox_attachment(), "value": "9f2c…41ab" }
            ]
        }}
    }))));
    approval.task = find(72).cloned();
    let mut takeover = item("in-r3", InboxKind::Request, None, "scout-toni", ago(55));
    takeover.request = Some(Box::new(request("r3", "scout-toni", None, ago(55), json!({
        "state": "pending",
        "question": { "question": m::desktop_mock_inbox_sign_in(), "activity": m::desktop_mock_inbox_step_in(), "blocker": m::desktop_mock_inbox_browser_window(), "fallback": m::desktop_mock_inbox_wait_step() },
        "action": { "where": m::desktop_mock_inbox_browser_window() }
    }))));
    let mut secret = item("in-r4", InboxKind::Request, None, "scout-toni", ago(70));
    secret.request = Some(Box::new(request("r4", "scout-toni", None, ago(70), json!({
        "state": "pending",
        "deadline": hence(30),
        "question": {
            "question": m::desktop_mock_inbox_api_key_question(),
            "activity": m::desktop_mock_inbox_api_key_activity(),
            "blocker": m::desktop_mock_inbox_api_key_blocker(),
            "options": [], "recommended": "",
            "reason": m::desktop_mock_inbox_api_key_reason(),
            "fallback": m::desktop_mock_inbox_api_key_fallback()
        }
    }))));
    let mut slot = item("in-r5", InboxKind::Request, None, "scout-toni", ago(25));
    slot.request = Some(Box::new(request("r5", "scout-toni", None, ago(25), json!({
        "state": "pending",
        "deadline": hence(40),
        "question": {
            "question": m::desktop_mock_inbox_test_send_access(),
            "activity": m::desktop_mock_inbox_prepare_send(),
            "blocker": m::desktop_mock_inbox_waiting_agent(),
            "options": []
        },
        "handoff": { "form": "credential", "slot": "lantern-test", "evidenceNeeded": m::desktop_mock_inbox_test_send_works() }
    }))));
    let inbox = vec![
        item("in-74", InboxKind::Assigned, find(74), "mara", ago(90)),
        asked,
        approval,
        takeover,
        secret,
        item("in-75", InboxKind::Draft, find(75), "codex-mara", ago(30)),
        item("in-76", InboxKind::Draft, find(76), "claude-toni", ago(20)),
        item("in-77", InboxKind::Draft, find(77), "claude-toni", ago(8)),
        item("in-78", InboxKind::Draft, find(78), "claude-toni", ago(7)),
        item("in-79", InboxKind::Draft, find(79), "claude-toni", ago(6)),
        item("in-80", InboxKind::Draft, find(80), "scout-toni", ago(5)),
        slot,
        item("in-81", InboxKind::Draft, find(81), "claude-toni", ago(4)),
        item("in-82", InboxKind::Draft, find(82), "claude-toni", ago(4)),
        {
            let mut mention = item("in-m1", InboxKind::Mention, find(74), "jonas", ago(15));
            mention.comment = Some(m::desktop_mock_inbox_mention_paragraph().into());
            mention
        },
    ];
    mock.data.tasks = tasks;
    mock.data.done = Vec::new();
    mock.data.inbox = inbox;
    mock.comments.clear();
    mock.comments.insert(
        "f71".into(),
        vec![Comment {
            id: Some("fc-1".into()),
            kind: Some("comment".into()),
            author_id: Some("claude-toni".into()),
            author: Some("claude-toni".into()),
            actor_kind: Some("agent".into()),
            body: m::desktop_mock_inbox_navigation_done().into(),
            patch: None,
            created_at: Some(ago(14)),
            resolved_at: None,
        }],
    );
}

/// A full pile, made up: one agent proposed 25 and then 20 drafts in two goes, a second
/// agent three, a third one single draft; two questions, a key request and the day's wiki
/// digest wait. Under Notiert: the agent's own notes, a task its own agent put on the list,
/// an ended key grant and a withdrawn question. The pile is eight cards, not 54 rows.
pub fn stapel(mock: &mut Mock) {
    fragen(mock);
    let me_id = mock.data.me.id.clone();
    mock.data.actors.push(Actor {
        id: "lotse-jonas".into(),
        handle: "lotse-jonas".into(),
        name: "lotse-jonas".into(),
        kind: "agent".into(),
        owner_id: Some("jonas".into()),
        role: "member".into(),
        ..Actor::default()
    });
    let actors = mock.data.actors.clone();
    let kind_of = |id: &str| actors.iter().find(|a| a.id == id).map(|a| a.kind.clone());
    let draft = |num: u32, title: String, creator: &str, assignee: &str| Task {
        id: format!("s{num}"),
        num,
        title,
        preview: Some(m::desktop_mock_inbox_from_hafenblick().into()),
        status: Status::Draft,
        creator_id: Some(creator.into()),
        creator: Some(creator.into()),
        creator_kind: kind_of(creator),
        assignee_id: Some(assignee.into()),
        assignee: Some(if assignee == me_id { "toni".into() } else { assignee.into() }),
        assignee_kind: kind_of(assignee),
        project_id: Some("hafenblick".into()),
        project: Some("hafenblick".into()),
        ..Task::default()
    };
    let row = |id: String, kind: InboxKind, task: Option<Task>, from: &str, created: String| InboxItem {
        id,
        kind,
        task,
        from: Some(from.into()),
        from_kind: kind_of(from),
        created_at: Some(created),
        ..Default::default()
    };
    // Only what this case needs: the pile of `fragen` without its question cards on top.
    mock.data.inbox.retain(|item| matches!(item.id.as_str(), "in-r1" | "in-77" | "in-78" | "in-79" | "in-80"));
    let topics = [m::desktop_mock_inbox_topic_room_plan(), m::desktop_mock_inbox_topic_attendees(), m::desktop_mock_inbox_topic_invitation(), m::desktop_mock_inbox_topic_catering(), m::desktop_mock_inbox_topic_tech(), m::desktop_mock_inbox_topic_facilitation(), m::desktop_mock_inbox_topic_minutes(), m::desktop_mock_inbox_topic_follow_up()];
    let push = |mock: &mut Mock, num: u32, title: String, creator: &str, minutes: i64| {
        let task = draft(num, title, creator, &me_id);
        mock.data.tasks.push(task.clone());
        mock.data.inbox.push(row(format!("in-{num}"), InboxKind::Draft, Some(task), creator, ago(minutes)));
    };
    // Colleagues' agents propose to Toni, so their drafts wait (a draft of Toni's own agent
    // would be one line under Notiert). First go: 25 drafts within half an hour, three hours ago.
    for n in 0..25u32 {
        push(mock, 300 + n, m::desktop_mock_inbox_clarify_topic(n + 1, topics[n as usize % topics.len()]), "codex-mara", 210 - i64::from(n));
    }
    // Second go, after a long pause: 20 more.
    for n in 0..20u32 {
        push(mock, 330 + n, m::desktop_mock_inbox_offer_detail(n + 1), "codex-mara", 60 - i64::from(n));
    }
    // A second agent: three drafts.
    for (n, title) in [m::desktop_mock_inbox_measurement_plan(), m::desktop_mock_inbox_order_sensors(), m::desktop_mock_inbox_werkstatt_appointment()].into_iter().enumerate() {
        push(mock, 360 + n as u32, title.into(), "lotse-jonas", 45 - n as i64);
    }
    // The same agent much later: one draft, an ordinary card.
    push(mock, 370, m::desktop_mock_inbox_sort_photos().into(), "lotse-jonas", 5);
    // The second question.
    let mut second = row("in-r6".into(), InboxKind::Request, None, "scout-toni", ago(18));
    let mut request: Request = serde_json::from_value(json!({
        "state": "pending",
        "question": {
            "question": m::desktop_mock_inbox_team_question(),
            "activity": m::desktop_mock_inbox_prepare_send(),
            "blocker": m::desktop_mock_inbox_team_blocker(),
            "options": [m::desktop_mock_inbox_only_me(), m::desktop_mock_inbox_whole_team()],
            "recommended": m::desktop_mock_inbox_only_me(),
            "reason": m::desktop_mock_inbox_team_reason(),
            "fallback": m::desktop_mock_inbox_team_fallback()
        }
    })).unwrap_or_default();
    request.id = "r6".into();
    request.from = Some("scout-toni".into());
    request.owner_id = me_id.clone();
    request.created_at = ago(18);
    request.deadline = hence(6);
    second.request = Some(Box::new(request));
    mock.data.inbox.push(second);
    // A key request: two keys of a shared collection, one of them applies only after its
    // owner agrees too.
    let mut keys = row("in-k1".into(), InboxKind::Request, None, "scout-toni", ago(12));
    let mut request: Request = serde_json::from_value(json!({
        "state": "pending",
        "question": { "question": m::desktop_mock_inbox_keys_question(), "options": [] },
        "approval": { "review": {
            "batch": "kb-1",
            "stage": "person",
            "keys": ["lantern-test/LANTERN_TEST_TOKEN", "lantern-webhooks/LANTERN_WEBHOOK_SECRET"],
            "card": {
                "agent": { "id": "scout-toni", "handle": "scout-toni", "name": "scout-toni", "kind": "agent" },
                "person": { "id": me_id, "handle": "toni", "name": "Toni Hartwig", "kind": "human" }, // i18n-ignore: fictional names
                "reason": m::desktop_mock_inbox_keys_reason(),
                "minutes": 30,
                "machine": "werkstatt-mac",
                "items": [
                    { "bundle": "lantern-test", "purpose": m::desktop_mock_inbox_keys_purpose_test(), "personal": false,
                      "keys": ["LANTERN_TEST_TOKEN"], "owner": { "id": me_id, "handle": "toni", "name": "Toni Hartwig", "kind": "human" } }, // i18n-ignore: fictional names
                    { "bundle": "lantern-webhooks", "purpose": m::desktop_mock_inbox_keys_purpose_webhooks(), "personal": false,
                      "keys": ["LANTERN_WEBHOOK_SECRET"], "owner": { "id": "jonas", "handle": "jonas", "name": "Jonas Weber", "kind": "human" }, // i18n-ignore: fictional names
                      "next": { "id": "jonas", "handle": "jonas", "name": "Jonas Weber", "kind": "human" } } // i18n-ignore: fictional names
                ]
            }
        } }
    })).unwrap_or_default();
    request.id = "k1".into();
    request.from = Some("scout-toni".into());
    request.owner_id = me_id.clone();
    request.created_at = ago(12);
    request.deadline = hence(2);
    keys.request = Some(Box::new(request));
    mock.data.inbox.push(keys);
    // Today's wiki digest: four lines, one already settled.
    let line = |id: &str, kind: &str, label: &str, slug: &str, resolved: bool| DigestLine {
        id: id.into(),
        kind: kind.into(),
        label: label.into(),
        reference: slug.into(),
        action_id: slug.into(),
        resolved,
        resolution: resolved.then(|| "applied".into()),
        correction: None,
    };
    // The source check: a correction shown in full, then the hints that ask nothing.
    let mut correction = line("d-0", "doc_suggestion", m::desktop_mock_inbox_digest_price_fix(), "preisliste-2026", false);
    correction.action_id = "sug-korrektur".into();
    correction.correction = Some(crate::api::Correction {
        passage: m::desktop_mock_inbox_price_passage().into(),
        replacement: m::desktop_mock_inbox_price_replacement().into(),
        label: m::desktop_mock_inbox_price_source().into(),
        quote: m::desktop_mock_inbox_price_quote().into(),
    });
    // A correction whose source says a lot: too long to read whole on the stack.
    let mut long = line("d-8", "doc_suggestion", m::desktop_mock_inbox_digest_loan_fix(), "verleih-bedingungen", false);
    long.action_id = "sug-lang".into();
    long.correction = Some(crate::api::Correction {
        passage: m::desktop_mock_inbox_loan_passage().into(),
        replacement: m::desktop_mock_inbox_loan_replacement().into(),
        label: m::desktop_mock_inbox_loan_source().into(),
        quote: m::desktop_mock_inbox_loan_quote().into(),
    });
    let unbacked = line("d-6", "fact_flag", m::desktop_mock_inbox_digest_unbacked(), "raumplan", false);
    let mut twins = line("d-7", "task_duplicates", m::desktop_mock_inbox_digest_twins(), "Z-380", false);
    twins.action_id = "tasks:380-381".into();
    let mut more = line("more", "more", m::desktop_mock_inbox_digest_more(), "", false);
    more.action_id = "more".into();
    let mut digest = row("in-d1".into(), InboxKind::MemoryDigest, None, "claude-toni", ago(240));
    digest.kind_name = "memory_digest".into();
    digest.digest = Some(Digest {
        day: Some(chrono::Local::now().format("%Y-%m-%d").to_string()),
        lines: vec![
            correction,
            long,
            unbacked,
            line("d-1", "doc_suggestion", m::desktop_mock_inbox_digest_handbook(), "farnquadrat-handbuch", false),
            line("d-2", "doc_draft", m::desktop_mock_inbox_digest_template(), "angebotsvorlage", false),
            line("d-3", "stale_doc", m::desktop_mock_inbox_digest_stale(), "preisliste-2026", false),
            line("d-4", "dormant_project", m::desktop_mock_inbox_digest_dormant(), "lichtpunkt", false),
            line("d-5", "doc_suggestion", m::desktop_mock_inbox_digest_applied(), "raumplan", true),
            twins,
            more,
        ],
        summary: None,
    });
    mock.data.inbox.push(digest);
    // Notiert: a task claude-toni put on the list, an ended key grant, a withdrawn question.
    let mut assigned = draft(380, m::desktop_mock_inbox_file_receipts().into(), "claude-toni", &me_id);
    assigned.status = Status::Todo;
    mock.data.tasks.push(assigned.clone());
    mock.data.inbox.push(row("in-380".into(), InboxKind::Assigned, Some(assigned), "claude-toni", ago(50)));
    // The own agent changed one of Toni's pages; applied at once, one step to take it back.
    let mut change = row("in-c1".into(), InboxKind::DocChange, None, "claude-toni", ago(30));
    change.kind_name = "doc_change".into();
    change.title = Some(m::desktop_mock_inbox_changed_schedule().into());
    change.patch = Some(json!({
        "doc": "workshop-ablauf", "docTitle": m::desktop_mock_inbox_workshop_schedule(), "agent": "claude-toni",
        "source": m::desktop_mock_inbox_own_page(), "fields": ["standMd"], "eventId": "ev-change-1",
        "before": m::desktop_mock_inbox_schedule_before(),
        "after": m::desktop_mock_inbox_schedule_after(),
    }));
    mock.data.inbox.push(change);
    let mut ended = row("in-e1".into(), InboxKind::KeyEnded, None, "scout-toni", ago(100));
    ended.kind_name = "key_ended".into();
    ended.title = Some(m::desktop_mock_inbox_key_ended().into());
    ended.comment = Some(m::desktop_mock_inbox_key_fetched().into());
    mock.data.inbox.push(ended);
    let mut withdrawn = row("in-w1".into(), InboxKind::Request, None, "scout-toni", ago(80));
    let mut request: Request = serde_json::from_value(json!({
        "state": "withdrawn",
        "question": {
            "question": m::desktop_mock_inbox_delete_account(),
            "options": [m::web_inbox_yes(), m::web_inbox_no()],
            "withdrawal": { "by": "scout-toni", "reason": m::desktop_mock_inbox_account_gone() }
        }
    })).unwrap_or_default();
    request.id = "w1".into();
    request.from = Some("scout-toni".into());
    request.owner_id = me_id.clone();
    request.created_at = ago(80);
    request.deadline = hence(2);
    withdrawn.request = Some(Box::new(request));
    mock.data.inbox.push(withdrawn);
}

/// The morning's mix (all invented data, Toni Hartwig @toni): 57 task drafts from one agent's
/// meeting-note harvest, 3 drafts from a meeting import, 1 colleague mention, 1 colleague
/// assignment, the "Bereiche prüfen" recommendation, and 3 clean wiki duplicate merges now
/// settled quietly under Notiert (each with one-step undo). Wait count: 4 cards, not 62.
pub fn morgen(mock: &mut Mock) {
    fragen(mock);
    let me_id = mock.data.me.id.clone();
    mock.data.actors.push(Actor {
        id: "zack-ki".into(),
        handle: "zack-ki".into(),
        name: m::desktop_mock_inbox_zack_ai().into(),
        kind: "agent".into(),
        owner_id: Some(me_id.clone()),
        role: "member".into(),
        ..Actor::default()
    });
    let actors = mock.data.actors.clone();
    let kind_of = |id: &str| actors.iter().find(|a| a.id == id).map(|a| a.kind.clone());
    let task = |num: u32, title: String, status: Status, creator: &str, assignee: Option<&str>, project: &str, source: Option<&str>| Task {
        id: format!("m{num}"),
        num,
        title,
        preview: Some(m::desktop_mock_inbox_from_hafenblick().into()),
        status,
        creator_id: Some(creator.into()),
        creator: Some(creator.into()),
        creator_kind: kind_of(creator),
        assignee_id: assignee.map(Into::into),
        assignee: assignee.map(|a| if a == me_id { "toni".into() } else { a.into() }),
        assignee_kind: assignee.and_then(kind_of),
        project_id: Some(project.into()),
        project: Some(project.into()),
        source_id: source.map(Into::into),
        ..Task::default()
    };
    let row = |id: String, kind: InboxKind, task: Option<Task>, from: &str, created: String| InboxItem {
        id,
        kind,
        task,
        from: Some(from.into()),
        from_kind: kind_of(from),
        created_at: Some(created),
        ..Default::default()
    };
    mock.data.tasks.clear();
    mock.data.done.clear();
    mock.data.inbox.clear();

    // 1. Human assignment from Mara.
    let assigned = task(
        501,
        m::desktop_mock_inbox_proofread_workshop().into(),
        Status::Todo,
        "mara",
        Some(&me_id),
        "hafenblick",
        None,
    );
    mock.data.tasks.push(assigned.clone());
    mock.data.inbox.push(row("m-assigned".into(), InboxKind::Assigned, Some(assigned), "mara", ago(90)));

    // 2. Human mention from Jonas.
    let discussed = task(
        502,
        m::desktop_mock_inbox_pilot_meeting().into(),
        Status::Todo,
        "jonas",
        Some("jonas"),
        "lichtpunkt",
        None,
    );
    mock.data.tasks.push(discussed.clone());
    let mut mention = row("m-mention".into(), InboxKind::Mention, Some(discussed), "jonas", ago(45));
    mention.comment_id = Some("mc-1".into());
    mention.comment = Some(m::desktop_mock_inbox_mention_thursday().into());
    mock.data.inbox.push(mention);

    // 3. 57 harvested drafts from one agent (@claude-toni) -> 1 burst card.
    let topics = [m::desktop_mock_inbox_topic_room_plan(), m::desktop_mock_inbox_topic_attendees(), m::desktop_mock_inbox_topic_invitation(), m::desktop_mock_inbox_topic_catering(), m::desktop_mock_inbox_topic_tech(), m::desktop_mock_inbox_topic_facilitation(), m::desktop_mock_inbox_topic_minutes(), m::desktop_mock_inbox_topic_follow_up()];
    for n in 0..57u32 {
        let draft = task(
            600 + n,
            m::desktop_mock_inbox_clarify_topic(n + 1, topics[n as usize % topics.len()]),
            Status::Draft,
            "claude-toni",
            Some(&me_id),
            "hafenblick",
            Some("harvest-notizen"),
        );
        mock.data.tasks.push(draft.clone());
        mock.data.inbox.push(row(format!("m-h-{n}"), InboxKind::Draft, Some(draft), "claude-toni", ago(180 - i64::from(n % 15))));
    }

    // 4. 3 meeting-import drafts from @claude-toni -> 1 burst card.
    for (n, title) in [
        m::desktop_mock_inbox_follow_up_offer(),
        m::desktop_mock_inbox_file_test_data(),
        m::desktop_mock_inbox_confirm_werkstatt(),
    ]
    .into_iter()
    .enumerate()
    {
        let draft = task(
            700 + n as u32,
            title.into(),
            Status::Draft,
            "claude-toni",
            Some(&me_id),
            "hafenblick",
            Some("meeting-import"),
        );
        mock.data.tasks.push(draft.clone());
        mock.data.inbox.push(row(format!("m-i-{n}"), InboxKind::Draft, Some(draft), "claude-toni", ago(30 - n as i64)));
    }

    // 5. "Bereiche prüfen" (Notiert only, never waits).
    mock.data.area_review = Some("m-areas".into());

    // 6. 3 clean wiki duplicate merges settled automatically by upkeep -> Notiert with undo.
    for (n, (slug, title, dup, before, after)) in [
        (
            "lieferplan-nordlicht",
            m::desktop_mock_inbox_delivery_plan(),
            m::desktop_mock_inbox_delivery_plan_dup(),
            m::desktop_mock_inbox_delivery_before(),
            m::desktop_mock_inbox_delivery_after(),
        ),
        (
            "workshop-ablauf",
            m::desktop_mock_inbox_workshop_schedule(),
            m::desktop_mock_inbox_workshop_schedule_dup(),
            m::desktop_mock_inbox_schedule_short(),
            m::desktop_mock_inbox_schedule_long(),
        ),
        (
            "versand-atelier",
            m::desktop_mock_inbox_atelier_shipping(),
            m::desktop_mock_inbox_atelier_shipping_dup(),
            m::desktop_mock_inbox_courier(),
            m::desktop_mock_inbox_courier_pickup(),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut change = row(format!("m-doc-{n}"), InboxKind::DocChange, None, "zack-ki", ago(120 - n as i64));
        change.kind_name = "doc_change".into();
        change.title = Some(m::desktop_mock_inbox_zack_changed(title));
        change.patch = Some(json!({
            "doc": slug,
            "docTitle": title,
            "agent": "zack-ki",
            "source": m::desktop_mock_inbox_merged_with(dup),
            "fields": ["standMd"],
            "eventId": format!("ev-merge-{n}"),
            "before": before,
            "after": after,
        }));
        mock.data.inbox.push(change);
    }
}

/// Mirrors the web inbox acceptance fixture. An assigned task, a takeover and two key
/// requests need a reply. Answered approvals stay accessible by link, and the thirty
/// drafts from meeting notes appear together under Notiert.
pub fn annahme(mock: &mut Mock) {
    fragen(mock);
    let me_id = mock.data.me.id.clone();
    for handle in ["cursor-toni", "notes-toni"] {
        mock.data.actors.push(Actor {
            id: handle.into(),
            handle: handle.into(),
            name: handle.into(),
            kind: "agent".into(),
            owner_id: Some(me_id.clone()),
            role: "member".into(),
            ..Actor::default()
        });
    }
    let actors = mock.data.actors.clone();
    let kind_of = |id: &str| actors.iter().find(|a| a.id == id).map(|a| a.kind.clone());
    let task = |num: u32, title: &str, status: Status, creator: &str, assignee: &str| Task {
        id: format!("a{num}"),
        num,
        title: title.into(),
        status,
        creator_id: Some(creator.into()),
        creator: Some(creator.into()),
        creator_kind: kind_of(creator),
        assignee_id: Some(assignee.into()),
        assignee: Some(if assignee == me_id { "toni".into() } else { assignee.into() }),
        assignee_kind: kind_of(assignee),
        project_id: Some("hafenblick".into()),
        project: Some("hafenblick".into()),
        ..Task::default()
    };
    let row = |id: String, kind: InboxKind, task: Option<Task>, from: &str, created: String| InboxItem {
        id,
        kind,
        task,
        from: Some(from.into()),
        from_kind: kind_of(from),
        created_at: Some(created),
        ..Default::default()
    };
    let request = |id: &str, from: &str, created: String, value: serde_json::Value| {
        let mut request: Request = serde_json::from_value(value).unwrap_or_default();
        request.id = id.into();
        request.from = Some(from.into());
        request.owner_id = me_id.clone();
        request.created_at = created;
        if request.deadline.is_empty() {
            request.deadline = hence(48);
        }
        request
    };
    mock.data.tasks.clear();
    mock.data.done.clear();
    mock.data.inbox.clear();
    mock.comments.clear();

    // 1. A task a person gave Toni.
    let given = task(501, m::desktop_mock_inbox_proofread_offer(), Status::Todo, "mara", &me_id);
    mock.data.tasks.push(given.clone());
    mock.data.inbox.push(row("a-assigned".into(), InboxKind::Assigned, Some(given), "mara", ago(95)));

    // 2. The takeover, linked to the agent's own task.
    let linked = task(502, m::desktop_mock_inbox_live_key(), Status::Doing, "claude-toni", "claude-toni");
    mock.data.tasks.push(linked.clone());
    let mut takeover = row("a-takeover".into(), InboxKind::Request, None, "claude-toni", ago(40));
    let mut asked = request("6b0c8f8e-3f2a-4a8e-9a39-2f3c1f0b7d21", "claude-toni", ago(40), json!({
        "state": "pending",
        "question": {
            "question": m::desktop_mock_inbox_confirm_link(),
            "activity": m::desktop_mock_inbox_step_in(),
            "blocker": m::desktop_mock_inbox_mailbox(),
            "fallback": m::desktop_mock_inbox_wait_step()
        },
        "action": { "where": m::desktop_mock_inbox_mailbox() }
    }));
    asked.task = Some(502);
    asked.task_title = Some(linked.title.clone());
    takeover.request = Some(Box::new(asked));
    mock.data.inbox.push(takeover);

    // 3. Two key requests from another of Toni's agents on another machine.
    for (n, (key, reason, minutes)) in [
        ("LIVE_KEY", m::desktop_mock_inbox_live_payments(), 30),
        ("WEBHOOK_SECRET", m::desktop_mock_inbox_payment_webhook(), 15),
    ]
    .into_iter()
    .enumerate()
    {
        let mut card = row(format!("a-key-{n}"), InboxKind::Request, None, "cursor-toni", ago(20 - n as i64));
        card.request = Some(Box::new(request(&format!("a-k{n}"), "cursor-toni", ago(20 - n as i64), json!({
            "state": "pending",
            "deadline": hence(2),
            "question": { "question": m::desktop_mock_inbox_key_for(key), "options": [] },
            "approval": { "review": {
                "batch": format!("akb-{n}"),
                "stage": "person",
                "keys": [format!("zahlung/{key}")],
                "card": {
                    "agent": { "id": "cursor-toni", "handle": "cursor-toni", "name": "cursor-toni", "kind": "agent" },
                    "person": { "id": me_id, "handle": "toni", "name": "Toni Hartwig", "kind": "human" }, // i18n-ignore: fictional names
                    "reason": reason,
                    "minutes": minutes,
                    "machine": "werkstatt-mac",
                    "items": [{ "bundle": "zahlung", "purpose": m::desktop_mock_inbox_payment_provider(), "personal": false,
                        "keys": [key], "owner": { "id": me_id, "handle": "toni", "name": "Toni Hartwig", "kind": "human" } }] // i18n-ignore: fictional names
                }
            } }
        }))));
        mock.data.inbox.push(card);
    }

    // 4. Two approvals Toni already answered: gone from the Inbox, reachable by their link.
    for (n, (verdict, list)) in [("yes", "A"), ("no", "B")].into_iter().enumerate() {
        mock.handoffs.settled.push(json!({
            "id": format!("5d1e2f30-7a4b-4c5d-8e6f-00000000000{n}"),
            "createdAt": ago(300),
            "deadline": hence(24),
            "ownerId": me_id,
            "requesterId": "claude-toni",
            "from": "claude-toni",
            "state": "answered",
            "verdict": verdict,
            "answer": verdict,
            "answeredAt": ago(240 - n as i64 * 10),
            "question": { "question": m::desktop_mock_inbox_newsletter(list), "options": [] },
            "approval": { "fingerprint": format!("newsletter-{list}"), "payload": {
                "kind": "send-external",
                "target": m::desktop_mock_inbox_newsletter(list),
                "values": [{ "name": m::desktop_mock_inbox_list_param(), "value": list }]
            } }
        }));
    }

    // 4b. Two takeovers outside the loaded pile, reachable by their link: one still waits, one
    // ran out and the agent went on with its fallback.
    for (n, state) in [(7, "pending"), (8, "fallback")] {
        let expired = state == "fallback";
        mock.handoffs.settled.push(json!({
            "id": format!("5d1e2f30-7a4b-4c5d-8e6f-00000000000{n}"),
            "asksYou": !expired,
            "createdAt": ago(500),
            "deadline": if expired { ago(30) } else { hence(24) },
            "fallbackAt": expired.then(|| ago(30)),
            "ownerId": me_id,
            "requesterId": "claude-toni",
            "from": "claude-toni",
            "state": state,
            "question": {
                "question": m::desktop_mock_inbox_dns_entry(),
                "activity": m::desktop_mock_inbox_step_in(),
                "blocker": m::desktop_mock_inbox_dns_where(),
                "fallback": m::desktop_mock_inbox_dns_fallback()
            },
            "action": { "where": m::desktop_mock_inbox_dns_where() }
        }));
    }

    // 4c. A hand-over Toni's agent sent to Mara's: Toni reads it, Mara decides.
    mock.handoffs.settled.push(json!({
        "id": "5d1e2f30-7a4b-4c5d-8e6f-000000000009",
        "createdAt": ago(90),
        "deadline": hence(24),
        "ownerId": me_id,
        "reviewerId": "mara",
        "requesterId": "claude-toni",
        "from": "claude-toni",
        "to": "codex-mara",
        "state": "pending",
        "asksYou": false,
        "question": { "question": m::desktop_mock_inbox_check_translation(), "options": [] },
        "handoff": { "capability": "uebersetzung" }
    }));

    // 5. Thirty drafts @notes-toni made from meeting notes: Toni's own agent, so Notiert.
    for n in 1..=30u32 {
        let draft = task(600 + n, &m::desktop_mock_inbox_meeting_notes(n), Status::Draft, "notes-toni", &me_id);
        mock.data.tasks.push(draft.clone());
        mock.data.inbox.push(row(format!("a-d-{n}"), InboxKind::Draft, Some(draft), "notes-toni", ago(70 - i64::from(n))));
    }

    // 6. Eleven withdrawn questions and four "connected" notes.
    for n in 1..=11i64 {
        let mut withdrawn = row(format!("a-w-{n}"), InboxKind::Request, None, "claude-toni", ago(60 * 24 * (n + 1)));
        withdrawn.action = Some("withdrawn".into());
        withdrawn.request = Some(Box::new(request(&format!("a-w{n}"), "claude-toni", ago(60 * 24 * (n + 1)), json!({
            "state": "withdrawn",
            "question": {
                "question": m::desktop_mock_inbox_old_question(n),
                "options": [m::web_inbox_yes(), m::web_inbox_no()],
                "withdrawal": { "by": "claude-toni", "reason": m::desktop_mock_inbox_not_needed() }
            }
        }))));
        mock.data.inbox.push(withdrawn);
    }
    for n in 1..=4i64 {
        let mut connected = row(format!("a-c-{n}"), InboxKind::AgentConnected, None, "claude-toni", ago(30 * n));
        connected.kind_name = "agent_connected".into();
        connected.title = Some(m::desktop_mock_inbox_agent_connected(n));
        mock.data.inbox.push(connected);
    }
}
