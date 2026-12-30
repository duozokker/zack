use super::*;

fn part(text: &str) -> Value {
    json!({"app":"Editor","session":"blue","part":1,"title":"Winter plans","text":text,
        "started_at":"2026-01-02T12:00:00Z","ended_at":"2026-01-02T12:10:00Z",
        "folder":"drafts","note":"Keep the plan","urgent":true})
}

async fn private_agent(lab: &Lab, cookie: &str) -> Device {
    let agent = lab.connect(cookie, "Codex", "zack-cli").await;
    lab.exec_with("UPDATE connections SET scopes=array_append(scopes,'private') WHERE workspace_id=$1 AND id=$2",
        agent.id("connection_id")).await;
    agent
}

#[tokio::test]
async fn a_saved_chat_belongs_to_one_person_and_their_delegated_installations() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let agent = private_agent(&lab, &cookie).await;
    let limited = lab.connect(&cookie, "Codex", "zack-cli").await;
    assert_eq!(limited.id("actor_id"), agent.id("actor_id"));
    let (_, email) = lab.human("noor", "owner").await;
    let other = lab.sign_in(&email).await;
    let person = lab.connect(&other, "Zack for Mac", "zack-app").await;
    let foreign = private_agent(&lab, &other).await;

    let text = format!("Snowfall{}end", "☃".repeat(18000));
    let input = part(&text);
    let key = "saved-chats-first-key";
    let add = async || agent.op(&lab, "saved.add", input.clone(), key).await;
    let first = add().await.is(200).json();
    assert_eq!(first, add().await.is(200).json());
    agent
        .op(&lab, "saved.add", part("changed"), key)
        .await
        .is(409);
    // A report for the server owner must not reveal even the save.
    let info = agent.read(&lab, zack_proto::feedback::PATH).await.is(200);
    assert!(!info.body.contains("saved.add"));
    let id = &first["data"]["id"];
    let get = json!({"id":id});
    let mark = json!({"id":id,"expected":"1","state":"skipped"});
    for denied in [&person, &foreign, &limited] {
        denied
            .op(&lab, "saved.get", get.clone(), "saved-get-hidden")
            .await
            .is(404);
        denied
            .op(&lab, "saved.mark", mark.clone(), "saved-mark-hidden")
            .await
            .is(404);
        let list = denied
            .op(
                &lab,
                "saved.list",
                json!({"query":"Snowfall"}),
                "saved-list-hidden",
            )
            .await
            .is(200);
        assert_eq!(list.json()["data"]["total_count"], 0);
        assert!(!list.body.contains("Winter plans"));
        let events = denied
            .op(&lab, "event.list", json!({}), "saved-events-hidden")
            .await
            .is(200);
        assert!(!events.body.contains("saved.add"));
    }
    limited
        .op(&lab, "saved.add", input.clone(), "saved-chat-no-grant")
        .await
        .is(403);
    let own = lab
        .browser_op(&cookie, "saved.get", &get)
        .await
        .is(200)
        .json();
    assert_eq!(own["data"]["chat"]["owner"], owner.to_string());
    assert_eq!(own["data"]["chat"]["actor"], agent.text("actor_id"));
    assert_eq!(own["data"]["chat"]["urgent"], true);
    assert_eq!(own["data"]["note"], "Keep the plan");
    let sync = agent.read(&lab, "/api/v1/sync?since=0").await.is(200);
    assert!(!sync.body.contains("Snowfall"));
    let args = json!({"op":"saved.get","input":get});
    let reply = agent
        .rpc(
            &lab,
            "/mcp",
            "tools/call",
            json!({"name":"zack_read","arguments":args}),
        )
        .await;
    assert!(reply["result"].to_string().len() <= INLINE_LIMIT);
    let compact: Value =
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let uri = compact["file"].as_str().unwrap();
    let resource = async || {
        agent
            .rpc(
                &lab,
                "/mcp",
                "resources/read",
                json!({"uri":format!("{uri}?limit=262144")}),
            )
            .await
    };
    let first: Value = serde_json::from_str(
        resource().await["result"]["contents"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let next = json!({"id":id,"cursor":first["data"]["cursor"]});
    let last = agent
        .op(&lab, "saved.get", next.clone(), "saved-read-second")
        .await
        .is(200)
        .json();
    assert!(last["data"].get("cursor").is_none());
    assert_eq!(
        format!(
            "{}{}",
            first["data"]["text"].as_str().unwrap(),
            last["data"]["text"].as_str().unwrap()
        ),
        text
    );

    lab.exec_with(
        "UPDATE actors SET policy='{\"commit\":false}' WHERE workspace_id=$1 AND id=$2",
        agent.id("actor_id"),
    )
    .await;
    agent
        .op(&lab, "saved.mark", mark, "saved-mark-restricted")
        .await
        .is(403);
    lab.exec_with("UPDATE connections SET scopes=array_remove(scopes,'private') WHERE workspace_id=$1 AND id=$2",
        agent.id("connection_id")).await;
    assert_eq!(resource().await["error"]["data"]["status"], 404);
    add().await.is(404);
    agent
        .op(&lab, "saved.get", next, "saved-read-revoked")
        .await
        .is(404);
}

#[tokio::test]
async fn saved_parts_keep_the_original_and_only_link_to_open_pages() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let (other, email) = lab.human("noor", "admin").await;
    let other_cookie = lab.sign_in(&email).await;
    let call = async |op: &str, input: Value| {
        lab.browser_op(&cookie, op, &input).await.is(200).json()["data"].clone()
    };
    let key = format!("ghp_{}", "x".repeat(20));
    let refused = lab
        .browser_op(&cookie, "saved.add", &part(&key))
        .await
        .is(400);
    assert!(!refused.body.contains(&key));
    let input = part("First snow");
    let first = call("saved.add", input.clone()).await;
    let id = &first["id"];
    lab.browser_op(
        &cookie,
        "saved.mark",
        &json!({
            "id":id,"expected":"1","state":"filed","result":key
        }),
    )
    .await
    .is(400);
    let mut retry = input.clone();
    retry["title"] = json!("Overwritten");
    assert_eq!(call("saved.add", retry).await, first);
    let theirs = lab
        .browser_op(&other_cookie, "saved.add", &input)
        .await
        .is(200)
        .json();
    assert_ne!(&theirs["data"]["id"], id);
    let second = call("saved.add", part("Second snow")).await;
    let mut query = json!({"query":"SNOW","state":"waiting","limit":1});
    let latest = call("saved.list", query.clone()).await;
    assert_eq!(latest["total_count"], 2);
    assert_eq!(latest["items"][0]["id"], second["id"]);
    query["cursor"] = latest["cursor"].clone();
    let older = call("saved.list", query.clone()).await;
    assert_eq!(&older["items"][0]["id"], id);
    assert_eq!(older["items"][0]["title"], "Winter plans");
    query["query"] = json!("rain");
    lab.browser_op(&cookie, "saved.list", &query).await.is(410);
    assert_eq!(
        call("saved.list", json!({"query":"%"})).await["total_count"],
        0
    );

    let private = lab.put_page(other, "book", "Hidden", "private", "").await;
    let open = lab.put_page(other, "map", "Map", "workspace", "").await;
    let mine = lab.put_page(owner, "diary", "Diary", "private", "").await;
    let mut mark =
        json!({"id":id,"expected":"1","state":"filed","result":"Two pages","pages":[private]});
    lab.browser_op(&cookie, "saved.mark", &mark).await.is(404);
    mark["pages"] = json!(["map", mine, "diary"]);
    let agent = private_agent(&lab, &cookie).await;
    let key = "saved-mark-first-key";
    let filed = async || {
        agent
            .op(&lab, "saved.mark", mark.clone(), key)
            .await
            .is(200)
            .json()
    };
    let receipt = filed().await;
    assert_eq!(receipt["data"]["rev"], "2");
    assert_eq!(filed().await, receipt);
    lab.browser_op(&cookie, "saved.mark", &mark).await.is(409);
    let get = json!({"id":id});
    let detail = call("saved.get", get.clone()).await;
    assert_eq!(detail["text"], "First snow");
    assert_eq!(detail["result"], "Two pages");
    assert_eq!(detail["pages"].as_array().unwrap().len(), 2);
    assert_eq!(
        call("saved.list", json!({"query":"plan","state":"filed"})).await["total_count"],
        1
    );
    lab.exec_with(
        "UPDATE pages SET scope='private' WHERE workspace_id=$1 AND id=$2",
        open,
    )
    .await;
    let detail = call("saved.get", get).await;
    assert_eq!(detail["pages"].as_array().unwrap().len(), 1);
    assert_eq!(detail["pages"][0]["page"], mine.to_string());
}

