use super::*;

impl Desk {
    async fn wiki_right(&self, cookie: &str, device: &Device, action: &str) -> Res {
        let csrf = self.lab.get("/agents", cookie).await.is(200).hidden("csrf");
        let fields = [
            ("csrf", csrf.as_str()),
            ("agent", &device.id("actor_id").to_string()),
            ("connection", &device.id("connection_id").to_string()),
            ("action", action),
        ];
        self.lab.submit("/agents", cookie, &fields).await
    }
}

#[tokio::test]
async fn only_the_signed_in_owner_can_allow_page_changes() {
    let desk = Desk::new().await;
    let me = desk.agent.id("actor_id");
    let (_, other, ..) = desk.colleague().await;
    let policy = async || -> Value {
        sqlx::query_scalar("SELECT policy FROM actors WHERE id=$1")
            .bind(me)
            .fetch_one(&desk.lab.pool)
            .await
            .unwrap()
    };
    let form_page = desk.lab.get("/agents", &desk.cookie).await.is(200);
    assert!(form_page.body.contains(">Allow changing wiki pages<"));
    desk.wiki_right(&other, &desk.agent, "pages").await;
    let csrf = form_page.hidden("csrf");
    let id = me.to_string();
    let connection = desk.agent.id("connection_id");
    let word = zack_core::rights::pages(connection);
    let fields = [
        ("csrf", csrf.as_str()),
        ("agent", &id),
        ("connection", &connection.to_string()),
        ("action", "pages"),
    ];
    for device in [&desk.agent, &desk.person] {
        let request = Request::post("/agents")
            .header(header::CONTENT_TYPE, FORM)
            .header(header::AUTHORIZATION, device.bearer())
            .header(header::ORIGIN, ORIGIN)
            .header("sec-fetch-site", "same-origin");
        let reply = desk
            .lab
            .send(request.body(Body::from(form(&fields))).unwrap())
            .await;
        assert!(!reply.status.is_success() && !reply.status.is_redirection());
    }
    assert_eq!(policy().await, json!({}));
    desk.switch(&desk.cookie, me, "ask").await.is(303);
    desk.wiki_right(&desk.cookie, &desk.agent, "pages")
        .await
        .is(303);
    assert_eq!(policy().await, json!({"commit":false, (word.clone()):true}));
    let page = desk.lab.get("/agents", &desk.cookie).await.is(200);
    assert!(page.body.contains(">Require review for wiki pages<"));
    desk.switch(&desk.cookie, me, "alone").await.is(303);
    assert_eq!(policy().await, json!({(word.clone()):true}));
    desk.wiki_right(&desk.cookie, &desk.agent, "suggest")
        .await
        .is(303);
    assert_eq!(policy().await, json!({}));
}

fn page(id: Id, rev: &str, slug: &str, scope: &str) -> Value {
    json!({"id":id, "expected":rev, "slug":slug, "title":slug, "scope":scope,
        "markdown":format!("Text after {rev}"), "purpose":"knowledge"})
}

/// The same agent on a second installation with the private checkbox selected.
async fn private_connection(desk: &Desk) -> Device {
    let lab = &desk.lab;
    let key = keypair();
    let asked = lab.request_device(&key, "Codex", "zack-cli").await;
    let path = link(&asked);
    let csrf = lab.get(&path, &desk.cookie).await.is(200).hidden("csrf");
    let press = [
        ("csrf", csrf.as_str()),
        ("action", "approve"),
        ("code", asked["user_code"].as_str().unwrap()),
        ("private", "1"),
    ];
    lab.submit(&path, &desk.cookie, &press).await.is(303);
    let code = asked["device_code"].as_str().unwrap();
    let tokens = lab
        .poll(&key, "zack-cli", code, VERIFIER)
        .await
        .is(200)
        .json();
    let device = Device { key, tokens };
    assert_eq!(device.id("actor_id"), desk.agent.id("actor_id"));
    device
}

