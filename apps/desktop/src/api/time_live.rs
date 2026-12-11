//! Live proof of the time area's server calls: the desktop's own `Http` client
//! runs every time page and every time write once against a real Zack server,
//! and each write is checked through the REST API with a separate client.
//!
//! Opt-in, because it changes data on the server it is pointed at:
//!
//! ```sh
//! ZACK_LIVE_URL=http://localhost:4361 ZACK_LIVE_OWNER=zk_… ZACK_LIVE_MEMBER=zk_… \
//!   cargo test --locked live_time -- --ignored --nocapture
//! ```
//!
//! Expects the demo seed (`bun scripts/seed-demo.ts`): an owner, a member,
//! an agent and billable projects with client addresses.

use super::*;
use crate::api::{Api, Edit, Http, Loaded, Outcome, Page, client_builder};
use crate::config::Config;
use serde_json::{Value, json};

struct Live {
    url: String,
    owner_token: String,
    member_token: String,
}

#[cfg(test)]
impl Live {
    fn from_env() -> Option<Self> {
        Some(Self {
            url: std::env::var("ZACK_LIVE_URL").ok()?,
            owner_token: std::env::var("ZACK_LIVE_OWNER").ok()?,
            member_token: std::env::var("ZACK_LIVE_MEMBER").ok()?,
        })
    }

    fn http(&self, token: &str) -> Http {
        Http::new(Config {
            url: self.url.clone(),
            token: token.into(),
            id: "live-test".into(),
            app: false,
        })
        .unwrap()
    }

    /// An independent REST read, not through the desktop's code.
    fn rest(&self, token: &str, op: &str, body: Value) -> Value {
        let reply: Value = client_builder()
            .build()
            .unwrap()
            .post(format!("{}/api/v1/op/{op}", self.url))
            .bearer_auth(token)
            .json(&body)
            .send()
            .unwrap()
            .json()
            .unwrap();
        assert_eq!(reply["ok"], json!(true), "{op}: {reply}");
        reply["data"].clone()
    }

    fn rest_err(&self, token: &str, op: &str, body: Value) -> String {
        let reply: Value = client_builder()
            .build()
            .unwrap()
            .post(format!("{}/api/v1/op/{op}", self.url))
            .bearer_auth(token)
            .json(&body)
            .send()
            .unwrap()
            .json()
            .unwrap();
        assert_eq!(reply["ok"], json!(false), "{op} should be refused: {reply}");
        reply["error"]["code"].as_str().unwrap_or_default().to_string()
    }
}

fn load(api: &mut Http, page: TimePage) -> TimeLoaded {
    let label = format!("{page:?}");
    match api.load(&Page::Time(page)) {
        Ok(Loaded::Time(loaded)) => loaded,
        Ok(_) => panic!("{label}: wrong page"),
        Err(err) => panic!("{label}: {}", err.one_line()),
    }
}

fn write(api: &mut Http, edit: TimeEdit) -> Outcome {
    let label = format!("{edit:?}");
    api.edit(Edit::Time(edit))
        .unwrap_or_else(|err| panic!("{}: {}", label.chars().take(120).collect::<String>(), err.one_line()))
}

fn entries(live: &Live, token: &str, actor: &str, from: &str, to: &str) -> Vec<Value> {
    live.rest(token, "time.list", json!({ "actor": actor, "from": from, "to": to, "limit": 500 }))["entries"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn find<'a>(list: &'a [Value], description: &str) -> Option<&'a Value> {
    list.iter().find(|e| e["description"] == json!(description))
}

