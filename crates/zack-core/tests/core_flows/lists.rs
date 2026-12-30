//! The order that people set by hand, filters with several values, and what a saved view keeps.
use super::*;

impl World {
    /// Titles page by page, so the cursor has to know the order as well.
    async fn titles(&self, who: Principal, filter: Value) -> Vec<String> {
        let mut out = vec![];
        let mut input = json!({"filter": filter, "limit": 2});
        loop {
            let page = self.ok(who, "issue.list", input.clone()).await;
            for i in page["items"].as_array().unwrap() {
                out.push(s(&i["title"]).to_owned());
            }
            if page["cursor"].is_null() {
                return out;
            }
            input["cursor"] = page["cursor"].clone();
        }
    }
}

#[tokio::test]
async fn people_order_issues_by_hand_and_agents_do_not() {
    let w = World::new().await;
    let mut all = vec![];
    for title in ["A", "B", "C", "D", "E"] {
        all.push(w.issue(w.ada, title).await);
    }
    assert_eq!(w.titles(w.ada, json!({})).await, ["A", "B", "C", "D", "E"]);
    // Nobody moved the others, so their numbers are their places.
    w.patch(w.ada, &all[3], json!({"position": 1.5})).await;
    assert_eq!(w.titles(w.ada, json!({})).await, ["A", "D", "B", "C", "E"]);
    w.patch(w.ada, &all[0], json!({"position": 1e6})).await;
    assert_eq!(w.titles(w.ada, json!({})).await, ["D", "B", "C", "E", "A"]);
    let read = w.get(w.ada, &ready::of(&all[3])).await;
    assert_eq!(read["position"], 1.5);
    // Priority still comes first.
    w.patch(w.ada, &all[4], json!({"priority": "urgent"})).await;
    assert_eq!(w.titles(w.ada, json!({})).await, ["E", "D", "B", "C", "A"]);

    let input = json!({"id":all[1]["id"],"expected":w.rev(&all[1]).await,"patch":{"position":0.1}});
    assert_eq!(w.err(w.ada_agent, "issue.update", input).await, Forbidden);
}

#[tokio::test]
async fn a_filter_takes_several_people_and_days() {
    let w = World::new().await;
    let today = chrono::Utc::now().date_naive();
    let day = |n: i64| (today + chrono::Duration::days(n)).to_string();
    for (title, who, due) in [
        ("Late", w.ada, Some(day(-3))),
        ("Soon", w.bob, Some(day(2))),
        ("Far", w.ada, Some(day(30))),
        ("Never", w.bob, None),
    ] {
        let mut fields = json!({"title": title, "assignee": who.actor});
        if let Some(due) = due {
            fields["due_on"] = json!(due);
        }
        w.issue_with(w.ada, fields).await;
    }
    w.issue(w.ada, "Nobody").await;
    let two = json!({"assignees": [w.ada.actor, w.bob.actor]});
    assert_eq!(w.titles(w.ada, two).await.len(), 4);
    assert_eq!(w.titles(w.ada, json!({"due": "overdue"})).await, ["Late"]);
    assert_eq!(w.titles(w.ada, json!({"due": "week"})).await, ["Soon"]);
    let both = json!({"due": "week", "assignees": [w.ada.actor]});
    assert!(w.titles(w.ada, both).await.is_empty());
}