#[tokio::test]
async fn the_switch_is_for_new_pages_and_the_owners_pages_only() {
    let desk = Desk::new().await;
    let agent = &desk.agent;
    let me = agent.id("actor_id");
    let (other, _, colleague, _) = desk.colleague().await;
    let source = desk.issue(&desk.person, "Schedule").await;
    let proposal = async |mut input: Value, to: Id| {
        input["evidence"] = cites(&source);
        let card = desk.staged(agent, "page.save", input).await;
        assert_eq!(card["kind"], "proposal");
        assert_eq!(card["recipient"], to.to_string());
    };
    proposal(page(Id::new_v4(), "0", "first", "workspace"), desk.owner).await;
    let id = Id::new_v4();
    let own = |rev| page(id, rev, "plan", "workspace");
    desk.ok(&desk.person, "page.save", own("0")).await;
    proposal(own("1"), desk.owner).await;
    desk.wiki_right(&desk.cookie, &desk.agent, "pages")
        .await
        .is(303);
    let saved = desk.ok(agent, "page.save", own("1")).await;
    assert_eq!(saved["type"], "page");
    assert_eq!(saved["value"]["author"], me.to_string());
    assert_eq!(saved["value"]["rev"], "2");
    let stale = desk.refused(agent, 409, "page.save", own("1")).await;
    assert_eq!(stale["code"], "stale_revision");
    proposal(page(id, "2", "plan", "private"), desk.owner).await;
    let theirs = Id::new_v4();
    desk.ok(
        &colleague,
        "page.save",
        page(theirs, "0", "other", "workspace"),
    )
    .await;
    proposal(page(theirs, "1", "other", "workspace"), other).await;
    for archive in [true, false] {
        let mut input = own("2");
        input["archived"] = json!(archive);
        desk.refused(agent, 403, "page.save", input).await;
    }
    let fresh = Id::new_v4();
    desk.ok(agent, "page.save", page(fresh, "0", "new", "workspace"))
        .await;
    let owner: Id = sqlx::query_scalar("SELECT owner_id FROM pages WHERE id=$1")
        .bind(fresh)
        .fetch_one(&desk.lab.pool)
        .await
        .unwrap();
    assert_eq!(owner, desk.owner);
    desk.switch(&desk.cookie, me, "ask").await.is(303);
    proposal(page(fresh, "1", "new", "workspace"), desk.owner).await;
}

#[tokio::test]
async fn a_fixed_page_still_needs_review_with_the_direct_save_switch() {
    let desk = Desk::new().await;
    let me = desk.agent.id("actor_id");
    desk.wiki_right(&desk.cookie, &desk.agent, "pages")
        .await
        .is(303);
    let id = Id::new_v4();
    let own = |rev| page(id, rev, "guide", "workspace");
    desk.ok(&desk.person, "page.save", own("0")).await;
    let review = async |action: &str| {
        let input = json!({"id":id,"expected":"1","action":action});
        desk.ok(&desk.person, "page.review", input).await;
    };
    review("fix").await;
    let mut change = own("1");
    change["evidence"] = cites(&desk.issue(&desk.person, "Guide").await);
    let card = desk.staged(&desk.agent, "page.save", change).await;
    assert_eq!(card["kind"], "proposal");
    assert_eq!(card["recipient"], desk.owner.to_string());
    review("unfix").await;
    let saved = desk.ok(&desk.agent, "page.save", own("1")).await;
    assert_eq!(saved["value"]["author"], me.to_string());
    assert_eq!(saved["value"]["rev"], "2");
}

#[tokio::test]
async fn private_pages_need_both_the_switch_and_this_connections_grant() {
    let desk = Desk::new().await;
    let granted = private_connection(&desk).await;
    let (_, _, colleague, _) = desk.colleague().await;
    let id = Id::new_v4();
    let own = |rev| page(id, rev, "notes", "private");
    desk.ok(&desk.person, "page.save", own("0")).await;
    desk.refused(&granted, 403, "page.save", own("1")).await;
    let me = granted.id("actor_id");
    desk.wiki_right(&desk.cookie, &granted, "pages")
        .await
        .is(303);
    desk.refused(&desk.agent, 404, "page.save", own("1")).await;
    let fresh = page(Id::new_v4(), "0", "draft", "private");
    desk.refused(&desk.agent, 400, "page.save", fresh.clone())
        .await;
    desk.ok(&granted, "page.save", fresh).await;
    let saved = desk.ok(&granted, "page.save", own("1")).await;
    assert_eq!(saved["value"]["author"], me.to_string());
    let get = json!({"ref":"wiki:notes"});
    let read = desk.ok(&desk.person, "page.get", get.clone()).await;
    assert_eq!(read["markdown"], "Text after 1");
    for device in [&desk.agent, &colleague] {
        desk.refused(device, 404, "page.get", get.clone()).await;
    }
    let mut share = page(id, "2", "notes", "workspace");
    share["evidence"] = cites(&desk.issue(&desk.person, "Schedule").await);
    let share_evidence = share["evidence"].clone();
    desk.refused(&granted, 403, "page.save", share).await;
    let review = json!({"id":id,"expected":"2","action":"fix"});
    desk.ok(&desk.person, "page.review", review).await;
    let mut change = own("2");
    change["evidence"] = share_evidence;
    desk.refused(&granted, 403, "page.save", change).await;
    let theirs = Id::new_v4();
    desk.ok(
        &colleague,
        "page.save",
        page(theirs, "0", "other", "private"),
    )
    .await;
    desk.refused(
        &granted,
        404,
        "page.save",
        page(theirs, "1", "other", "private"),
    )
    .await;
    desk.switch(&desk.cookie, me, "ask").await.is(303);
    desk.refused(&granted, 403, "page.save", own("2")).await;
}

