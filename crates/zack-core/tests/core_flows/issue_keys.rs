use super::*;

#[tokio::test]
async fn project_keys_follow_the_issue_and_its_audience() {
    let w = World::new().await;
    let (a, b) = (id(), id());
    let project = |id: &str, rev: &str, prefix: &str| {
        json!({"id":id,"expected":rev,"name":"App","slug":format!("app-{id}"),
               "tier":"firma","health":"unknown","archived":false,"prefix":prefix})
    };
    w.ok(w.ada, "project.save", project(&a, "0", "alpha")).await;
    w.ok(w.ada, "project.save", project(&b, "0", "B2")).await;
    w.issue(w.ada, "Outside").await;
    let first = w
        .issue_with(w.ada, json!({"title":"One","project":a}))
        .await;
    assert_eq!(first["key"], "ALPHA-1");
    assert_eq!(first["number"], 2);
    let hidden = w
        .issue_with(w.ada, json!({"title":"Two","project":a,"scope":"private"}))
        .await;
    assert_eq!(hidden["key"], "ALPHA-2");
    let page = id();
    let body = json!({"id":page,"expected":"0","title":"Links","slug":"links",
        "purpose":"knowledge","scope":"workspace","markdown":"[[BETA-1]] [[ALPHA-2]]"});
    w.ok(w.ada, "page.save", body).await;
    let old = snapshot(&w, w.bob, 100).await;
    w.ok(w.ada, "project.save", project(&a, "1", "BETA")).await;
    let new = delta(&w, w.bob, &old).await.unwrap();
    assert_eq!(new.rows, snapshot(&w, w.bob, 100).await.rows);
    let hidden_id = s(&hidden["id"]);
    assert!(!format!("{:?}", new.rows).contains(hidden_id));
    let link = format!("issue:{}", s(&first["id"]));
    let source = json!({"ref":"wiki:links"});
    let shown = w.ok(w.bob, "page.get", source.clone()).await;
    assert_eq!(shown["links"], json!([link]));
    let mine = w.ok(w.ada, "page.get", source).await;
    assert_eq!(mine["links"], json!([link, format!("issue:{hidden_id}")]));
    for who in [w.bob, w.ada_agent, w.bob_agent] {
        for key in ["ALPHA-2", "BETA-2", "Z-3"] {
            assert_eq!(w.err(who, "issue.get", json!({"ref":key})).await, NotFound);
            let hits = w.ok(who, "search", json!({"query":key})).await;
            assert!(!hits.to_string().contains(hidden_id));
        }
    }
    let mut change = project(&a, "2", "NEXT");
    change["evidence"] = json!({"source_ref":"ALPHA-1","note":"Use the short name"});
    let proposal = w.ok(w.bob_agent, "project.save", change).await;
    assert_eq!(proposal["value"]["reviewer"], json!(w.ada.actor));
    assert_eq!(w.get(w.ada, "Z-2").await["key"], "BETA-1");
    for prefix in ["alpha", "BETA", "Z", "ZCK", "12", "a-b"] {
        assert_eq!(
            w.err(w.ada, "project.save", project(&b, "1", prefix)).await,
            InvalidInput
        );
    }
    for (rev, to, key) in [("1", &b, "B2-1"), ("2", &a, "BETA-1")] {
        let change = json!({"id":first["id"],"expected":rev,"patch":{"project":to}});
        w.ok(w.ada, "issue.update", change).await;
        assert_eq!(w.get(w.ada, "Z-2").await["key"], key);
    }
    for key in ["B2-1", "ALPHA-1", "BETA-1", "Z-2", "ZCK-2"] {
        assert_eq!(w.get(w.bob_agent, key).await["key"], "BETA-1");
        let hits = w.ok(w.bob, "search", json!({"query":key})).await;
        assert_eq!(hits["items"][0]["source"]["ref"], link);
    }
    assert_eq!(
        w.get(w.ada, "Z-2").await["aliases"],
        json!(["ALPHA-1", "B2-1", "BETA-1"])
    );
}

#[tokio::test]
async fn project_keys_keep_reservations_even_without_a_row() {
    let w = World::new().await;
    let project = id();
    let save = |rev: &str| {
        json!({"id":project,"expected":rev,"name":"App","slug":"app",
            "tier":"firma","health":"unknown","archived":false})
    };
    w.ok(w.ada, "project.save", save("0")).await;
    let draft = id();
    sqlx::query("INSERT INTO issue_keys VALUES ($1,$2,$3,15), ($1,$2,gen_random_uuid(),16)")
        .bind(w.ws)
        .bind(project.parse::<Id>().unwrap())
        .bind(draft.parse::<Id>().unwrap())
        .execute(&w.admin)
        .await
        .unwrap();
    let mut set = save("1");
    set["prefix"] = json!("MAR");
    w.ok(w.ada, "project.save", set).await;
    assert_eq!(
        w.ok(w.ada, "project.save", save("2")).await["prefix"],
        "MAR"
    );
    let fields = json!({"title":"Now","project":project});
    let issue = w.issue_with(w.ada, fields.clone()).await;
    assert_eq!(issue["key"], "MAR-17");
    for key in ["MAR-15", "MAR-16"] {
        assert_eq!(
            w.err(w.ada, "issue.get", json!({"ref":key})).await,
            NotFound
        );
    }
    let create = json!({"mode":"commit","fields":fields,"id":draft});
    assert_eq!(
        w.ok(w.ada, "issue.create", create).await["value"]["key"],
        "MAR-15"
    );
    let mut clear = save("3");
    clear["prefix"] = Value::Null;
    w.ok(w.ada, "project.save", clear).await;
    assert!(w.get(w.ada, "MAR-15").await.get("key").is_none());
    w.sql("INSERT INTO project_prefixes VALUES($1,'OLD',gen_random_uuid())")
        .await;
    let mut take = save("4");
    take["prefix"] = json!("OLD");
    assert_eq!(w.err(w.ada, "project.save", take).await, InvalidInput);
}