#[tokio::test]
async fn a_filter_finds_the_issues_of_a_customer() {
    let w = World::new().await;
    let save = async |op: &str, who: Principal, mut fields: Value| {
        (fields["id"], fields["expected"]) = (json!(id()), json!("0"));
        w.ok(who, op, fields).await["id"].clone()
    };
    let firm = save("company.save", w.ada, json!({"name":"Flowers"})).await;
    let other = save("company.save", w.ada, json!({"name":"Books"})).await;
    let person = json!({"name":"Buyer","companies":[firm]});
    let person = save("contact.save", w.ada, person).await;
    let hers = json!({"name":"Hidden","scope":"private"});
    let hers = save("company.save", w.ada, hers).await;
    for (title, about) in [
        ("Firm", json!({"companies":[firm]})),
        ("Person", json!({"contacts":[person]})),
        ("Other", json!({"companies":[other]})),
    ] {
        w.issue_with(w.ada, json!({"title":title,"about":about}))
            .await;
    }
    let own = json!({"title":"Own","scope":"private","about":{"companies":[hers]}});
    w.issue_with(w.ada, own).await;
    w.issue(w.ada, "Nobody").await;

    // A firm finds what is to do with its people, and a person only their own.
    let of = |ids: Value| json!({"customers": ids});
    assert_eq!(w.titles(w.bob, of(json!([firm]))).await, ["Firm", "Person"]);
    assert_eq!(w.titles(w.bob, of(json!([person]))).await, ["Person"]);
    let both = w.titles(w.bob, of(json!([person, other]))).await;
    assert_eq!(both, ["Person", "Other"]);
    let (with, without) = (json!({"customer":true}), json!({"customer":false}));
    let all = w.titles(w.bob, with.clone()).await;
    assert_eq!(all, ["Firm", "Person", "Other"]);
    assert_eq!(w.titles(w.bob, without.clone()).await, ["Nobody"]);
    // A private customer is there for whoever added it.
    assert_eq!(w.titles(w.ada, of(json!([hers]))).await, ["Own"]);
    assert!(w.titles(w.bob, of(json!([hers]))).await.is_empty());

    // A view keeps it, and the list of the view asks the same.
    let look = json!({"group":"customer"});
    let view = json!({"id":id(),"expected":"0","name":"Sales","filter":{"customer":true,"customers":[other]},
        "layout":"list","visibility":"workspace","display":look});
    let view = w.ok(w.ada, "view.save", view).await;
    assert_eq!(view["filter"]["customers"], json!([other]));
    assert_eq!(view["display"], look);
    let list = w.ok(w.bob, "issue.list", json!({"view":view["id"]})).await;
    assert_eq!(list["items"].as_array().unwrap().len(), 1);

    // What everybody reads names no customer that only some may see. The refusal says as much of it as
    // of one that never was.
    let new = |ids: Value, visibility: &str| json!({"id":id(),"expected":"0","name":"Hers","filter":{"customers":ids},"layout":"list","visibility":visibility});
    let nobody = json!([id()]);
    for (who, ids, visibility) in [
        (w.ada, json!([hers]), "workspace"),
        (w.bob, json!([hers]), "workspace"),
        (w.bob, json!([hers]), "private"),
        (w.bob, nobody.clone(), "private"),
        (w.ada, nobody, "workspace"),
        (w.ada, json!([firm, hers]), "workspace"),
    ] {
        let view = new(ids, visibility);
        assert_eq!(w.err(who, "view.save", view).await, InvalidInput);
    }
    let mut own = new(json!([hers, person]), "private");
    w.ok(w.ada, "view.save", own.clone()).await;
    (own["expected"], own["visibility"]) = (json!("1"), json!("workspace"));
    assert_eq!(w.err(w.ada, "view.save", own).await, InvalidInput);

    // Put away, nobody finds the customer any more, so the issue stands without one.
    let gone = json!({"id":other,"expected":"1","archived":true});
    w.ok(w.ada, "company.save", gone).await;
    assert_eq!(w.titles(w.bob, without).await, ["Other", "Nobody"]);
    assert_eq!(w.titles(w.bob, with).await, ["Firm", "Person"]);
}

#[tokio::test]
async fn a_filter_tells_nobody_about_the_hidden_customer_of_a_draft() {
    let w = World::new().await;
    let firm = id();
    let made = json!({"id":firm,"expected":"0","name":"Quiet"});
    w.ok(w.ada, "company.save", made).await;
    let source = w.issue(w.ada, "Source").await;
    let draft = json!({"id":id(),"mode":"draft","evidence":proof(s(&source["id"])),
        "fields":{"title":"Drafted","about":{"companies":[firm]}}});
    w.ok(w.ada_agent, "issue.create", draft).await;
    let of = json!({"customers":[firm],"include_drafts":true});
    let with = json!({"customer":true,"include_drafts":true});
    assert_eq!(w.titles(w.ada, of.clone()).await, ["Drafted"]);
    assert_eq!(w.titles(w.ada, with.clone()).await, ["Drafted"]);
    // Now only somebody else may see the customer.
    sqlx::query("UPDATE companies SET scope='private',creator_id=$1 WHERE id=$2")
        .bind(w.bob.actor)
        .bind(firm.parse::<Id>().unwrap())
        .execute(&w.admin)
        .await
        .unwrap();
    assert!(w.titles(w.ada, of).await.is_empty());
    assert!(w.titles(w.ada, with).await.is_empty());
}