#[tokio::test]
async fn the_agent_signs_the_version_and_the_owner_can_undo_it() {
    let desk = Desk::new().await;
    let agent = private_connection(&desk).await;
    let me = agent.id("actor_id");
    desk.wiki_right(&desk.cookie, &agent, "pages").await.is(303);
    let id = Id::new_v4();
    let input = |rev| page(id, rev, "handbook", "private");
    desk.ok(&desk.person, "page.save", input("0")).await;
    let mut edit = input("1");
    let proof =
        json!({"source_ref":"wiki:handbook", "note":"From the original", "quote":"Text after 0"});
    edit["evidence"] = proof.clone();
    edit["evidence"]["quote"] = json!("Missing");
    desk.refused(&agent, 400, "page.save", edit.clone()).await;
    let mut shared = page(Id::new_v4(), "0", "public", "workspace");
    shared["evidence"] = proof.clone();
    desk.refused(&agent, 403, "page.save", shared).await;
    edit["evidence"] = proof;
    let key = key();
    let save = async || {
        agent
            .op(&desk.lab, "page.save", edit.clone(), &key)
            .await
            .is(200)
            .json()
    };
    let written = save().await;
    let event = written["event_id"].as_str().unwrap().parse::<Id>().unwrap();
    assert_eq!(save().await["event_id"], written["event_id"]);
    let history = async || {
        desk.ok(&desk.person, "page.history", json!({"page":id}))
            .await
    };
    let versions = history().await;
    let latest = &versions["items"][0];
    assert_eq!(latest["author"], me.to_string());
    assert_eq!(latest["evidence"]["source_ref"], format!("page:{id}"));
    let browser = desk.lab.get("/wiki/handbook", &desk.cookie).await.is(200);
    assert!(browser.body.contains("Codex (agent)"));
    let sync = async |device: &Device| {
        device
            .read(&desk.lab, "/api/v1/sync?since=0&limit=500")
            .await
            .is(200)
            .body
    };
    assert!(
        sync(&desk.person)
            .await
            .contains(&format!("\"author\":\"{me}\""))
    );
    assert!(!sync(&desk.agent).await.contains("handbook"));
    desk.undo(&agent, event).await.is(403);
    desk.undo(&desk.person, event).await.is(200);
    let versions = history().await;
    assert_eq!(versions["items"][0]["markdown"], "Text after 0");
    assert_eq!(versions["items"][0]["rev"], "3");
    assert_eq!(versions["items"][1]["author"], me.to_string());
    desk.undo(&desk.person, event).await.is(409);
    let new = page(Id::new_v4(), "0", "fresh", "workspace");
    let made = desk.op(&agent, "page.save", new).await.is(200).json();
    let event = made["event_id"].as_str().unwrap().parse().unwrap();
    desk.undo(&desk.person, event).await.is(200);
    desk.refused(&desk.person, 404, "page.get", json!({"ref":"wiki:fresh"}))
        .await;
}