#[test]
#[ignore = "changes data on a live server; needs ZACK_LIVE_URL, ZACK_LIVE_OWNER, ZACK_LIVE_MEMBER"]
fn live_time_operations() {
    let Some(live) = Live::from_env() else {
        eprintln!("ZACK_LIVE_* not set; skipped");
        return;
    };
    let owner_token = live.owner_token.clone();
    let member_token = live.member_token.clone();
    let mut owner = live.http(&owner_token);
    let mut member = live.http(&member_token);
    let zone = DEFAULT_ZONE;
    let today = local_date_utc(Utc::now(), zone);
    let week = monday(&today);
    let prev = plus_days(&week, -7);
    let past = plus_days(&week, -14);
    let me = live.rest(&owner_token, "me", json!({}))["handle"].as_str().unwrap().to_string();
    let member_handle = live.rest(&member_token, "me", json!({}))["handle"]
        .as_str().expect("member handle").to_owned();
    let projects = live.rest(&owner_token, "project.list", json!({}));
    let project = projects.as_array().unwrap().iter()
        .find(|row| row["client"]["id"].is_string() && row["hourlyRateCents"].is_number())
        .expect("a billable project with a client and hourly rate");
    let billable_project = project["slug"].as_str().expect("project slug").to_owned();
    let agent = live.rest(&owner_token, "actor.list", json!({}))
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["kind"] == json!("agent") && a["disabledAt"].is_null())
        .map(|a| a["handle"].as_str().unwrap().to_string())
        .expect("an agent");
    let task_num = live.rest(&owner_token, "task.list", json!({ "limit": 5 }))[0]["num"].as_u64().unwrap() as u32;
    let ok = |what: &str| eprintln!("  ✓ {what}");

    // Reads: every page the time area loads.
    let year: i32 = today[..4].parse().unwrap();
    let range = (week.clone(), plus_days(&week, 6));
    let report = ReportQuery {
        from: prev.clone(),
        to: range.1.clone(),
        group_by: vec!["project".into(), "person".into()],
        person: None,
        project: None,
        client: None,
        task: None,
        billable: None,
        invoiced: None,
    };
    for page in [
        TimePage::Status,
        TimePage::Active,
        TimePage::Settings,
        TimePage::Clients,
        TimePage::Preferences,
        TimePage::Favourites,
        TimePage::Holidays(year),
        TimePage::Budgets,
        TimePage::Invoices,
        TimePage::SuggestDay(today.clone()),
        TimePage::DayEntries { actor: me.clone(), week: week.clone() },
        TimePage::TodayEntries { actor: me.clone(), day: today.clone() },
        TimePage::Week { actor: Some(me.clone()), week: week.clone() },
        TimePage::TodayWeek { actor: me.clone(), week: week.clone() },
        TimePage::Audit { actor: None, from: range.0.clone(), to: range.1.clone() },
        TimePage::Overview { from: range.0.clone(), to: range.1.clone() },
        TimePage::TeamTasks { from: range.0.clone(), to: range.1.clone() },
        TimePage::Report(report.clone()),
        TimePage::ReportChart(report.clone()),
        TimePage::ReportDrill(ListQuery { actor: Some("*".into()), from: Some(prev.clone()), to: Some(range.1.clone()), ..Default::default() }),
        TimePage::BillingOpen(ListQuery {
            actor: Some("*".into()),
            billable: Some(true),
            invoiced: Some(false),
            finished_only: true,
            ..Default::default()
        }),
        TimePage::Absences { from: range.0.clone(), to: range.1.clone(), actor: Some(me.clone()) },
        TimePage::Balance { from: range.0.clone(), to: range.1.clone(), actor: Some(me.clone()) },
        TimePage::Balance { from: range.0.clone(), to: range.1.clone(), actor: Some("*".into()) },
        TimePage::TaskEntries(task_num),
        TimePage::ProjectReport("flockentakt-brennplan".into(), today.clone()),
        TimePage::TaskSearch("Portal".into()),
        TimePage::ReviewWeek { actor: member_handle.clone(), week: prev.clone() },
        TimePage::ReviewAudit { actor: member_handle.clone(), week: prev.clone() },
    ] {
        load(&mut owner, page);
    }
    let some_entry = entries(&live, &owner_token, "*", &prev, &range.1)
        .first()
        .map(|e| e["id"].as_str().unwrap().to_string());
    if let Some(id) = some_entry {
        load(&mut owner, TimePage::FindingEntries(vec![id]));
    }
    ok("every time page loads for the owner");

    // The line: the server reads it, the desktop acts on the reading.
    let TimeLoaded::Parse(start) = load(&mut owner, TimePage::Parse { text: "Brennplan Review".into(), day: today.clone(), language: crate::i18n::Lang::De }) else {
        panic!("parse")
    };
    assert_eq!(start.action.as_deref(), Some("start"), "{}", start.summary);
    eprintln!("    time.phrase: {} · {} choices", start.summary, start.choices.len());
    let line_text = format!("2h gestern Live-Prüfung Zeile {}", Utc::now().timestamp());
    let TimeLoaded::Parse(add) = load(&mut owner, TimePage::Parse { text: line_text.clone(), day: today.clone(), language: crate::i18n::Lang::De }) else {
        panic!("parse")
    };
    assert_eq!(add.action.as_deref(), Some("add"), "{}", add.summary);
    let added = write(&mut owner, TimeEdit::AddRaw(add.entry.clone().unwrap()));
    let yesterday = plus_days(&today, -1);
    let list = entries(&live, &owner_token, &me, &yesterday, &yesterday);
    let from_line = find(&list, add.entry.as_ref().unwrap()["description"].as_str().unwrap_or(""))
        .or_else(|| list.iter().find(|e| e["description"].as_str().is_some_and(|d| d.contains("Live-Prüfung Zeile"))))
        .expect("line entry on yesterday");
    assert_eq!(from_line["seconds"], json!(7200));
    owner.edit(Edit::Undo(added.undo.unwrap())).unwrap();
    assert!(entries(&live, &owner_token, &me, &yesterday, &yesterday)
        .iter()
        .all(|e| e["id"] != from_line["id"]));
    ok("time.phrase → time.add from the line, undo");

    // Timer: start, switch, stop, favourite, continue, runaway.
    write(&mut owner, TimeEdit::Start {
        task: None,
        project: Some("flockentakt-brennplan".into()),
        description: Some("Live: Timer".into()),
        billable: None,
        at: None,
        from: None,
        favourite: None,
        previous_id: Some(None),
        stop_description: None,
    });
    let status = live.rest(&owner_token, "time.status", json!({}));
    let first = status["entry"].clone();
    assert_eq!(first["project"]["slug"], json!("flockentakt-brennplan"));
    assert_eq!(first["description"], json!("Live: Timer"));
    write(&mut owner, TimeEdit::Start {
        task: Some(task_num),
        project: None,
        description: Some("Live: gewechselt".into()),
        billable: None,
        at: None,
        from: None,
        favourite: None,
        previous_id: Some(first["id"].as_str().map(str::to_string)),
        stop_description: None,
    });
    let second = live.rest(&owner_token, "time.status", json!({}))["entry"].clone();
    assert_eq!(second["task"]["num"], json!(task_num));
    assert_ne!(second["id"], first["id"]);
    write(&mut owner, TimeEdit::Stop { id: second["id"].as_str().map(str::to_string), at: None, description: None });
    assert!(live.rest(&owner_token, "time.status", json!({}))["entry"].is_null());
    ok("time.start / switch (previousId) / time.stop");

    write(&mut owner, TimeEdit::SaveFavourite {
        from: first["id"].as_str().map(str::to_string),
        task: None,
        project: None,
        description: None,
        label: Some("Live-Favorit".into()),
    });
    let favs = live.rest(&owner_token, "time.favourites", json!({}));
    let fav = favs["favourites"].as_array().unwrap().iter().find(|f| f["label"] == json!("Live-Favorit")).cloned().unwrap();
    assert!(favs["projects"].is_array(), "time.favourites returns recent projects");
    write(&mut owner, TimeEdit::Start {
        task: None,
        project: None,
        description: None,
        billable: None,
        at: None,
        from: None,
        favourite: fav["id"].as_str().map(str::to_string),
        previous_id: Some(None),
        stop_description: None,
    });
    assert_eq!(live.rest(&owner_token, "time.status", json!({}))["entry"]["project"]["slug"], json!("flockentakt-brennplan"));
    write(&mut owner, TimeEdit::Stop { id: None, at: None, description: Some("Live: per Favorit".into()) });
    write(&mut owner, TimeEdit::DeleteFavourite(fav["id"].as_str().unwrap().into()));
    assert!(live.rest(&owner_token, "time.favourites", json!({}))["favourites"]
        .as_array()
        .unwrap()
        .iter()
        .all(|f| f["id"] != fav["id"]));
    write(&mut owner, TimeEdit::Start {
        task: None,
        project: None,
        description: None,
        billable: None,
        at: None,
        from: first["id"].as_str().map(str::to_string),
        favourite: None,
        previous_id: Some(None),
        stop_description: None,
    });
    write(&mut owner, TimeEdit::Stop { id: None, at: None, description: None });
    ok("time.favourite_save / start {favourite} / time.favourite_delete / start {from}");

    let long_ago = (Utc::now() - TimeDelta::hours(30)).to_rfc3339();
    write(&mut owner, TimeEdit::Start {
        task: None,
        project: Some("flockentakt".into()),
        description: Some("Live: Langläufer".into()),
        billable: None,
        at: Some(long_ago),
        from: None,
        favourite: None,
        previous_id: Some(None),
        stop_description: None,
    });
    let status = live.rest(&owner_token, "time.status", json!({}));
    assert!(!status["runaway"].is_null(), "30 h counts as ran too long: {status}");
    let runaway_id = status["entry"]["id"].as_str().unwrap().to_string();
    write(&mut owner, TimeEdit::ResolveRunaway { id: Some(runaway_id.clone()), decision: "keep".into(), end: None, description: None });
    assert!(live.rest(&owner_token, "time.status", json!({}))["runaway"].is_null());
    let end = status["runaway"]["suggestedEndAt"].as_str().unwrap().to_string();
    write(&mut owner, TimeEdit::ResolveRunaway { id: Some(runaway_id), decision: "cut".into(), end: Some(end), description: None });
    assert!(live.rest(&owner_token, "time.status", json!({}))["entry"].is_null());
    ok("time.status runaway / time.resolve_runaway keep and cut");

    // Entries: add, update, split, bulk edit with one undo, delete.
    let at = |hm: &str| iso_time_with_clock(&past, hm, zone).unwrap();
    write(&mut owner, TimeEdit::Add {
        project: Some(billable_project.clone()),
        task: None,
        description: "Live: Eintrag".into(),
        billable: true,
        date: None,
        duration: None,
        start: Some(at("09:00")),
        end: Some(at("11:00")),
        actor: None,
    });
    let entry = find(&entries(&live, &owner_token, &me, &past, &past), "Live: Eintrag").cloned().unwrap();
    let id = entry["id"].as_str().unwrap().to_string();
    write(&mut owner, TimeEdit::Update {
        id: id.clone(),
        project: None,
        task: None,
        description: Some("Live: Eintrag geändert".into()),
        billable: None,
        start: None,
        end: Some(at("11:30")),
    });
    let changed = find(&entries(&live, &owner_token, &me, &past, &past), "Live: Eintrag geändert").cloned().unwrap();
    assert_eq!(changed["seconds"], json!(9000));
    write(&mut owner, TimeEdit::Split { id: id.clone(), at: at("10:00") });
    let parts: Vec<String> = entries(&live, &owner_token, &me, &past, &past)
        .iter()
        .filter(|e| e["description"] == json!("Live: Eintrag geändert"))
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(parts.len(), 2, "split makes two entries");
    write(&mut owner, TimeEdit::BulkUpdate { ids: parts.clone(), project: None, task: None, billable: Some(false), description: None });
    assert!(entries(&live, &owner_token, &me, &past, &past)
        .iter()
        .filter(|e| parts.contains(&e["id"].as_str().unwrap().to_string()))
        .all(|e| e["billable"] == json!(false)));
    let deleted = write(&mut owner, TimeEdit::BulkDelete(parts.clone()));
    assert!(find(&entries(&live, &owner_token, &me, &past, &past), "Live: Eintrag geändert").is_none());
    owner.edit(Edit::Undo(deleted.undo.unwrap())).unwrap();
    assert_eq!(
        entries(&live, &owner_token, &me, &past, &past)
            .iter()
            .filter(|e| e["description"] == json!("Live: Eintrag geändert"))
            .count(),
        2,
        "one undo brings both back"
    );
    for part in &parts {
        write(&mut owner, TimeEdit::Delete(part.clone()));
    }
    assert!(find(&entries(&live, &owner_token, &me, &past, &past), "Live: Eintrag geändert").is_none());
    ok("time.add / update / split / bulk_update / bulk_delete + one undo / delete");

    // Billing: invoice and take back, rerate, export, the invoice draft and the agent handoff.
    write(&mut owner, TimeEdit::Add {
        project: Some(billable_project.clone()),
        task: None,
        description: "Live: abrechenbar".into(),
        billable: true,
        date: Some(past.clone()),
        duration: Some("1h".into()),
        start: None,
        end: None,
        actor: None,
    });
    let bill = find(&entries(&live, &owner_token, &me, &past, &past), "Live: abrechenbar").cloned().unwrap();
    let bill_id = bill["id"].as_str().unwrap().to_string();
    let reference = format!("RE-LIVE-{}", Utc::now().timestamp());
    let TimeLoaded::InvoiceDraft(sel) = load(&mut owner, TimePage::SelectionDraft(vec![bill_id.clone()])) else {
        panic!("selection draft")
    };
    write(&mut owner, TimeEdit::Invoice { r#ref: reference.clone(), ids: vec![bill_id.clone()], revision: sel.revision });
    let invoices = live.rest(&owner_token, "time.invoices", json!({}));
    assert!(invoices.to_string().contains(&reference));
    write(&mut owner, TimeEdit::Uninvoice(reference.clone()));
    assert!(find(&entries(&live, &owner_token, &me, &past, &past), "Live: abrechenbar").unwrap()["invoiceRef"].is_null());
    write(&mut owner, TimeEdit::Rerate { from: past.clone(), to: past.clone(), project: Some(billable_project.clone()) });
    // The payloads the Auswertung and Abrechnung buttons build.
    let mut payload = report_payload(&ReportQuery { from: past.clone(), to: past.clone(), ..report.clone() });
    payload["kind"] = json!("summary");
    payload["format"] = json!("csv");
    payload["showAmounts"] = json!(true);
    payload.as_object_mut().map(|m| m.remove("finishedOnly"));
    let out = write(&mut owner, TimeEdit::Export(payload));
    assert!(out.time_export.is_some_and(|f| f.name.ends_with(".csv")));
    let out = write(&mut owner, TimeEdit::Export(json!({
        "kind": "leistungsnachweis", "format": "pdf", "ids": [bill_id], "showAmounts": true
    })));
    assert!(out.time_export.is_some_and(|f| f.mime == "application/pdf"));
    ok("time.invoice / invoices / uninvoice / rerate / export");

    let invoice_client_id = project["client"]["id"].as_str().expect("project client id").to_owned();
    let invoice_client_name = project["client"]["name"].as_str().expect("project client name");
    let TimeLoaded::InvoiceDraft(draft) = load(&mut owner, TimePage::InvoiceDraft(invoice_client_id.clone())) else {
        panic!("draft")
    };
    assert!(draft.entry_ids.contains(&bill_id), "the open entry is in the draft");
    assert_eq!(draft.totals.amount_cents, draft.positions.iter().map(|p| p.amount_cents).sum::<i64>());
    assert!(draft.missing.is_empty(), "seeded client has address and rates: {:?}", draft.missing);
    let out = write(
        &mut owner,
        TimeEdit::InvoiceToAgent { client_id: invoice_client_id.clone(), agent_handle: agent.clone(), revision: draft.revision.clone() },
    );
    let num = out.created.expect("task number");
    let task = live.rest(&owner_token, "task.get", json!({ "id": num }));
    let comments = live.rest(&owner_token, "comment.list", json!({ "id": num }));
    eprintln!("    task body {} chars, {} comment(s)", task["body"].as_str().unwrap_or("").chars().count(), comments.as_array().map_or(0, Vec::len));
    assert_eq!(task["assignee"]["handle"].as_str().or(task["assignee"].as_str()), Some(agent.as_str()), "{task}");
    let body = task["body"].as_str().unwrap_or_default();
    assert!(body.contains("time.invoice_draft") && body.contains(invoice_client_name), "{body}");
    assert!(task["title"].as_str().unwrap().starts_with(&format!("Rechnung für {invoice_client_name}")));
    eprintln!("    Rechnung an Agent: Z-{num} → {agent}");
    let TimeLoaded::InvoiceDraft(held) = load(&mut owner, TimePage::InvoiceDraft(invoice_client_id.clone())) else {
        panic!("draft")
    };
    let claim = held.claim.expect("the draft shows the hand-off");
    assert_eq!(claim.task.as_ref().map(|t| t.num), Some(num));
    write(&mut owner, TimeEdit::Release(format!("Z-{num}")));
    write(&mut owner, TimeEdit::Delete(bill_id));
    ok("time.invoice_draft → time.invoice_handoff → time.uninvoice claim (Rechnung an Agent geben)");

    // Settings, preferences with target hours, clients, rates, budgets, absences.
    let settings = live.rest(&owner_token, "time.settings", json!({}));
    write(&mut owner, TimeEdit::UpdateSettings(json!({ "roundingMinutes": settings["roundingMinutes"] })));
    write(&mut owner, TimeEdit::UpdatePreferences(json!({ "targetMinutes": 480 })));
    assert_eq!(live.rest(&owner_token, "time.preferences", json!({}))["targetMinutes"], json!(480));
    assert!(live.rest(&owner_token, "time.week", json!({ "week": week }))["target"].is_array());
    write(&mut owner, TimeEdit::UpdatePreferences(json!({ "targetMinutes": null })));
    assert!(live.rest(&owner_token, "time.week", json!({ "week": week }))["target"].is_null());
    ok("time.settings_update / time.preferences_update targetMinutes on and off");

    let name = format!("Live Kunde {}", Utc::now().timestamp());
    write(&mut owner, TimeEdit::CreateClient { name: name.clone(), address: Some("Faltbogenplatz A\nDEMO-03 Kulissendorf".into()), rounding_minutes: Some(15) });
    let client = live.rest(&owner_token, "client.list", json!({})).as_array().unwrap().iter().find(|c| c["name"] == json!(name)).cloned().unwrap();
    let client_id = client["id"].as_str().unwrap().to_string();
    write(&mut owner, TimeEdit::UpdateClient { client: client_id.clone(), name: name.clone(), address: Some("Faltbogenplatz B\nDEMO-03 Kulissendorf".into()), rounding_minutes: None });
    write(&mut owner, TimeEdit::ArchiveClient { client: client_id.clone(), archived: true });
    let archived = live.rest(&owner_token, "client.list", json!({ "archived": true })).as_array().unwrap().iter().find(|c| c["id"] == json!(client_id)).cloned().unwrap();
    assert!(archived["address"].as_str().unwrap().contains("Faltbogenplatz B"));
    assert!(!archived["archivedAt"].is_null());
    ok("client.create / update / archive");

    let member_person = live.rest(&owner_token, "actor.list", json!({})).as_array().unwrap().iter().find(|a| a["handle"] == json!(member_handle)).cloned().unwrap();
    write(&mut owner, TimeEdit::UpdatePersonTime {
        handle: member_handle.clone(),
        hourly_rate_cents: member_person["hourlyRateCents"].as_i64(),
        cost_rate_cents: member_person["costRateCents"].as_i64(),
        daily_capacity_minutes: Some(member_person["dailyCapacityMinutes"].as_i64().unwrap_or(480)),
    });
    write(&mut owner, TimeEdit::UpdateProjectTime {
        slug: billable_project.clone(),
        client: project["client"]["id"].as_str().map(str::to_string),
        billable: true,
        hourly_rate_cents: Some(project["hourlyRateCents"].as_i64()),
        budget_minutes: project["budgetMinutes"].as_i64(),
        budget_cents: Some(project["budgetCents"].as_i64()),
        budget_monthly: project["budgetMonthly"].as_bool(),
    });
    let after = live.rest(&owner_token, "project.list", json!({})).as_array().unwrap().iter().find(|p| p["slug"] == json!(billable_project)).cloned().unwrap();
    assert_eq!(after["hourlyRateCents"], project["hourlyRateCents"]);
    load(&mut owner, TimePage::Budgets);
    ok("actor.update rates / project.update rate and budget");

    let from_abs = plus_days(&week, 14);
    write(&mut owner, TimeEdit::AddAbsence { kind: "vacation".into(), from: from_abs.clone(), to: plus_days(&from_abs, 2), half_day: false, note: Some("Live".into()) });
    let abs = live.rest(&owner_token, "time.absence_list", json!({ "from": from_abs, "to": plus_days(&from_abs, 2) }));
    let abs_id = abs.as_array().unwrap().iter().find(|a| a["note"] == json!("Live")).unwrap()["id"].as_str().unwrap().to_string();
    write(&mut owner, TimeEdit::DeleteAbsence(abs_id.clone()));
    assert!(live.rest(&owner_token, "time.absence_list", json!({ "from": from_abs, "to": plus_days(&from_abs, 2) }))
        .as_array()
        .unwrap()
        .iter()
        .all(|a| a["id"] != json!(abs_id)));
    let TimeLoaded::Suggestions(sugs) = load(&mut owner, TimePage::SuggestDay(today.clone())) else { panic!() };
    if let Some(first) = sugs.suggestions.first() {
        write(&mut owner, TimeEdit::DismissSuggestion { date: today.clone(), fingerprint: first.fingerprint.clone() });
        ok("time.suggestion_dismiss");
    } else {
        eprintln!("    (no day suggestion to dismiss today)");
    }
    ok("time.absence_add / absence_delete");

    // Weeks as a member: grid cell, copy, hand in; the owner rejects, approves, reopens.
    let past = (2..12)
        .map(|k| plus_days(&week, -7 * k))
        .find(|w| live.rest(&member_token, "time.week", json!({ "week": w }))["state"] == json!("open"))
        .expect("an open past week for the member");
    write(&mut member, TimeEdit::SetCell { actor: None, date: past.clone(), project: Some("flockentakt".into()), task: None, duration: "2h".into() });
    let member_week = live.rest(&member_token, "time.week", json!({ "week": monday(&past) }));
    assert!(member_week["totalSeconds"].as_i64().unwrap() >= 7200, "{member_week}");
    assert!(member_week["target"].is_null(), "no target by default for the member");
    write(&mut member, TimeEdit::CopyWeek { from: monday(&past), to: plus_days(&week, 21), with_time: false });
    let state = member_week["state"].as_str().unwrap_or("open").to_string();
    if state == "open" || state == "rejected" {
        write(&mut member, TimeEdit::SubmitWeek(monday(&past)));
    }
    write(&mut owner, TimeEdit::RejectWeek { actor: member_handle.clone(), week: monday(&past), note: "Bitte Beschreibung ergänzen".into() });
    write(&mut member, TimeEdit::SubmitWeek(monday(&past)));
    write(&mut owner, TimeEdit::ApproveWeek { actor: member_handle.clone(), week: monday(&past), revision: None });
    assert_eq!(live.rest(&member_token, "time.week", json!({ "week": monday(&past) }))["state"], json!("approved"));
    write(&mut owner, TimeEdit::ReopenWeek { actor: member_handle.clone(), week: monday(&past) });
    assert_eq!(live.rest(&member_token, "time.week", json!({ "week": monday(&past) }))["state"], json!("open"));
    ok("time.set / copy_week / submit / reject / approve / reopen");

    // Roles: a member sees no money and cannot do owner things.
    load(&mut member, TimePage::Status);
    load(&mut member, TimePage::Week { actor: None, week: week.clone() });
    assert!(member.load(&Page::Time(TimePage::Overview { from: range.0.clone(), to: range.1.clone() })).is_err());
    assert!(member.load(&Page::Time(TimePage::InvoiceDraft(invoice_client_id))).is_err());
    assert!(member.edit(Edit::Time(TimeEdit::UpdateSettings(json!({ "roundingMinutes": 1 })))).is_err());
    let code = live.rest_err(&member_token, "client.create", json!({ "name": "Nicht erlaubt" }));
    eprintln!("    member client.create refused: {code}");
    let report = live.rest(&member_token, "time.report", json!({ "from": prev, "to": range.1, "groupBy": ["project"] }));
    assert!(!report.to_string().contains("amountCents\":1"), "member sees no amounts");
    ok("member: own time works, overview / invoice draft / settings / clients refused");

    // Inbox time items, if the server made one.
    let inbox = live.rest(&owner_token, "inbox.list", json!({}));
    if let Some(item) = inbox.as_array().and_then(|items| {
        items.iter().find(|i| i["kind"].as_str().is_some_and(|k| k.starts_with("time_") || k == "budget"))
    }) {
        write(&mut owner, TimeEdit::ClearInbox(item["id"].as_str().unwrap().into()));
        ok("inbox.clear on a time item");
    } else {
        eprintln!("    (no time item in the Inbox to clear)");
    }
}