#[tokio::test]
async fn the_wiki_opens_the_original_as_text_and_keeps_other_wiki_paths() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let (_, email) = lab.human("noor", "owner").await;
    let other = lab.sign_in(&email).await;
    let page = lab
        .put_page(owner, "plans", "Plans <here>", "private", "On paper")
        .await;
    let mut input = part("<script>hello()</script>\n**Snow** [[plans]]\u{202e}");
    input["title"] = json!("A <winter> plan");
    input["note"] = json!("Keep <this> & that");
    let saved = lab
        .browser_op(&cookie, "saved.add", &input)
        .await
        .is(200)
        .json();
    let id = saved["data"]["id"].as_str().unwrap();
    let path = format!("/wiki/saved/{id}");
    assert_eq!(saved["data"]["url"], path);
    let mark = json!({"id":id,"expected":"1","state":"filed","pages":["plans"],"result":"Stored <safely>"});
    lab.browser_op(&cookie, "saved.mark", &mark).await.is(200);
    lab.put_page(
        owner,
        "saved/notes",
        "Wiki notes",
        "workspace",
        "Still here",
    )
    .await;
    let clash = lab
        .put_page(
            owner,
            &format!("saved/{id}"),
            "Wiki collision",
            "private",
            "Still readable",
        )
        .await;
    let expired = lab.get("/wiki/saved?cursor=old", &cookie).await.is(410);
    assert!(expired.body.contains("This link expired"));
    let wiki = lab.get("/find?show=wiki", &cookie).await.is(200);
    assert!(wiki.body.contains(r#"href="/wiki/saved">Saved chats"#));
    assert!(wiki.body.contains(&format!("/wiki/{clash}")));
    assert!(
        lab.get(&format!("/wiki/{clash}"), &cookie)
            .await
            .is(200)
            .body
            .contains("Still readable")
    );
    assert!(
        lab.get("/wiki/saved/notes", &cookie)
            .await
            .is(200)
            .body
            .contains("Still here")
    );

    let list = lab
        .get("/wiki/saved?state=filed&q=snow", &cookie)
        .await
        .is(200);
    check_page("saved list", &list);
    assert!(list.body.contains(&path));
    assert!(list.body.contains("A &lt;winter&gt; plan"));
    for query in ["state=waiting", "q=rain"] {
        let empty = lab
            .get(&format!("/wiki/saved?{query}"), &cookie)
            .await
            .is(200);
        assert!(!empty.body.contains(&path));
    }
    let detail = lab.get(&path, &cookie).await.is(200);
    check_page("saved detail", &detail);
    for shown in [
        "&lt;script&gt;hello()&lt;/script&gt;\n**Snow** [[plans]]",
        "Keep &lt;this&gt; &amp; that",
        r"[[plans]]\u{202e}",
        "Plans &lt;here&gt;",
        "Stored &lt;safely&gt;",
    ] {
        assert!(detail.body.contains(shown), "{shown}");
    }
    assert!(detail.body.contains(&format!("/wiki/{page}")));
    assert!(!detail.body.contains("Still readable"));
    assert!(!lab.get(&path, "").await.body.contains("Snow"));
    lab.get(&path, &other).await.is(404);
    assert!(
        !lab.get("/wiki/saved", &other)
            .await
            .is(200)
            .body
            .contains(&path)
    );

    let long = part(&format!("{}last line", "<".repeat(17000)));
    let saved = lab
        .browser_op(&cookie, "saved.add", &long)
        .await
        .is(200)
        .json();
    let path = saved["data"]["url"].as_str().unwrap();
    let preview = lab.get(path, &cookie).await.is(200);
    check_page("saved preview", &preview);
    assert!(preview.body.contains("?all=1"));
    let full = lab.get(&format!("{path}?all=1"), &cookie).await.is(200);
    let cursor = full
        .body
        .split_once("?all=1&amp;cursor=")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let last = lab
        .get(&format!("{path}?all=1&cursor={cursor}"), &cookie)
        .await
        .is(200);
    assert!(last.body.contains("last line"));
}

#[tokio::test]
async fn only_the_owner_can_erase_a_session_and_it_stays_erased() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let agent = private_agent(&lab, &cookie).await;
    let (_, email) = lab.human("noor", "owner").await;
    let other = lab.sign_in(&email).await;
    let input = part(&"First snowfall".repeat(1200));
    let add = async || {
        agent
            .op(&lab, "saved.add", input.clone(), "saved-first-part")
            .await
    };
    let first = add().await.is(200).json();
    let id = first["data"]["id"].as_str().unwrap();
    let path = format!("/wiki/saved/{id}");
    let mut next = part("Second snowfall");
    next["part"] = json!(2);
    lab.browser_op(&cookie, "saved.add", &next).await.is(200);
    let mut keep = part("Keep this one");
    keep["session"] = json!("green");
    lab.browser_op(&cookie, "saved.add", &keep).await.is(200);
    let delete = json!({"id":id,"expected":"1"});
    let legacy = lab.v1_token(owner).await;
    let app = lab.connect(&cookie, "Desktop", "zack-app").await;
    for token in [legacy.as_str(), app.text("access_token")] {
        lab.bare_op(token, "saved.delete", &delete).await.is(403);
    }
    let call = json!({"op":"saved.delete","input":delete,"idempotency_key":"mcp-cannot-delete"});
    let (reply, failed) = app.tool(&lab, "/mcp", "zack_write", call).await;
    assert!(failed, "{reply}");
    assert_eq!(reply["error"]["code"], "forbidden");
    agent
        .op(&lab, "saved.delete", delete.clone(), "agent-cannot-delete")
        .await
        .is(403);
    lab.browser_op(&other, "saved.delete", &delete)
        .await
        .is(404);
    lab.browser_op(&cookie, "saved.delete", &json!({"id":id,"expected":"2"}))
        .await
        .is(409);

    let answer = agent
        .rpc(
            &lab,
            "/mcp",
            "tools/call",
            json!({
                "name":"zack_read","arguments":{"op":"saved.get","input":{"id":id}}
            }),
        )
        .await;
    let compact: Value =
        serde_json::from_str(answer["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let resource = async || {
        agent
            .rpc(
                &lab,
                "/mcp",
                "resources/read",
                json!({"uri":compact["file"]}),
            )
            .await
    };
    assert!(resource().await["result"]["contents"].is_array());

    let page = lab.get(&path, &cookie).await.is(200);
    let post = format!("/saved/{id}/delete");
    assert!(page.body.contains(&format!(r#"action="{post}""#)));
    assert!(page.body.contains("<summary>Delete chat</summary>"));
    assert!(page.body.contains("Delete all parts permanently"));
    let csrf = page.hidden("csrf");
    let rev = page.hidden("rev");
    lab.submit(&post, &cookie, &[("csrf", &csrf), ("rev", &rev)])
        .await
        .is(403);
    let fields = [
        ("csrf", csrf.as_str()),
        ("rev", rev.as_str()),
        ("action", "delete"),
    ];
    lab.submit(&post, &other, &fields).await.is(403);
    for _ in 0..2 {
        let reply = lab.submit(&post, &cookie, &fields).await.is(303);
        assert_eq!(reply.header("location"), "/wiki/saved");
    }
    lab.get(&path, &cookie).await.is(404);
    assert_eq!(resource().await["error"]["data"]["status"], 404);
    add().await.is(404);
    lab.browser_op(&cookie, "saved.add", &input).await.is(404);
    next["part"] = json!(3);
    agent
        .op(&lab, "saved.add", next.clone(), "saved-later-part")
        .await
        .is(404);
    assert_eq!(
        lab.count("SELECT count(*) FROM saved_chats WHERE workspace_id=$1 AND session='blue'")
            .await,
        0
    );
    assert_eq!(
        lab.count(
            "SELECT count(*) FROM saved_chats WHERE workspace_id=$1 AND transcript='Keep this one'"
        )
        .await,
        1
    );
    assert_eq!(lab.count("SELECT count(*) FROM audit_events WHERE workspace_id=$1 AND op='saved.delete' AND subjects='{}' AND safe_changes='[]' AND NOT undoable").await, 1);
    let history = lab
        .browser_op(&cookie, "event.list", &json!({}))
        .await
        .is(200);
    assert!(!history.body.contains("snowfall"));
    assert!(!history.body.contains("Winter plans"));
    lab.browser_op(&other, "saved.add", &next).await.is(200);
}

#[tokio::test]
async fn saved_fact_details_follow_the_reader_in_the_browser_and_mcp() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let trusted = private_agent(&lab, &cookie).await;
    let limited = lab.connect(&cookie, "Codex", "zack-cli").await;
    let (_, email) = lab.human("noor", "admin").await;
    let other = lab.sign_in(&email).await;
    let page = lab
        .put_page(owner, "calendar", "Calendar", "workspace", "")
        .await;
    let chat = lab
        .browser_op(&cookie, "saved.add", &part("A winter surprise"))
        .await
        .is(200)
        .json();
    let id = chat["data"]["id"].as_str().unwrap();
    let fact = |text: &str| {
        json!({"id":Id::new_v4(),"page":page,"kind":"decision","text":text,
        "source_ref":format!("saved:{id}"),"quote":"winter surprise","valid_from":"2026-01-03T12:00:00Z"})
    };
    lab.browser_op(&other, "fact.record", &fact("Unseen"))
        .await
        .is(404);
    let mut bad = fact("Bad quote");
    bad["quote"] = json!("unrelated");
    lab.browser_op(&cookie, "fact.record", &bad).await.is(400);
    let written = lab
        .browser_op(&cookie, "fact.record", &fact("Published sentence"))
        .await
        .is(200)
        .json();
    assert_eq!(written["data"]["quote"], "winter surprise");
    for (op, args) in [
        ("fact.list", json!({"page":page})),
        ("event.list", json!({})),
        ("search", json!({"query":"Published sentence"})),
    ] {
        let read = lab.browser_op(&other, op, &args).await.is(200);
        for hidden in [id, "winter surprise", "Winter plans", "saved:", "saved.add"] {
            assert!(!read.body.contains(hidden), "{op} disclosed {hidden}");
        }
    }
    for (who, allowed) in [(&cookie, true), (&other, false)] {
        let html = lab.get("/wiki/calendar", who).await.is(200).body;
        assert!(html.contains("Published sentence"));
        assert_eq!(
            html.contains(&format!("href=\"/wiki/saved/{id}\"")),
            allowed
        );
        assert_eq!(html.contains("Winter plans"), allowed);
        assert_eq!(html.contains("winter surprise"), allowed);
        assert!(!html.contains("Saved chat,"));
    }
    let args = json!({"op":"fact.list","input":{"page":page}});
    for large in [false, true] {
        if large {
            for _ in 0..3 {
                lab.browser_op(&cookie, "fact.record", &fact(&"x".repeat(3700)))
                    .await
                    .is(200);
            }
        }
        for (device, allowed) in [(&trusted, true), (&limited, false)] {
            let (answer, error) = device
                .tool_full(&lab, "/mcp", "zack_read", args.clone())
                .await;
            assert!(!error);
            let text = answer.to_string();
            assert!(text.contains("Published sentence"));
            for word in ["Winter plans", "winter surprise", id] {
                assert_eq!(text.contains(word), allowed);
            }
        }
    }
    let (preview, _) = trusted.tool(&lab, "/mcp", "zack_read", args).await;
    let uri = preview["file"].as_str().unwrap();
    lab.exec_with("UPDATE connections SET scopes=array_remove(scopes,'private') WHERE workspace_id=$1 AND id=$2",trusted.id("connection_id")).await;
    let reply = trusted
        .rpc(&lab, "/mcp", "resources/read", json!({"uri":uri}))
        .await;
    assert_eq!(reply["error"]["data"]["status"], 404);
    lab.browser_op(&cookie, "saved.delete", &json!({"id":id,"expected":"1"}))
        .await
        .is(200);
    let html = lab.get("/wiki/calendar", &cookie).await.is(200).body;
    assert!(html.contains("Published sentence"));
    assert!(!html.contains(id));
}

#[tokio::test]
async fn redacting_an_uncited_chat_withdraws_saved_answers_without_an_epoch_change() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let agent = private_agent(&lab, &cookie).await;
    let hidden = "Orchid-567";
    let mut input = part(&format!("{hidden} {}", "x".repeat(12000)));
    input["title"] = json!(hidden);
    let chat = lab
        .browser_op(&cookie, "saved.add", &input)
        .await
        .is(200)
        .json();
    let id = &chat["data"]["id"];
    for n in 1..40 {
        lab.browser_op(&cookie, "saved.add", &part(&format!("Row {n}")))
            .await
            .is(200);
    }
    let resource = async |uri: &str| {
        agent
            .rpc(
                &lab,
                "/mcp",
                "resources/read",
                json!({"uri":format!("{uri}?limit=262144")}),
            )
            .await
    };
    let get = json!({"op":"saved.get","input":{"id":id}});
    let list = json!({"op":"saved.list","input":{"limit":40}});
    let mut uris = vec![];
    let epoch = "SELECT access_epoch FROM workspaces WHERE id=$1";
    let before = lab.count(epoch).await;
    for args in [&get, &list] {
        let (preview, failed) = agent.tool(&lab, "/mcp", "zack_read", args.clone()).await;
        assert!(!failed);
        let uri = preview["file"].as_str().unwrap().to_owned();
        assert!(resource(&uri).await.to_string().contains(hidden));
        uris.push(uri);
    }
    lab.browser_op(
        &cookie,
        "saved.redact",
        &json!({"id":id,"expected":"1","passages":[hidden]}),
    )
    .await
    .is(200);
    assert_eq!(lab.count(epoch).await, before);
    for uri in uris {
        assert_eq!(resource(&uri).await["error"]["data"]["status"], 404);
    }
    for args in [get, list] {
        let (fresh, failed) = agent.tool_full(&lab, "/mcp", "zack_read", args).await;
        assert!(!failed);
        assert!(fresh.to_string().contains("[removed]"));
        assert!(!fresh.to_string().contains(hidden));
    }
}

#[tokio::test]
async fn redaction_withdraws_large_mcp_answers_and_never_echoes_passages() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let agent = private_agent(&lab, &cookie).await;
    let hidden = "Orchid-567";
    let chat = lab
        .browser_op(
            &cookie,
            "saved.add",
            &part(&format!("{hidden} {}", "x".repeat(12000))),
        )
        .await
        .is(200)
        .json();
    let id = chat["data"]["id"].as_str().unwrap();
    let page = lab
        .put_page(owner, "garden", "Garden", "workspace", "")
        .await;
    for _ in 0..3 {
        let fact = json!({"id":Id::new_v4(),"page":page,"kind":"decision","text":"y".repeat(3800),
            "source_ref":format!("saved:{id}"),"quote":hidden,"valid_from":"2026-01-03T12:00:00Z"});
        lab.browser_op(&cookie, "fact.record", &fact).await.is(200);
    }
    let resource = async |uri: &str| {
        agent
            .rpc(
                &lab,
                "/mcp",
                "resources/read",
                json!({"uri":format!("{uri}?limit=262144")}),
            )
            .await
    };
    let mut uris = vec![];
    let get = json!({"op":"saved.get","input":{"id":id}});
    let list = json!({"op":"fact.list","input":{"page":page}});
    for args in [&get, &list] {
        let (preview, failed) = agent.tool(&lab, "/mcp", "zack_read", args.clone()).await;
        assert!(!failed);
        let uri = preview["file"].as_str().unwrap().to_owned();
        assert!(resource(&uri).await.to_string().contains(hidden));
        uris.push(uri);
    }
    let input = json!({"id":id,"expected":"1","passages":[hidden]});
    let args = json!({"op":"saved.redact","input":input,"idempotency_key":"redact-from-agent-1"});
    let (reply, failed) = agent.tool(&lab, "/mcp", "zack_write", args).await;
    assert!(!failed);
    assert_eq!(
        reply["data"],
        json!({"transcript":1,"title":0,"note":0,"result":0,"folder":0})
    );
    assert!(!reply.to_string().contains(hidden));
    for uri in uris {
        assert_eq!(resource(&uri).await["error"]["data"]["status"], 404);
    }
    for args in [get, list] {
        let (fresh, failed) = agent.tool_full(&lab, "/mcp", "zack_read", args).await;
        assert!(!failed);
        assert!(!fresh.to_string().contains(hidden));
    }
    let stale = lab
        .browser_op(&cookie, "saved.redact", &input)
        .await
        .is(409);
    assert!(!stale.body.contains(hidden));
    let invalid = json!({"id":id,"expected":"2","passages":[hidden,""]});
    let bad = lab
        .browser_op(&cookie, "saved.redact", &invalid)
        .await
        .is(400);
    assert!(!bad.body.contains(hidden));
    let html = lab.get(&format!("/wiki/saved/{id}"), &cookie).await.is(200);
    assert!(html.body.contains("[removed]"));
    assert!(!html.body.contains(hidden));
}

#[tokio::test]
async fn redaction_is_permanent_even_on_retry_and_the_page_proof_uses_live_words() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let (_, email) = lab.human("sam", "admin").await;
    let other = lab.sign_in(&email).await;
    let call = async |op: &str, input: Value| {
        lab.browser_op(&cookie, op, &input).await.is(200).json()["data"].clone()
    };
    let mut input = part("ababa then a line");
    for field in ["title", "folder", "note"] {
        input[field] = json!("ababa");
    }
    let first = call("saved.add", input.clone()).await;
    let id = first["id"].as_str().unwrap();
    let page = Id::new_v4();
    call("page.save",json!({"id":page,"expected":"0","slug":"private-proof","title":"Calendar","purpose":"knowledge","scope":"workspace","markdown":"Public text",
        "evidence":{"source_ref":format!("saved:{id}"),"quote":"ababa","note":"A note"}})).await;
    let history = json!({"page":page});
    assert_eq!(
        call("page.history", history.clone()).await["items"][0]["evidence"]["quote"],
        "ababa"
    );
    let hidden = lab
        .browser_op(&other, "page.history", &history)
        .await
        .is(200);
    assert!(
        !hidden.body.contains(id)
            && !hidden.body.contains("ababa")
            && !hidden.body.contains("A note")
    );
    call(
        "saved.mark",
        json!({"id":id,"expected":"1","state":"filed","result":"ababa"}),
    )
    .await;
    let redact = json!({"id":id,"expected":"2","passages":["aba","bab"]});
    lab.browser_op(&other, "saved.redact", &redact)
        .await
        .is(404);
    let counts = call("saved.redact", redact).await;
    assert_eq!(
        counts,
        json!({"title":1,"note":1,"transcript":1,"folder":1,"result":1})
    );
    let retry = call("saved.add", input).await;
    assert_eq!(retry["id"], id);
    let current = call("saved.get", json!({"id":id})).await;
    assert_eq!(current["text"], "[removed] then a line");
    assert!(!current.to_string().contains("ababa"));
    assert!(
        call("page.history", history).await["items"][0]["evidence"]
            .get("quote")
            .is_none()
    );
    assert_eq!(
        call("saved.list", json!({"query":"ababa"})).await["total_count"],
        0
    );
}