#[tokio::test]
async fn a_view_keeps_its_picture_and_its_look_until_it_is_put_away() {
    let w = World::new().await;
    let id = id();
    let look = json!({"group":"project","lanes":"assignee","sort":"manual","hidden":["status:done"],"children":true});
    let save = |expected: &str, more: Value| {
        let mut v = json!({"id":id,"expected":expected,"name":"Mine","filter":{},"layout":"board","visibility":"workspace"});
        for (k, x) in more.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    };
    let made = save("0", json!({"icon":"bolt","display":look}));
    let made = w.ok(w.ada, "view.save", made).await;
    assert_eq!((&made["icon"], &made["display"]), (&json!("bolt"), &look));
    // Anybody may tune a shared one.
    let plain = json!({"icon": null, "display": null});
    let plain = w.ok(w.bob, "view.save", save("1", plain)).await;
    assert!(plain.get("icon").is_none() && plain.get("display").is_none());
    assert_eq!(
        w.err(w.ada, "view.save", save("2", json!({"icon": ""})))
            .await,
        InvalidInput
    );
    let gone = save("2", json!({"archived": true}));
    assert_eq!(
        w.err(w.ada_agent, "view.save", gone.clone()).await,
        Forbidden
    );
    w.issue(w.ada, "Seen").await;
    let list = json!({"view": id});
    for who in [w.ada, w.bob] {
        let seen = w.ok(who, "issue.list", list.clone()).await;
        assert_eq!(seen["items"].as_array().unwrap().len(), 1);
    }
    assert_eq!(w.ok(w.ada, "view.save", gone).await["archived"], true);
    for who in [w.ada, w.bob] {
        assert_eq!(w.err(who, "issue.list", list.clone()).await, NotFound);
    }
    let back = save("3", json!({"archived": false}));
    let back = w.ok(w.ada, "view.save", back).await;
    assert!(back.get("archived").is_none());
    let seen = w.ok(w.bob, "issue.list", list).await;
    assert_eq!(seen["items"].as_array().unwrap().len(), 1);
}