#[tokio::test]
async fn private_facts_need_the_same_permission_and_a_visible_source() {
    let desk = Desk::new().await;
    let agent = private_connection(&desk).await;
    let me = agent.id("actor_id");
    let id = Id::new_v4();
    desk.ok(&desk.person, "page.save", page(id, "0", "guide", "private"))
        .await;
    let fact = || {
        json!({"id":Id::new_v4(), "page":id, "kind":"fact", "text":"A private fact",
        "source_ref":"wiki:guide", "valid_from":Utc::now()})
    };
    desk.refused(&agent, 403, "fact.record", fact()).await;
    desk.wiki_right(&desk.cookie, &agent, "pages").await.is(303);
    desk.refused(&desk.agent, 404, "fact.record", fact()).await;
    let mut bad = fact();
    bad["source_ref"] = json!("wiki:missing");
    desk.refused(&agent, 404, "fact.record", bad).await;
    let saved = desk.ok(&agent, "fact.record", fact()).await;
    assert_eq!(saved["author"], me.to_string());
    let list = json!({"page":id});
    let known = desk.ok(&desk.person, "fact.list", list.clone()).await;
    assert_eq!(known["items"][0]["id"], saved["id"]);
    desk.refused(&desk.agent, 404, "fact.list", list).await;
    desk.switch(&desk.cookie, me, "ask").await.is(303);
    desk.refused(&agent, 403, "fact.record", fact()).await;
}

#[tokio::test]
async fn mcp_distinguishes_a_saved_page_from_a_suggestion_even_in_a_preview() {
    let desk = Desk::new().await;
    let source = desk.issue(&desk.person, "Schedule").await;
    let send = async |input: Value| {
        let args = json!({"op":"page.save", "input":input, "idempotency_key":key()});
        let (answer, error) = desk.agent.tool(&desk.lab, "/mcp", "zack_write", args).await;
        assert!(!error, "{answer}");
        answer
    };
    let mut first = page(Id::new_v4(), "0", "draft", "workspace");
    first["evidence"] = cites(&source);
    let card = send(first).await;
    assert_eq!(card["page_save"], "suggested");
    assert_eq!(card["data"]["kind"], "proposal");
    desk.wiki_right(&desk.cookie, &desk.agent, "pages")
        .await
        .is(303);
    let mut second = page(Id::new_v4(), "0", "guide", "workspace");
    second["markdown"] = json!("a".repeat(INLINE_LIMIT + 1));
    let preview = send(second).await;
    assert!(preview["file"].is_string());
    assert_eq!(preview["page_save"], "saved");
}

#[tokio::test]
async fn every_agents_switch_fits_on_the_phone() {
    let desk = Desk::new().await;
    sqlx::query(
        "INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key)
         SELECT $1,$2,'Laptop '||n,'zack-cli',decode('00','hex') FROM generate_series(1,100) n",
    )
    .bind(desk.lab.ws)
    .bind(desk.agent.id("actor_id"))
    .execute(&desk.lab.pool)
    .await
    .unwrap();
    let mut seen = 0;
    while seen < 101 {
        let path = format!("/agents?start={seen}");
        let page = desk.lab.get(&path, &desk.cookie).await.is(200);
        check_page("agents", &page);
        let count = page.body.matches(">Allow changing wiki pages<").count();
        assert!(count > 0);
        if seen > 0 {
            let back = desk
                .lab
                .submit(
                    &path,
                    &desk.cookie,
                    &[
                        ("csrf", &page.hidden("csrf")),
                        ("agent", &page.hidden("agent")),
                        ("connection", &page.hidden("connection")),
                        ("action", "pages"),
                    ],
                )
                .await;
            assert_eq!(back.is(303).header("location"), path);
        }
        seen += count;
        assert_eq!(
            page.body.contains(&format!("href=\"?start={seen}\"")),
            seen < 101
        );
    }
    assert_eq!(seen, 101);
}

#[tokio::test]
async fn one_connection_cannot_open_another_or_write_house_rules() {
    let desk = Desk::new().await;
    let second = private_connection(&desk).await;
    desk.wiki_right(&desk.cookie, &desk.agent, "pages")
        .await
        .is(303);
    let proof = cites(&desk.issue(&desk.person, "House style").await);
    let draft = |name| {
        let mut input = page(Id::new_v4(), "0", name, "workspace");
        input["evidence"] = proof.clone();
        input
    };
    desk.staged(&second, "page.save", draft("book")).await;
    desk.staged(&desk.agent, "page.save", draft(zack_proto::house::HOUSE))
        .await;
    desk.ok(&desk.agent, "page.save", draft("guide")).await;
    desk.wiki_right(&desk.cookie, &desk.agent, "suggest")
        .await
        .is(303);
    desk.staged(&desk.agent, "page.save", draft("more")).await;
}