#[tokio::test]
async fn browser_redaction_is_bound_to_the_owner_and_speaks_both_languages() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let (_, email) = lab.human("other", "admin").await;
    let other = lab.sign_in(&email).await;
    let chat = lab
        .browser_op(&cookie, "saved.add", &part("Dawn at the lake"))
        .await
        .is(200)
        .json();
    let path = chat["data"]["url"].as_str().unwrap();
    let id = chat["data"]["id"].as_str().unwrap();
    let post = format!("/saved/{id}/redact");
    for (lang, title, button) in [
        ("en", "Saved chats", "Remove text"),
        ("de", "Gespeicherte Chats", "Text entfernen"),
    ] {
        let request = Request::get(path)
            .header(header::ACCEPT_LANGUAGE, lang)
            .header(header::COOKIE, &cookie);
        let page = lab.send(request.body(Body::empty()).unwrap()).await.is(200);
        assert!(
            page.body.contains(title) && page.body.contains(button),
            "{lang}"
        );
    }
    let page = lab.get(path, &cookie).await.is(200);
    let form = page
        .body
        .split_once(&format!("action=\"{post}\""))
        .unwrap()
        .1;
    let csrf = form
        .split_once("name=\"csrf\" value=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let fields = [
        ("csrf", csrf),
        ("rev", "1"),
        ("action", "redact"),
        ("text", "lake"),
    ];
    lab.submit(&post, &other, &fields).await.is(403);
    lab.submit(&post, &cookie, &fields).await.is(303);
    let read = lab.get(path, &cookie).await.is(200);
    assert!(read.body.contains("Dawn at the [removed]"));
    assert!(!read.body.contains("lake"));
}