/// Whoever saves from a program that is older than a field leaves it out, and must not empty it.
/// The released inputs are in `old_clients.json`. A field that came later needs a line here.
#[tokio::test]
async fn a_save_that_does_not_name_a_newer_field_keeps_it() {
    let w = World::new().await;
    let project = id();
    let base = json!({"id": project, "expected": "0", "name": "Kept", "slug": format!("kept-{project}"),
        "tier": "firma", "health": "unknown", "archived": false});
    w.ok(w.ada, "project.save", base.clone()).await;
    let view = json!({"id": id(), "expected": "0", "name": "Mine", "filter": {}, "layout": "list",
        "visibility": "workspace"});
    let issue = json!({"patch": {"title": "Placed"}});
    let milestone = json!({"id": id(), "expected": "0", "project": project, "name": "Beta"});
    let cycle = json!({"id": id(), "expected": "0", "name": "Week", "start": "2026-01-05",
        "end": "2026-01-11"});
    let contact = json!({"id": id(), "expected": "0", "project": project, "name": "Buyer"});
    w.ok(w.ada, "contact.save", contact.clone()).await;
    let note = json!({"id":id(), "expected":"0", "contact":contact["id"], "text":"Met"});
    let company = id();
    w.ok(
        w.ada,
        "company.save",
        json!({"id":company,"expected":"0","name":"Builder"}),
    )
    .await;
    let label = id();
    w.ok(
        w.ada,
        "label.save",
        json!({"id":label,"expected":"0","name":"Local","color":"#f00"}),
    )
    .await;
    w.ok(w.ada, "crm.save", json!({"field":{"id":id(),"expected":"0","of":"contact","key":"town","name":"Town","type":"text"}})).await;
    // The operation, an input as the released program sends it, the newer field and a value for it.
    let table = [
        ("contact.save", &contact, "role", json!("Buyer")),
        ("contact.save", &contact, "website", json!("example.com")),
        (
            "contact.save",
            &contact,
            "emails",
            json!(["other@example.com"]),
        ),
        ("contact.save", &contact, "mobile", json!("123")),
        ("contact.save", &contact, "companies", json!([company])),
        ("contact.save", &contact, "labels", json!([label])),
        (
            "contact.save",
            &contact,
            "linkedin",
            json!("example.com/profile"),
        ),
        ("contact.save", &contact, "address", json!("East 1")),
        ("contact.save", &contact, "zip", json!("10115")),
        ("contact.save", &contact, "city", json!("Berlin")),
        ("contact.save", &contact, "country", json!("DE")),
        ("contact.save", &contact, "no_mail", json!(true)),
        ("contact.save", &contact, "fields", json!({"town":"Berlin"})),
        (
            "note.save",
            &note,
            "about",
            json!({"contacts":[contact["id"]],"companies":[company]}),
        ),
        ("note.save", &note, "title", json!("Estimate")),
        ("note.save", &note, "outcome", json!("connected")),
        ("note.save", &note, "direction", json!("in")),
        ("note.save", &note, "minutes", json!(5)),
        ("note.save", &note, "from", json!("a@example.com")),
        ("note.save", &note, "to", json!(["b@example.com"])),
        ("note.save", &note, "pinned", json!(true)),
        ("project.save", &base, "color", json!("rose")),
        ("project.save", &base, "prefix", json!("MAR")),
        ("view.save", &view, "icon", json!("bolt")),
        ("view.save", &view, "display", json!({"group": "project"})),
        ("view.save", &view, "customers", json!({"step": "late"})),
        ("view.save", &view, "archived", json!(true)),
        ("issue.update", &issue, "patch.position", json!(1.5)),
        (
            "issue.update",
            &issue,
            "patch.about",
            json!({"contacts":[contact["id"]]}),
        ),
        ("issue.update", &issue, "patch.task", json!("call")),
        ("issue.update", &issue, "patch.due_time", json!("14:00")),
        ("milestone.save", &milestone, "archived", json!(true)),
        ("cycle.save", &cycle, "archived", json!(true)),
    ];
    for (op, input, field, value) in &table {
        let mut input = (*input).clone();
        // Each on a record of its own.
        if *op == "issue.update" {
            let made = w
                .issue_with(w.ada, json!({"title":"Placed","due_on":"2027-01-08"}))
                .await;
            input["id"] = made["id"].clone();
            input["expected"] = made["rev"].clone();
        } else {
            input["id"] = json!(id());
            if *op == "project.save" {
                input["slug"] = json!(format!("p-{}", input["id"].as_str().unwrap()));
            }
            let first = w.ok(w.ada, op, input.clone()).await;
            input["expected"] = first.get("value").unwrap_or(&first)["rev"].clone();
        }
        let place = format!("/{}", field.replace('.', "/"));
        let mut named = input.clone();
        match field.split_once('.') {
            Some((of, field)) => named[of][field] = value.clone(),
            None => named[*field] = value.clone(),
        }
        let saved = w.ok(w.ada, op, named).await;
        let saved = saved.get("value").unwrap_or(&saved).clone();
        let shown = |saved: &Value| saved[place.rsplit('/').next().unwrap()].clone();
        assert_eq!(shown(&saved), *value, "{op} {field}");
        input["expected"] = saved["rev"].clone();
        // A closed milestone or cycle is not there for whoever does not say that it is back.
        if matches!(*op, "milestone.save" | "cycle.save") {
            assert_eq!(w.err(w.ada, op, input).await, NotFound, "{op}");
            continue;
        }
        let kept = w.ok(w.ada, op, input).await;
        let kept = kept.get("value").unwrap_or(&kept).clone();
        assert_eq!(shown(&kept), *value, "{op} loses {field}");
    }
    // Null clears.
    let id = id();
    let mut clear = view.clone();
    clear["id"] = json!(id);
    clear["icon"] = json!("bolt");
    clear["display"] = json!({"group": "project"});
    w.ok(w.ada, "view.save", clear.clone()).await;
    (clear["icon"], clear["display"], clear["expected"]) = (Value::Null, Value::Null, json!("1"));
    let cleared = w.ok(w.ada, "view.save", clear).await;
    assert!(cleared.get("icon").is_none() && cleared.get("display").is_none());

    let elsewhere = [
        // Not kept with the record: why, and with what proof.
        ("contact.save", "told"),
        ("project.save", "evidence"),
        ("label.save", "evidence"),
        // `issue.update` and `page.save` change only what they name.
        ("issue.update", "patch.archived"),
        ("page.save", "archived"),
        // `the_filter_of_an_older_client_keeps_what_it_cannot_say` in the server.
        ("view.save", "filter.projects"),
        ("view.save", "filter.assignees"),
        ("view.save", "filter.due"),
        ("view.save", "filter.ready"),
        ("view.save", "filter.customer"),
        ("view.save", "filter.customers"),
        // A new version keeps the use, and a collection its two people, see `zack-vault`.
        ("key.set", "use"),
        ("key.collection", "two_yeses"),
    ];
    let old = include_str!("../../../zack-proto/tests/old_clients.json");
    let old: Value = serde_json::from_str(old).unwrap();
    for (place, known) in old[""].as_object().unwrap() {
        let Some(op) = place.strip_prefix("> ") else {
            continue;
        };
        let known = known.as_str().unwrap();
        let input = zack_proto::operation(op).unwrap().input(false);
        let root = Value::Object(input);
        for (name, field) in root["properties"].as_object().unwrap() {
            let inside = field["$ref"]
                .as_str()
                .filter(|_| matches!(&**name, "patch" | "filter"));
            let fields: Vec<String> = match inside {
                Some(at) => {
                    let all = root.pointer(&at[1..]).unwrap()["properties"].as_object();
                    all.unwrap().keys().map(|k| format!("{name}.{k}")).collect()
                }
                None => vec![name.clone()],
            };
            for field in fields {
                let word = field.rsplit('.').next().unwrap();
                let there = known.split([' ', '(', ')']).any(|k| k == word);
                let here = table.iter().any(|(o, _, f, _)| (*o, *f) == (op, &*field));
                assert!(
                    there || here || elsewhere.contains(&(op, &*field)),
                    "{op} got {field}. Does a save without it keep it?"
                );
            }
        }
    }
}
