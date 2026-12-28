//! Who may touch keys, and what the pages say about it. A person in a browser decides about keys,
//! nothing that lies on a computer does.
use super::*;

struct Person {
    id: Id,
    cookie: String,
}
impl Person {
    async fn new(lab: &Lab, name: &str, role: &str) -> Self {
        let (id, email) = lab.human(name, role).await;
        let cookie = lab.sign_in(&email).await;
        Self { id, cookie }
    }
}

impl Lab {
    async fn ask_as(
        &self,
        key: &Ed25519KeyPair,
        label: &str,
        host: Option<&str>,
        back: Option<(&str, &str)>,
    ) -> Res {
        let challenge = keys::b64(&keys::sha256(VERIFIER.as_bytes()));
        let key = keys::b64(key.public_key().as_ref());
        let mut fields = vec![
            ("client_id", "zack-cli"),
            ("label", label),
            ("proof_public_key", key.as_str()),
            ("code_challenge", &challenge),
        ];
        fields.extend(host.map(|host| ("host", host)));
        fields.extend(back.map(|(to, _)| ("redirect_uri", to)));
        fields.extend(back.map(|(_, state)| ("state", state)));
        let request = Request::post("/oauth/device/code").header(header::CONTENT_TYPE, FORM);
        let request = request.body(Body::from(form(&fields))).unwrap();
        self.send(request).await
    }
    /// An agent of this person on a computer with a name.
    async fn on(&self, person: &Person, label: &str, host: &str) -> Device {
        let key = keypair();
        let asked = self.ask_as(&key, label, Some(host), None).await;
        let asked = asked.is(200).json();
        let path = link(&asked);
        let csrf = self.get(&path, &person.cookie).await.is(200).hidden("csrf");
        let press = [
            ("csrf", csrf.as_str()),
            ("action", "approve"),
            ("code", asked["user_code"].as_str().unwrap()),
        ];
        self.submit(&path, &person.cookie, &press).await.is(303);
        let code = asked["device_code"].as_str().unwrap();
        let tokens = self.poll(&key, "zack-cli", code, VERIFIER).await.is(200);
        let tokens = tokens.json();
        Device { key, tokens }
    }
    /// A collection as a person's own page would save it.
    async fn shared(&self, by: &Person, slug: &str, sees: &[Id], approvers: &[Id]) -> Id {
        let id = Id::new_v4();
        let input = json!({ "id": id, "expected": "0", "slug": slug, "purpose": "", "visible_to": sees,
            "writers": [], "approvers": approvers });
        self.browser_op(&by.cookie, "key.collection", &input)
            .await
            .is(200);
        id
    }
    async fn stored(&self, by: &Person, key: &str) {
        let done = self.add_key(&by.cookie, key, CANARY).await;
        assert!([200, 303].contains(&done.status.as_u16()), "{}", done.body);
    }
    /// Writes many keys at once. Nobody opens them, only their names matter.
    async fn named(&self, collection: Id, names: &[String]) {
        sqlx::query(
            "INSERT INTO secrets(workspace_id,collection_id,name,current_version)
             SELECT $1,$2,name,1 FROM unnest($3::text[]) name",
        )
        .bind(self.ws)
        .bind(collection)
        .bind(names)
        .execute(&self.pool)
        .await
        .unwrap();
    }
    async fn rights(&self, slug: &str) -> (Id, i64, Vec<Id>, Vec<Id>, Vec<Id>) {
        sqlx::query_as(
            "SELECT owner_id,rev,visible_to,writers,approvers FROM key_collections
             WHERE workspace_id=$1 AND slug=$2",
        )
        .bind(self.ws)
        .bind(slug)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }
    async fn version_of(&self, name: &str) -> Option<i64> {
        sqlx::query_scalar("SELECT current_version FROM secrets WHERE workspace_id=$1 AND name=$2")
            .bind(self.ws)
            .bind(name)
            .fetch_optional(&self.pool)
            .await
            .unwrap()
    }
}
/// Asks for these keys and returns the path of the card.
async fn wants(lab: &Lab, agent: &Device, keys: &[String]) -> String {
    let refs: Vec<Value> = keys
        .iter()
        .map(|key| json!({ "ref": key, "version": "1" }))
        .collect();
    let input = json!({ "refs": refs, "minutes": 60, "reason": "To deploy",
        "target": { "actor": agent.text("actor_id"), "connection": agent.text("connection_id") } });
    let idem = format!("wants-{}", Id::new_v4());
    let batch = agent.op(lab, "key.request", input, &idem).await.is(200);
    format!("/approve/{}", batch.json()["data"]["id"].as_str().unwrap())
}
async fn press(lab: &Lab, path: &str, cookie: &str, page: &Res, action: &str) -> Res {
    let (csrf, rev) = (page.hidden("csrf"), page.hidden("rev"));
    let mut fields = vec![
        ("csrf", csrf.as_str()),
        ("rev", &rev),
        ("action", action),
        ("minutes", "60"),
    ];
    if page.body.contains("name=\"all\"") {
        fields.push(("all", "1"));
    }
    lab.submit(path, cookie, &fields).await
}

// 1. A collection belongs to a person

#[tokio::test]
async fn an_agent_makes_a_collection_for_its_person() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let noor = Person::new(&lab, "noor", "member").await;
    let agent = lab.on(&mara, "Codex", "studio").await;
    let me = agent.id("actor_id");
    let make = |slug: &str, approvers: &[Id]| {
        json!({ "id": Id::new_v4(), "expected": "0", "slug": slug, "purpose": "Deploys",
            "visible_to": [], "writers": [], "approvers": approvers })
    };
    for (slug, approvers) in [("bare", vec![]), ("named", vec![mara.id])] {
        let made = make(slug, &approvers);
        let idem = format!("collection-{slug}-01");
        agent.op(&lab, "key.collection", made, &idem).await.is(200);
        let (owner, _, _, writers, approvers) = lab.rights(slug).await;
        assert_eq!(owner, mara.id, "{slug}");
        assert_eq!(approvers, [mara.id], "{slug}");
        // It goes on working with what it made.
        assert_eq!(writers, [me], "{slug}");
        let key = json!({ "ref": format!("{slug}/FRESH"), "expected": "0", "value": CANARY });
        let idem = format!("first-key-{slug}-01");
        agent.op(&lab, "key.set", key, &idem).await.is(200);
    }
    // Nobody but its person approves, or the agent would choose who releases keys to it.
    for (n, approvers) in [vec![me], vec![noor.id], vec![mara.id, noor.id]]
        .iter()
        .enumerate()
    {
        let made = make(&format!("other-{n}"), approvers);
        let idem = format!("collection-other-{n}");
        let refused = agent.op(&lab, "key.collection", made, &idem).await.is(403);
        assert!(refused.body.contains(&format!("{ORIGIN}/keys")));
    }
    // It names nobody else in any list. Whoever may write replaces what is stored there later.
    let bot = lab.on(&noor, "Codex", "laptop").await.id("actor_id");
    let own = lab.on(&mara, "Claude", "studio").await.id("actor_id");
    let legacy = lab.v1_token(me).await;
    let there = format!("mara can add people on the Keys page: {ORIGIN}/keys");
    for list in ["visible_to", "writers", "approvers"] {
        for other in [noor.id, bot, own] {
            let mut made = make("smuggled", &[mara.id]);
            made[list] = json!([mara.id, other]);
            let idem = format!("smuggled-{}", Id::new_v4());
            let proof = agent.op(&lab, "key.collection", made.clone(), &idem).await;
            let token = lab.bare_op(&legacy, "key.collection", &made).await;
            for refused in [proof, token] {
                assert!(refused.is(403).body.contains(&there), "{list}");
            }
        }
    }
    let mut both = make("both", &[mara.id]);
    both["visible_to"] = json!([mara.id, me]);
    both["writers"] = json!([me, mara.id]);
    lab.bare_op(&legacy, "key.collection", &both).await.is(200);
    let all = "SELECT count(*) FROM key_collections WHERE workspace_id=$1";
    assert_eq!(lab.count(all).await, 3);
}

/// Whoever stores a key sees first who else can do something with it.
#[tokio::test]
async fn the_keys_page_says_who_else_has_rights_in_a_collection() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let noor = Person::new(&lab, "noor", "member").await;
    let gone = Person::new(&lab, "gone", "member").await;
    let agent = lab.on(&noor, "Codex", "studio").await.id("actor_id");
    lab.shared(&mara, "alone", &[], &[mara.id]).await;
    let input = json!({ "id": Id::new_v4(), "expected": "0", "slug": "shared", "purpose": "",
        "visible_to": [agent], "writers": [noor.id, agent, gone.id], "approvers": [mara.id, noor.id] });
    let saved = lab.browser_op(&mara.cookie, "key.collection", &input).await;
    saved.is(200);
    lab.shared(&noor, "theirs", &[mara.id], &[noor.id]).await;
    sqlx::query("UPDATE actors SET enabled=false WHERE workspace_id=$1 AND id=$2")
        .bind(lab.ws)
        .bind(gone.id)
        .execute(&lab.pool)
        .await
        .unwrap();
    let page = lab.get("/keys", &mara.cookie).await.is(200);
    check_page("keys, who else", &page);
    for says in [
        "<b>alone</b><small>Nobody else can replace its keys or ask for them.</small>",
        // An agent adds keys and replaces none.
        "<b>shared</b><small>Can replace keys: noor (@noor)</small><small>Can ask for keys: noor (@noor), Codex (@codex, noor's agent)</small><small>Approves: you, noor (@noor)</small>",
    ] {
        assert!(page.body.contains(says), "{says}: {}", page.body);
    }
    assert!(!page.body.contains("<b>theirs</b>") && !page.body.contains("@gone"));
    let page = lab.get("/keys", &noor.cookie).await.is(200);
    assert!(page.body.contains("Can replace keys: mara (@mara)"));

    // One that is asked for stands first and is chosen. An unknown name chooses nothing.
    let page = lab.get("/keys?collection=shared", &mara.cookie).await;
    assert!(page.body.contains("value=\"shared\" required checked"));
    assert_eq!(page.body.matches(" checked").count(), 1);
    let page = lab.get("/keys?collection=theirs", &mara.cookie).await;
    assert!(page.body.contains("You cannot store keys in theirs."));
    assert!(!page.body.contains(" checked"));

    // More than the page can list: it says so, and every one of them can still be reached.
    sqlx::query(
        "INSERT INTO key_collections(workspace_id,id,slug,owner_id,purpose,visible_to,writers,approvers)
         SELECT $1,gen_random_uuid(),'team-'||lpad(n::text,3,'0'),$2,repeat('&',300),$3,$3,$3
         FROM generate_series(1,130) n",
    )
    .bind(lab.ws)
    .bind(mara.id)
    .bind(vec![mara.id, noor.id, agent])
    .execute(&lab.pool)
    .await
    .unwrap();
    let page = lab.get("/keys", &mara.cookie).await.is(200);
    check_page("keys, many collections", &page);
    assert!(page.body.contains("Some collections are not listed"));
    let page = lab.get("/keys?collection=team-130", &mara.cookie).await;
    check_page("keys, one of many", &page);
    assert!(page.body.contains("value=\"team-130\" required checked"));
    assert!(page.body.contains("?change=team-130"));
}

/// The hole that was found: an agent changed the collection it had made, and took the person out.
#[tokio::test]
async fn an_agent_changes_neither_rights_nor_a_saved_key() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let agent = lab.on(&mara, "Codex", "studio").await;
    let me = agent.id("actor_id");
    let id = Id::new_v4();
    let made = json!({ "id": id, "expected": "0", "slug": "deploy", "purpose": "", "visible_to": [me],
        "writers": [me], "approvers": [mara.id] });
    agent
        .op(&lab, "key.collection", made, "collection-deploy-1")
        .await
        .is(200);
    lab.stored(&mara, "deploy/TOKEN").await;
    let before = lab.rights("deploy").await;

    let legacy = lab.v1_token(me).await;
    let there = format!("{ORIGIN}/keys");
    let refused = |door: &str, status: u16, body: &str| {
        assert_eq!(status, 403, "{door}: {body}");
        assert!(body.contains(&there), "{door}: {body}");
        assert!(!body.contains(CANARY));
    };
    let take = json!({ "id": id, "expected": before.1.to_string(), "slug": "deploy", "purpose": "",
        "visible_to": [me], "writers": [me], "approvers": [me] });
    // It also may not hand the same rights back unchanged, which is still a decision.
    let mut same = take.clone();
    same["approvers"] = json!([mara.id]);
    for (n, input) in [&take, &same].into_iter().enumerate() {
        let idem = format!("agent-changes-{n:04}");
        let reply = agent.op(&lab, "key.collection", input.clone(), &idem).await;
        refused("op", reply.status.as_u16(), &reply.body);
        let reply = lab.bare_op(&legacy, "key.collection", input).await;
        refused("v1 token", reply.status.as_u16(), &reply.body);
        let write = json!({ "op": "key.collection", "input": input });
        // The harmless half of a batch does not carry the other half through.
        let label = json!({ "op": "label.save", "input": { "id": Id::new_v4(), "expected": "0",
            "name": format!("Deploy {n}"), "color": "#6B84A8" } });
        for (writes, door) in [
            (json!([write]), "one write"),
            (json!([label, write]), "a batch"),
        ] {
            let call = json!({ "writes": writes, "idempotency_key": format!("mcp-changes-{}", Id::new_v4()) });
            let (reply, failed) = agent.tool(&lab, "/mcp/code", "apply", call).await;
            assert!(failed, "{door}: {reply}");
            let text = reply.to_string();
            assert!(text.contains("forbidden"), "{door}: {text}");
        }
        let mut call = input.clone();
        call["action"] = json!("collection");
        call["idempotency_key"] = json!(format!("grouped-changes-{n}"));
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "zack_key", "arguments": call } });
        let reply = agent.mcp(&lab, "/mcp", body).await;
        assert!(reply.body.contains("error") || reply.body.contains("isError\":true"));
    }
    assert_eq!(lab.rights("deploy").await, before);

    // A new key is welcome. One that is there stays, whoever saved it.
    let set = |name: &str, expected: &str| json!({ "ref": format!("deploy/{name}"), "expected": expected, "value": CANARY });
    agent
        .op(&lab, "key.set", set("EXTRA", "0"), "agent-adds-000001")
        .await
        .is(200);
    for (n, (name, expected)) in [("TOKEN", "1"), ("TOKEN", "0"), ("EXTRA", "1")]
        .into_iter()
        .enumerate()
    {
        let idem = format!("agent-replaces-{n:04}");
        let reply = agent.op(&lab, "key.set", set(name, expected), &idem).await;
        refused("key.set", reply.status.as_u16(), &reply.body);
        let old = lab.bare_op(&legacy, "key.set", &set(name, expected)).await;
        assert_eq!(old.status.as_u16(), 403);
        assert_eq!(lab.version_of(name).await, Some(1), "{name}");
    }
    // Its person still replaces it.
    let page = lab.add_key(&mara.cookie, "deploy/TOKEN", CANARY).await;
    let page = page.is(409);
    let (csrf, rev) = (page.hidden("csrf"), page.hidden("rev"));
    let fields = [
        ("csrf", csrf.as_str()),
        ("action", "save"),
        ("collection", "deploy"),
        ("name", "TOKEN"),
        ("value", CANARY),
        ("rev", &rev),
    ];
    lab.submit("/keys", &mara.cookie, &fields).await;
    assert_eq!(lab.version_of("TOKEN").await, Some(2));
}

#[tokio::test]
async fn a_person_makes_and_changes_a_collection_in_the_browser() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let noor = Person::new(&lab, "noor", "member").await;
    let agent = lab.on(&mara, "Codex", "studio").await;
    let me = agent.id("actor_id");
    let page = lab.get("/keys", &mara.cookie).await.is(200);
    check_page("keys, none yet", &page);
    assert!(page.body.contains("New collection"));
    assert!(!page.body.contains("Ask your agent"), "{}", page.body);

    let save = async |by: &Person, page: &Res, name: &str, more: &[(String, &str)]| {
        let hidden = ["csrf", "id", "rev", "shown"].map(|n| (n, page.hidden(n)));
        let mut fields: Vec<(&str, &str)> = hidden.iter().map(|(n, v)| (*n, v.as_str())).collect();
        fields.extend([("name", name), ("purpose", "Cards")]);
        fields.extend(more.iter().map(|(n, v)| (n.as_str(), *v)));
        lab.submit("/keys/collections", &by.cookie, &fields).await
    };
    // Only a name. The approver is the person who makes it.
    let form = lab.get("/keys/collections", &mara.cookie).await.is(200);
    check_page("keys, new collection", &form);
    let approver = format!("name=\"ok:{}\" value=\"1\" checked", mara.id);
    assert!(form.body.contains(&approver), "{}", form.body);
    let own = (format!("ok:{}", mara.id), "1");
    let done = save(&mara, &form, "Card payments", std::slice::from_ref(&own)).await;
    assert!(done.is(303).header("location").starts_with("/keys"));
    let (owner, rev, sees, writers, approvers) = lab.rights("card-payments").await;
    assert_eq!((owner, rev, approvers), (mara.id, 1, vec![mara.id]));
    assert!(sees.is_empty() && writers.is_empty());
    let page = lab.get("/keys", &mara.cookie).await.is(200);
    assert!(page.body.contains("value=\"card-payments\" required"));

    // The owner changes it with the same form. Nobody may ask before, the agent may after.
    let change = "/keys/collections?change=card-payments";
    let form = lab.get(change, &mara.cookie).await.is(200);
    check_page("keys, change a collection", &form);
    let more = [
        own.clone(),
        (format!("see:{me}"), "1"),
        (format!("add:{}", noor.id), "1"),
        (format!("ok:{}", noor.id), "1"),
    ];
    save(&mara, &form, "Card payments", &more).await.is(303);
    let (_, rev, sees, writers, approvers) = lab.rights("card-payments").await;
    assert_eq!((rev, sees, writers), (2, vec![me], vec![noor.id]));
    let approvers: HashSet<Id> = approvers.into_iter().collect();
    assert_eq!(approvers, HashSet::from([mara.id, noor.id]));
    // The form that was open before says so and changes nothing.
    save(&mara, &form, "Card payments", std::slice::from_ref(&own))
        .await
        .is(409);
    // Somebody has to be able to approve, and an agent cannot.
    let form = lab.get(change, &mara.cookie).await.is(200);
    save(&mara, &form, "Card payments", &[]).await.is(400);
    save(&mara, &form, "Card payments", &[(format!("ok:{me}"), "1")])
        .await
        .is(400);
    assert_eq!(lab.rights("card-payments").await.1, 2);

    // Others do not get the form, and a member who is no owner cannot send it.
    lab.get(change, &noor.cookie).await.is(404);
    let theirs = lab.get("/keys/collections", &noor.cookie).await.is(200);
    let foreign = [
        ("csrf", theirs.hidden("csrf")),
        ("id", form.hidden("id")),
        ("rev", "2".into()),
        ("shown", String::new()),
        ("name", "Card payments".into()),
        ("purpose", String::new()),
        ("ok", String::new()),
    ];
    let mut foreign: Vec<_> = foreign.iter().map(|(n, v)| (*n, v.as_str())).collect();
    let ok = format!("ok:{}", noor.id);
    foreign.push((&ok, "1"));
    let refused = lab
        .submit("/keys/collections", &noor.cookie, &foreign)
        .await;
    assert!([403, 404].contains(&refused.status.as_u16()));
    assert_eq!(lab.rights("card-payments").await.1, 2);
}

impl Lab {
    /// A collection as older versions left it, which also belongs to agents.
    async fn older(&self, slug: &str, owner: Id, sees: &[Id], adds: &[Id], ok: &[Id]) {
        sqlx::query(
            "INSERT INTO key_collections(workspace_id,slug,owner_id,purpose,visible_to,writers,approvers)
             VALUES($1,$2,$3,'As before',$4,$5,$6)",
        )
        .bind(self.ws)
        .bind(slug)
        .bind(owner)
        .bind(sees)
        .bind(adds)
        .bind(ok)
        .execute(&self.pool)
        .await
        .unwrap();
    }
    async fn enable(&self, who: Id, on: bool) {
        let sql = format!("UPDATE actors SET enabled={on} WHERE workspace_id=$1 AND id=$2");
        self.exec_with(&sql, who).await;
    }
    /// Whether this person can make the collection theirs. The page and the vault agree.
    async fn takes(&self, by: &Person, slug: &str) -> bool {
        let sql = "SELECT id,rev FROM key_collections WHERE workspace_id=$1 AND slug=$2";
        let (id, rev): (Id, i64) = sqlx::query_as(sql)
            .bind(self.ws)
            .bind(slug)
            .fetch_one(&self.pool)
            .await
            .unwrap();
        let page = self.get("/keys", &by.cookie).await.is(200);
        let offered = page.body.contains(&format!("?change={slug}\""));
        let path = format!("/keys/collections?change={slug}");
        let form = self.get(&path, &by.cookie).await.status.as_u16();
        let input = json!({ "id": id, "expected": rev.to_string(), "slug": slug, "purpose": "",
            "visible_to": [], "writers": [], "approvers": [by.id] });
        let done = self.browser_op(&by.cookie, "key.collection", &input).await;
        let after = self.rights(slug).await;
        if done.status.as_u16() == 200 {
            assert!(offered && form == 200, "{slug}: {form} {}", page.body);
            assert_eq!((after.0, after.1), (by.id, rev + 1), "{slug}");
            return true;
        }
        assert!(!offered && form == 404, "{slug}: {form} {}", page.body);
        done.is(403);
        assert_eq!(after.1, rev, "{slug}");
        false
    }
}

/// An agent whose person is gone keeps what it owns until somebody who approved there takes it.
#[tokio::test]
async fn an_orphaned_collection_belongs_to_whoever_takes_it_over() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let noor = Person::new(&lab, "noor", "admin").await;
    let bob = Person::new(&lab, "bob", "member").await;
    let agent = lab.on(&bob, "Codex", "studio").await.id("actor_id");
    lab.shared(&mara, "legacy", &[agent, noor.id], &[noor.id])
        .await;
    lab.exec_with(
        "UPDATE key_collections SET owner_id=$2 WHERE workspace_id=$1",
        agent,
    )
    .await;
    lab.enable(bob.id, false).await;
    // To own the workspace is no reason.
    assert!(!lab.takes(&mara, "legacy").await);
    assert!(lab.takes(&noor, "legacy").await);
    assert!(!lab.takes(&mara, "legacy").await);
}

/// What an agent owns is for its person as long as that person is here.
#[tokio::test]
async fn a_collection_of_an_agent_is_for_its_person() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let noor = Person::new(&lab, "noor", "admin").await;
    let bob = Person::new(&lab, "bob", "member").await;
    let agent = lab.on(&bob, "Codex", "studio").await.id("actor_id");
    let both = [mara.id, noor.id];
    lab.older("made", agent, &both, &both, &both).await;
    // It does not matter whether the agent itself still works.
    lab.enable(agent, false).await;
    for other in [&mara, &noor] {
        assert!(!lab.takes(other, "made").await);
    }
    assert!(lab.takes(&bob, "made").await);
}

/// Nobody gets more than they had: a writer waits for the approver, and whoever only knew the
/// names gets nothing.
#[tokio::test]
async fn a_writer_takes_over_only_when_nobody_approves() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let noor = Person::new(&lab, "noor", "member").await;
    let zoe = Person::new(&lab, "zoe", "member").await;
    let bob = Person::new(&lab, "bob", "member").await;
    let agent = lab.on(&bob, "Codex", "studio").await.id("actor_id");
    for (slug, owner) in [("agents", agent), ("persons", bob.id)] {
        let gone = [noor.id, bob.id];
        lab.older(slug, owner, &[mara.id], &[zoe.id, bob.id], &gone)
            .await;
    }
    lab.older("closed", bob.id, &[mara.id, zoe.id], &[bob.id], &[bob.id])
        .await;
    lab.enable(bob.id, false).await;
    for slug in ["agents", "persons"] {
        assert!(!lab.takes(&mara, slug).await);
        assert!(!lab.takes(&zoe, slug).await, "noor still approves {slug}");
    }
    lab.enable(noor.id, false).await;
    for slug in ["agents", "persons"] {
        assert!(!lab.takes(&mara, slug).await);
        assert!(lab.takes(&zoe, slug).await, "{slug}");
    }
    // Nobody is left who could open this one, so it stays closed for everybody.
    for person in [&mara, &zoe] {
        assert!(!lab.takes(person, "closed").await);
    }
}

// 2. The card shows everything or cannot be approved

#[tokio::test]
async fn a_key_card_shows_every_name_or_cannot_be_approved() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let agent = lab.on(&mara, "Codex", "studio").await;
    let me = agent.id("actor_id");
    let names = |start: &str, n: usize| -> Vec<String> {
        (0..n).map(|i| format!("{start}_{i:03}")).collect()
    };
    let (first, second) = (names("ALPHA", 60), names("BETA", 40));
    let long = names(&"L".repeat(400), 100);
    let mut asked = vec![];
    for (slug, names) in [("front", &first), ("back", &second), ("wide", &long)] {
        let id = lab.shared(&mara, slug, &[me], &[mara.id]).await;
        lab.named(id, names).await;
        asked.push(
            names
                .iter()
                .map(|name| format!("{slug}/{name}"))
                .collect::<Vec<_>>(),
        );
    }
    let leases = "SELECT count(*) FROM key_leases WHERE workspace_id=$1";

    let hundred = [asked[0].clone(), asked[1].clone()].concat();
    let path = wants(&lab, &agent, &hundred).await;
    let page = lab.get(&path, &mara.cookie).await.is(200);
    check_page("approve, a hundred keys", &page);
    let approve = page.body.find("value=\"approve\"").expect("a button");
    for name in first.iter().chain(&second) {
        let at = page.body.find(&format!(">{name}<")).expect(name);
        assert!(at < approve, "{name} comes after the button");
    }
    // Every collection is named once, over its keys.
    for slug in ["front", "back"] {
        assert_eq!(page.body.matches(&format!(">{slug}<")).count(), 1, "{slug}");
    }
    assert!(!page.body.contains(" more<"), "{}", page.body);
    press(&lab, &path, &mara.cookie, &page, "approve")
        .await
        .is(303);
    assert_eq!(lab.count(leases).await, 1);

    // More text than the card can hold: it says so, and a press on it decides nothing.
    let path = wants(&lab, &agent, &asked[2]).await;
    let page = lab.get(&path, &mara.cookie).await.is(200);
    check_page("approve, too many keys", &page);
    assert!(page.body.contains(CUT), "{}", page.body);
    assert!(!page.body.contains("value=\"approve\""));
    press(&lab, &path, &mara.cookie, &page, "approve")
        .await
        .is(413);
    assert_eq!(lab.count(leases).await, 1);
    // Behind "Show all" every name comes before the button.
    let page = lab.get(&format!("{path}?all=1"), &mara.cookie).await;
    let page = page.is(200);
    let approve = page.body.find("value=\"approve\"").expect("a button");
    for name in &long {
        let at = page.body.find(&format!(">{name}<")).expect(name);
        assert!(at < approve, "{name} comes after the button");
    }
    press(&lab, &path, &mara.cookie, &page, "approve")
        .await
        .is(303);
    assert_eq!(lab.count(leases).await, 2);
}

// 3. The card says who gets it

#[tokio::test]
async fn a_key_card_says_who_receives_the_values() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let bob = Person::new(&lab, "bob", "member").await;
    let own = lab.on(&mara, "deploy-bot", "studio").await;
    let other = lab.on(&bob, "deploy-bot", "alice-laptop").await;
    let lone = lab.on(&bob, "Codex", "alice-laptop").await;
    Person::new(&lab, "claude", "member").await;
    let like = lab.on(&bob, "Claude", "alice-laptop").await;
    let sees = [&own, &other, &lone, &like].map(|d| d.id("actor_id"));
    lab.shared(&mara, "deploy", &sees, &[mara.id]).await;
    lab.stored(&mara, "deploy/TOKEN").await;
    lab.stored(&mara, "deploy/SECOND").await;
    let (one, two) = (
        vec!["deploy/TOKEN".to_owned()],
        vec!["deploy/SECOND".to_owned(), "deploy/TOKEN".to_owned()],
    );
    for (agent, keys, says, twins) in [
        (
            &other,
            &two,
            "<b>deploy-bot</b> (@deploy-bot-2), bob's agent on alice-laptop, receives these values.",
            Some("agent"),
        ),
        (
            &own,
            &one,
            "<b>deploy-bot</b> (@deploy-bot), your agent on studio, receives this value.",
            Some("agent"),
        ),
        (
            &lone,
            &one,
            "<b>Codex</b> (@codex), bob's agent on alice-laptop, receives this value.",
            None,
        ),
        (
            &like,
            &one,
            "bob's agent on alice-laptop, receives this value.",
            Some("person"),
        ),
    ] {
        let path = wants(&lab, agent, keys).await;
        let page = lab.get(&path, &mara.cookie).await.is(200);
        check_page("approve, who receives", &page);
        assert!(page.body.contains(says), "{says}: {}", page.body);
        for kind in ["agent", "person"] {
            let warns = page
                .body
                .contains(&format!("Another {kind} has the same name"));
            assert_eq!(warns, twins == Some(kind), "{kind}: {}", page.body);
        }
        assert!(!page.body.contains("stays in the vault"));
    }
}

// 4. Without an origin no decision

#[tokio::test]
async fn a_cookie_decides_nothing_without_an_origin() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let agent = lab.on(&mara, "Codex", "studio").await;
    lab.shared(&mara, "deploy", &[agent.id("actor_id")], &[mara.id])
        .await;
    lab.stored(&mara, "deploy/TOKEN").await;
    let path = wants(&lab, &agent, &["deploy/TOKEN".into()]).await;
    let page = lab.get(&path, &mara.cookie).await.is(200);
    let (csrf, rev) = (page.hidden("csrf"), page.hidden("rev"));
    let approve = form(&[
        ("csrf", &csrf),
        ("rev", &rev),
        ("action", "approve"),
        ("minutes", "60"),
    ]);
    let issue = json!({ "id": Id::new_v4(), "fields": { "title": "From nowhere" } }).to_string();
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string();
    let kind = "application/json";
    let doors = [
        (path.as_str(), FORM, approve),
        ("/logout", FORM, form(&[("csrf", &csrf)])),
        ("/keys", FORM, form(&[("csrf", &csrf)])),
        ("/api/v1/op/issue.create", kind, issue),
        ("/mcp", kind, list.clone()),
        ("/mcp/code", kind, list),
        ("/oauth/revoke", FORM, String::new()),
    ];
    let send = async |path: &str, kind: &str, body: &str, extra: &[(&str, &str)]| {
        let mut request = Request::post(path)
            .header(header::COOKIE, &mara.cookie)
            .header(header::CONTENT_TYPE, kind)
            .header("idempotency-key", format!("nowhere-{}", Id::new_v4()));
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        lab.send(request.body(Body::from(body.to_owned())).unwrap())
            .await
    };
    for (path, kind, body) in &doors {
        for extra in [
            &[][..],
            &[("origin", "null")],
            &[("origin", "https://evil.example")],
            &[("sec-fetch-site", "cross-site")],
            &[("sec-fetch-site", "same-site")],
            &[("sec-fetch-site", "none")],
        ] {
            let reply = send(path, kind, body, extra).await;
            assert_eq!(
                reply.status.as_u16(),
                403,
                "{path} {extra:?}: {}",
                reply.body
            );
        }
    }
    let nothing = "SELECT (SELECT count(*) FROM key_leases WHERE workspace_id=$1)
        +(SELECT count(*) FROM issues WHERE workspace_id=$1)";
    assert_eq!(lab.count(nothing).await, 0);
    lab.get("/api/v1/ops", &mara.cookie).await.is(200);
    // Either proof is enough. A token needs none.
    let (path, kind, body) = &doors[3];
    for extra in [("origin", ORIGIN), ("sec-fetch-site", "same-origin")] {
        let reply = send(path, kind, body, &[extra]).await;
        assert_ne!(reply.status.as_u16(), 403, "{extra:?}: {}", reply.body);
    }
    agent.op(&lab, "key.list", json!({}), "").await.is(200);
    // A page that is not ours does not sign its visitor in as somebody else either.
    let request =
        Request::post("/api/auth/verify").header(header::CONTENT_TYPE, "application/json");
    let body = json!({ "token": "x" }).to_string();
    lab.send(request.body(Body::from(body)).unwrap())
        .await
        .is(403);
}

#[tokio::test]
async fn doors_for_json_take_nothing_else() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let agent = lab.on(&mara, "Codex", "studio").await;
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string();
    for (path, body) in [
        ("/api/v1/op/key.list", "{}"),
        ("/mcp", ping.as_str()),
        ("/mcp/code", ping.as_str()),
        ("/api/auth/email", "{\"email\":\"mara@example.test\"}"),
        ("/api/auth/verify", "{\"token\":\"x\"}"),
    ] {
        for kind in [
            None,
            Some("text/plain"),
            Some("text/plain;charset=UTF-8, application/json"),
            Some(FORM),
            Some("multipart/form-data; boundary=x"),
        ] {
            let mut request = Request::post(path)
                .header(header::AUTHORIZATION, agent.bearer())
                .header(header::ACCEPT, "application/json, text/event-stream")
                .header(header::ORIGIN, ORIGIN);
            if let Some(kind) = kind {
                request = request.header(header::CONTENT_TYPE, kind);
            }
            let request = request.body(Body::from(body.to_owned())).unwrap();
            let reply = lab.send(request).await;
            assert_eq!(
                reply.status.as_u16(),
                415,
                "{path} {kind:?}: {}",
                reply.body
            );
        }
        let request = Request::post(path)
            .header(header::AUTHORIZATION, agent.bearer())
            .header(header::ACCEPT, "application/json, text/event-stream")
            .header(header::ORIGIN, ORIGIN)
            .header(header::CONTENT_TYPE, "Application/JSON; charset=utf-8");
        let reply = lab
            .send(request.body(Body::from(body.to_owned())).unwrap())
            .await;
        assert_ne!(reply.status.as_u16(), 415, "{path}: {}", reply.body);
    }
}

// 5. Connecting somebody else's computer

const BACK: &str = "http://127.0.0.1:4000/zack";
const STATE: &str = "a-state-that-only-the-program-here-knows";

impl Lab {
    async fn state_of(&self, asked: &Value) -> String {
        sqlx::query_scalar("SELECT state FROM auth_challenges WHERE lookup_digest=$1")
            .bind(keys::sha256(asked["device_code"].as_str().unwrap().as_bytes()).as_slice())
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
    /// Approves without a code and returns the one that the browser takes along.
    async fn pressed(&self, asked: &Value, cookie: &str) -> String {
        let path = link(asked);
        let csrf = self.get(&path, cookie).await.is(200).hidden("csrf");
        let press = [("csrf", csrf.as_str()), ("action", "approve")];
        let page = self.submit(&path, cookie, &press).await.is(200);
        check_page("connect, going back", &page);
        let to = format!("{BACK}?code=");
        let refresh = format!("http-equiv=\"refresh\" content=\"0;url={to}");
        assert!(page.body.contains(&refresh), "{}", page.body);
        assert!(page.body.contains("Type the code that it shows there."));
        let link = page.body.split(&format!("href=\"{to}")).nth(1).unwrap();
        let (code, rest) = link.split_once("&amp;state=").unwrap();
        assert!(rest.starts_with(&format!("{STATE}\"")), "{rest}");
        code.to_owned()
    }
    async fn redeem(&self, key: &Ed25519KeyPair, asked: &Value, verifier: &str, code: &str) -> Res {
        let fields = form(&[
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("client_id", "zack-cli"),
            ("device_code", asked["device_code"].as_str().unwrap()),
            ("code_verifier", verifier),
            ("code", code),
        ]);
        self.proven(key, "POST", "/oauth/token", FORM, fields, "", &[])
            .await
    }
}

/// The browser goes back to the program on its own computer, and only that program gets anything.
#[tokio::test]
async fn one_press_connects_only_the_program_on_this_computer() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let key = keypair();
    let ask = async || {
        let back = Some((BACK, STATE));
        let asked = lab.ask_as(&key, "Codex", Some("studio"), back).await;
        asked.is(200).json()
    };
    let asked = ask().await;
    let page = lab.get(&link(&asked), &mara.cookie).await.is(200);
    check_page("connect, one press", &page);
    assert!(page.body.contains("studio") && !page.body.contains("name=\"code\""));
    assert!(
        page.body
            .contains("<a href=\"/connect\">Type its code instead.</a>")
    );
    let user = asked["user_code"].as_str().unwrap();
    assert!(!page.body.contains(user), "the page gives the code away");

    let code = lab.pressed(&asked, &mara.cookie).await;
    // Whoever sent the link has everything but this code. For them nothing has happened.
    let device = asked["device_code"].as_str().unwrap();
    let polled = lab.poll(&key, "zack-cli", device, VERIFIER).await.is(400);
    assert_eq!(polled.json()["error"], "authorization_pending");
    assert_eq!(lab.state_of(&asked).await, "pending");
    // Whoever only sees the code has neither the verifier nor the key.
    let other = "y".repeat(43);
    let refused = lab.redeem(&key, &asked, &other, &code).await.is(400);
    assert_eq!(refused.json()["error"], "invalid_grant");
    lab.redeem(&keypair(), &asked, VERIFIER, &code)
        .await
        .is(401);
    lab.redeem(&key, &asked, VERIFIER, &other).await.is(400);
    assert_eq!(lab.state_of(&asked).await, "pending");

    let tokens = lab.redeem(&key, &asked, VERIFIER, &code).await.is(200);
    let tokens = tokens.json();
    let device = Device { key, tokens };
    device.read(&lab, "/api/v1/ops").await.is(200);
    // Once, and it ends nothing.
    lab.redeem(&device.key, &asked, VERIFIER, &code)
        .await
        .is(400);
    device.read(&lab, "/api/v1/ops").await.is(200);
    let done = lab.get(&link(&asked), &mara.cookie).await.is(200);
    assert!(done.body.contains("You can close this window."));
    let kept = format!(
        "SELECT count(*) FROM auth_challenges WHERE workspace_id=$1 AND purpose LIKE '%{STATE}%'"
    );
    assert_eq!(lab.count(&kept).await, 0);
}

/// The browser ran elsewhere, or somebody pressed twice, or the program came too late.
#[tokio::test]
async fn a_press_that_leads_nowhere_leaves_the_typed_code() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let key = keypair();
    let ask = async || {
        let back = Some((BACK, STATE));
        let asked = lab.ask_as(&key, "Codex", None, back).await;
        asked.is(200).json()
    };
    // The second press counts, as the browser shows only that one.
    let twice = ask().await;
    let first = lab.pressed(&twice, &mara.cookie).await;
    let second = lab.pressed(&twice, &mara.cookie).await;
    lab.redeem(&key, &twice, VERIFIER, &first).await.is(400);
    lab.redeem(&key, &twice, VERIFIER, &second).await.is(200);

    let asked = ask().await;
    let code = lab.pressed(&asked, &mara.cookie).await;
    // Made older, as if a minute had passed.
    sqlx::query(
        "UPDATE auth_challenges SET purpose=jsonb_set(purpose::jsonb,'{pressed,until}',to_jsonb(now()-interval '1 second'))::text
         WHERE workspace_id=$1 AND state='pending'",
    )
    .bind(lab.ws)
    .execute(&lab.pool)
    .await
    .unwrap();
    lab.redeem(&key, &asked, VERIFIER, &code).await.is(400);
    let path = link(&asked);
    let page = lab.get(&path, &mara.cookie).await.is(200);
    check_page("connect, still waiting", &page);
    assert!(page.body.contains("Is Zack still waiting?") && page.body.contains("name=\"code\""));
    let csrf = page.hidden("csrf");
    let mut press = vec![("csrf", csrf.as_str()), ("action", "approve")];
    press.push(("code", "BCDF-0000"));
    lab.submit(&path, &mara.cookie, &press).await.is(403);
    press[2].1 = asked["user_code"].as_str().unwrap();
    lab.submit(&path, &mara.cookie, &press).await.is(303);
    let device = asked["device_code"].as_str().unwrap();
    lab.poll(&key, "zack-cli", device, VERIFIER).await.is(200);

    // A closed browser decides nothing. Saying no ends it for the program too.
    let asked = ask().await;
    lab.get(&link(&asked), &mara.cookie).await.is(200);
    assert_eq!(lab.state_of(&asked).await, "pending");
    let code = lab.pressed(&asked, &mara.cookie).await;
    let path = link(&asked);
    let csrf = lab.get(&path, &mara.cookie).await.hidden("csrf");
    let deny = [("csrf", csrf.as_str()), ("action", "deny")];
    lab.submit(&path, &mara.cookie, &deny).await.is(303);
    let denied = lab.redeem(&key, &asked, VERIFIER, &code).await.is(400);
    assert_eq!(denied.json()["error"], "access_denied");
}

#[tokio::test]
async fn a_browser_is_sent_to_its_own_computer_only() {
    let lab = Lab::new().await;
    let short = "short";
    for (to, state) in [
        ("https://evil.example/zack", STATE),
        ("http://evil.example:4000/zack", STATE),
        ("http://localhost:4000/zack", STATE),
        (
            "http://127.0.0.1:4000/login?next=https://evil.example",
            STATE,
        ),
        ("zack://127.0.0.1:4000/zack", STATE),
        (BACK, short),
        (
            BACK,
            "a state with spaces and \"quotes\" in it, long enough",
        ),
    ] {
        let key = keypair();
        let refused = lab.ask_as(&key, "Codex", None, Some((to, state))).await;
        let refused = refused.is(400);
        assert_eq!(refused.json()["error"], "invalid_request", "{to} {state}");
    }
    let back = Some(("http://[::1]:4000/zack", STATE));
    lab.ask_as(&keypair(), "Codex", None, back).await.is(200);
}

/// Over SSH, on a phone, for an older program: the code decides, wherever the request came from.
#[tokio::test]
async fn a_computer_without_a_way_back_needs_the_code_it_shows() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let ask = async |host: Option<&str>| {
        let asked = lab.ask_as(&keypair(), "Codex", host, None).await;
        asked.is(200).json()
    };
    let far = ask(Some("mallory-box")).await;
    let (path, code) = (link(&far), far["user_code"].as_str().unwrap());
    let page = lab.get(&path, &mara.cookie).await.is(200);
    check_page("connect, with the code", &page);
    for text in ["mallory-box", "press Deny", "name=\"code\""] {
        assert!(page.body.contains(text), "{text}: {}", page.body);
    }
    assert!(!page.body.contains(code), "the page gives the code away");
    let csrf = page.hidden("csrf");
    for typed in [None, Some(""), Some("BCDF-0000")] {
        let mut press = vec![("csrf", csrf.as_str()), ("action", "approve")];
        press.extend(typed.map(|typed| ("code", typed)));
        let again = lab.submit(&path, &mara.cookie, &press).await.is(403);
        assert!(!again.body.contains(code));
        assert_eq!(lab.state_of(&far).await, "pending", "{typed:?}");
    }
    let typed = code.to_lowercase().replace('-', " ");
    let press = [
        ("csrf", csrf.as_str()),
        ("action", "approve"),
        ("code", &typed),
    ];
    lab.submit(&path, &mara.cookie, &press).await.is(303);
    assert_eq!(lab.state_of(&far).await, "authorized");

    // Saying no needs no code. A computer without a name is called that.
    let unnamed = ask(None).await;
    let path = link(&unnamed);
    let page = lab.get(&path, &mara.cookie).await.is(200);
    assert!(page.body.contains("did not say its name"), "{}", page.body);
    let csrf = page.hidden("csrf");
    let deny = [("csrf", csrf.as_str()), ("action", "deny")];
    lab.submit(&path, &mara.cookie, &deny).await.is(303);
    assert_eq!(lab.state_of(&unnamed).await, "denied");
}

/// Typed on our own page, the code is not asked for a second time.
#[tokio::test]
async fn a_typed_code_is_typed_once() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let ask = async |host: &str| {
        let asked = lab.ask_as(&keypair(), "Codex", Some(host), None).await;
        asked.is(200).json()
    };
    let asked = ask("server-1").await;
    let code = asked["user_code"].as_str().unwrap();
    let typed = [("code", code)];
    let moved = lab.submit("/connect", &mara.cookie, &typed);
    let moved = moved.await.is(303);
    let path = moved.header("location").to_owned();
    assert_eq!(path, link(&asked));
    let both = format!("{}; {}", mara.cookie, moved.cookie());
    let page = lab.get(&path, &both).await.is(200);
    assert!(!page.body.contains("name=\"code\""), "{}", page.body);
    // Not for the one who only got the link, and not for another request.
    let page = lab.get(&path, &mara.cookie).await.is(200);
    assert!(page.body.contains("name=\"code\""));
    let second = link(&ask("server-2").await);
    let page = lab.get(&second, &both).await.is(200);
    assert!(page.body.contains("name=\"code\""));
    // A link that carries the code is not somebody who typed it.
    for given in [format!("/connect/{code}"), format!("/connect?code={code}")] {
        let mut page = lab.get(&given, &mara.cookie).await;
        assert!(page.header("set-cookie").is_empty());
        if page.status.as_u16() == 303 {
            let to = page.header("location").to_owned();
            page = lab.get(&to, &mara.cookie).await;
        }
        assert!(page.body.contains("name=\"code\""), "{given}");
    }
}

// 6. Sign out a computer from elsewhere

#[tokio::test]
async fn a_person_signs_out_their_computers_from_the_start_page() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let noor = Person::new(&lab, "noor", "member").await;
    let lost = lab.on(&mara, "Codex", "lost-laptop").await;
    let kept = lab.on(&mara, "Claude", "studio").await;
    let foreign = lab.on(&noor, "Codex", "noor-box").await;
    let page = lab.get("/", &mara.cookie).await.is(200);
    check_page("home, computers", &page);
    for text in ["lost-laptop", "studio", "Sign out"] {
        assert!(page.body.contains(text), "{text}: {}", page.body);
    }
    assert!(!page.body.contains("noor-box"));

    let request = Request::get("/api/v1/stream")
        .header(header::AUTHORIZATION, lost.bearer())
        .header(header::ACCEPT, "text/event-stream")
        .extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4000))));
    let request = request.body(Body::empty()).unwrap();
    let mut stream = lab
        .router
        .clone()
        .oneshot(request)
        .await
        .unwrap()
        .into_body();
    assert!(frame(&mut stream).await.starts_with("event: change"));

    let csrf = page.hidden("csrf");
    let end = async |device: &Device, cookie: &str, csrf: &str| {
        let action = format!("end:{}", device.text("connection_id"));
        let press = [("csrf", csrf), ("action", action.as_str())];
        lab.submit("/", cookie, &press).await
    };
    // Somebody else's computer is not there, whoever asks.
    let refused = end(&foreign, &mara.cookie, &csrf).await;
    refused.is(404);
    foreign.read(&lab, "/api/v1/ops").await.is(200);
    end(&lost, &mara.cookie, "AAAA").await.is(403);
    lost.read(&lab, "/api/v1/ops").await.is(200);

    end(&lost, &mara.cookie, &csrf).await.is(303);
    lost.read(&lab, "/api/v1/ops").await.is(401);
    let refresh = lost.text("refresh_token");
    lab.refresh(&lost.key, refresh).await.is(400);
    let rest = tokio::time::timeout(Duration::from_secs(5), to_bytes(stream, 100_000)).await;
    rest.expect("the open stream ends").unwrap();
    let page = lab.get("/", &mara.cookie).await.is(200);
    assert!(!page.body.contains("lost-laptop") && page.body.contains("studio"));
    kept.read(&lab, "/api/v1/ops").await.is(200);
}

// 7. Every approver can open the card

#[tokio::test]
async fn whoever_approves_all_collections_may_decide() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let noor = Person::new(&lab, "noor", "member").await;
    let half = Person::new(&lab, "half", "member").await;
    let agent = lab.on(&mara, "Codex", "studio").await;
    let me = agent.id("actor_id");
    let all = [mara.id, noor.id, half.id];
    lab.shared(&mara, "front", &[me], &all).await;
    lab.shared(&mara, "back", &[me], &all[..2]).await;
    lab.stored(&mara, "front/ONE").await;
    lab.stored(&mara, "back/TWO").await;
    let both = ["back/TWO".to_owned(), "front/ONE".to_owned()];
    for (first, second, name, action, word) in [
        (&mara, &noor, "mara", "approve", "approved"),
        (&noor, &mara, "noor", "reject", "rejected"),
    ] {
        let path = wants(&lab, &agent, &both).await;
        let inbox = lab.get("/", &second.cookie).await.is(200);
        assert!(inbox.body.contains(&path), "{}", inbox.body);
        lab.get(&path, &half.cookie).await.is(404);
        assert!(!lab.get("/", &half.cookie).await.body.contains(&path));
        let open = lab.get(&path, &first.cookie).await.is(200);
        let late = lab.get(&path, &second.cookie).await.is(200);
        assert!(late.body.contains("value=\"approve\""));
        press(&lab, &path, &first.cookie, &open, action)
            .await
            .is(303);
        let after = press(&lab, &path, &second.cookie, &late, "approve").await;
        assert!(
            [409, 410].contains(&after.status.as_u16()),
            "{}",
            after.body
        );
        let page = lab.get(&path, &second.cookie).await.is(200);
        check_page("approve, decided by another", &page);
        assert!(
            page.body.contains(&format!("{name} {word} this.")),
            "{}",
            page.body
        );
        assert!(!page.body.contains("<form"));
        let own = lab.get(&path, &first.cookie).await.is(200);
        assert!(own.body.contains(&format!("You {word} this.")));
    }
    let leases = "SELECT count(*) FROM key_leases WHERE workspace_id=$1";
    assert_eq!(lab.count(leases).await, 1);
}

// 8. The small ones

#[tokio::test]
async fn a_key_card_tells_a_stranger_nothing_about_its_handoff() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let noor = Person::new(&lab, "noor", "member").await;
    let agent = lab.on(&mara, "Codex", "studio").await;
    let worker = lab.on(&mara, "Claude", "studio").await;
    let sees = [&agent, &worker].map(|d| d.id("actor_id"));
    // Another person who approves these keys. The handoff decides about them, not this person.
    let third = Person::new(&lab, "third", "member").await;
    lab.shared(&mara, "deploy", &sees, &[mara.id, third.id])
        .await;
    lab.stored(&mara, "deploy/TOKEN").await;
    let id = Id::new_v4();
    let handoff = json!({ "id": id, "target": worker.text("actor_id"), "domain": "deploy", "need": "Ship it",
        "reason": "The key is there", "success": "It is out", "form": "text",
        "deadline": Utc::now() + TimeDelta::hours(1),
        "key_batch": { "refs": [{ "ref": "deploy/TOKEN", "version": "1" }], "minutes": 60 } });
    agent
        .op(&lab, "request.handoff", handoff, "handoff-00000001")
        .await
        .is(200);
    let claim = json!({ "id": id, "expected": "1" });
    worker
        .op(&lab, "request.claim", claim, "claim-0000000001")
        .await
        .is(200);
    let batch: Id = sqlx::query_scalar(
        "SELECT key_batch_id FROM requests WHERE workspace_id=$1 AND kind='handoff'",
    )
    .bind(lab.ws)
    .fetch_one(&lab.pool)
    .await
    .unwrap();
    let path = format!("/approve/{batch}");
    let moved = lab.get(&path, &mara.cookie).await.is(303);
    assert_eq!(moved.header("location"), format!("/approve/{id}"));
    let hidden = lab.get(&path, &noor.cookie).await.is(404);
    assert!(!hidden.body.contains(&id.to_string()));
    let missing = format!("/approve/{}", Id::new_v4());
    assert_eq!(hidden.body, lab.get(&missing, &noor.cookie).await.body);
    // The list and the card agree about who decides.
    for (who, open) in [(&mara, true), (&noor, false), (&third, false)] {
        let inbox = lab.get("/", &who.cookie).await.is(200);
        assert!(!inbox.body.contains(&path));
        assert_eq!(inbox.body.contains(&id.to_string()), open);
        let status = if open { 200 } else { 404 };
        lab.get(&format!("/approve/{id}"), &who.cookie)
            .await
            .is(status);
    }
    lab.get(&path, &third.cookie).await.is(404);
}

/// The largest handoff there can be still ends in a decision.
#[tokio::test]
async fn a_handoff_that_is_cut_is_not_released() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let long = "&".repeat(112);
    let agent = lab.on(&mara, &format!("Sender{long}"), &long).await;
    let worker = lab.on(&mara, &format!("Worker{long}"), &long).await;
    let sees = [&agent, &worker].map(|d| d.id("actor_id"));
    let names = |n: usize, len: usize| -> Vec<String> {
        (0..n)
            .map(|i| format!("{}_{i:03}", "K".repeat(len)))
            .collect()
    };
    let (some, many) = (names(100, 120), names(100, 300));
    for (slug, names) in [("fits", &some), ("wide", &many)] {
        let id = lab.shared(&mara, slug, &sees, &[mara.id]).await;
        lab.named(id, names).await;
    }
    let ask = async |slug: &str, names: &[String], text: &str| -> String {
        let id = Id::new_v4();
        let refs: Vec<Value> = names
            .iter()
            .map(|name| json!({ "ref": format!("{slug}/{name}"), "version": "1" }))
            .collect();
        let handoff = json!({ "id": id, "target": worker.text("actor_id"), "domain": "deploy",
            "need": format!("NEED {text}"), "reason": format!("REASON {text}"),
            "success": format!("SUCCESS {text}"), "form": "text",
            "deadline": Utc::now() + TimeDelta::hours(1),
            "key_batch": { "refs": refs, "minutes": 60 } });
        let idem = format!("large-{}", Id::new_v4());
        agent
            .op(&lab, "request.handoff", handoff, &idem)
            .await
            .is(200);
        let claim = json!({ "id": id, "expected": "1" });
        let idem = format!("claim-{}", Id::new_v4());
        worker.op(&lab, "request.claim", claim, &idem).await.is(200);
        format!("/approve/{id}")
    };
    // Whatever is cut, a text or a name, nothing is released, with the keys or without them.
    for (slug, names, text, then) in [
        ("fits", &some, "&".repeat(3_900), "reject"),
        ("fits", &some, "\u{1f511}".repeat(3_900), "with_key"),
        ("wide", &many, "'x".repeat(1_900), "without_key"),
        ("wide", &many, "short".into(), "with_key"),
    ] {
        let path = ask(slug, names, &text).await;
        let page = lab.get(&path, &mara.cookie).await.is(200);
        check_page("approve, the largest handoff", &page);
        assert!(page.body.contains(CUT) && page.body.contains("NEED "));
        assert!(page.body.contains("value=\"reject\""));
        let named = |page: &Res| {
            let on = |name: &String| page.body.contains(&format!(">{name}<"));
            names.iter().all(on)
        };
        assert_eq!(named(&page), slug == "fits");
        for action in ["with_key", "without_key"] {
            assert!(!page.body.contains(&format!("value=\"{action}\"")));
            press(&lab, &path, &mara.cookie, &page, action)
                .await
                .is(413);
        }
        if then == "reject" {
            press(&lab, &path, &mara.cookie, &page, then).await.is(303);
            continue;
        }
        // All of it is one press away, and there both ways are open.
        let all = format!("{path}?all=1");
        assert!(page.body.contains(&format!("href=\"{all}\">Show all<")));
        let full = lab.get(&all, &mara.cookie).await.is(200);
        assert!(!full.body.contains(CUT) && full.body.contains("</html>"));
        assert!(named(&full));
        let drawn = text.replace('&', "&amp;").replace('\'', "&#39;");
        assert_eq!(full.body.matches(&drawn).count(), 3);
        for action in ["with_key", "without_key"] {
            assert!(full.body.contains(&format!("value=\"{action}\"")));
        }
        press(&lab, &path, &mara.cookie, &full, then).await.is(303);
    }
    // One that fits is not cut and sends nobody anywhere.
    for text in ["short".to_owned(), "x".repeat(1_500)] {
        let path = ask("fits", &some[..20], &text).await;
        let page = lab.get(&path, &mara.cookie).await.is(200);
        check_page("approve, a handoff that fits", &page);
        let last = format!("Finished when: SUCCESS {text}</p>");
        assert!(page.body.contains(&last) && !page.body.contains(CUT));
        press(&lab, &path, &mara.cookie, &page, "with_key")
            .await
            .is(303);
    }
}

const CUT: &str = "Something here is cut.";

/// The last word of every text stands on the card, or nothing on it can be agreed to.
#[tokio::test]
async fn what_a_card_cuts_cannot_be_agreed_to_there() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let agent = lab.on(&mara, "Codex", "studio").await;
    let long = |letters: usize, last: &str| format!("{} {last}", "x".repeat(letters));
    let issue = lab.put_issue(mara.id, 7, "Refunds", "workspace").await;
    sqlx::query("UPDATE issues SET stand=$2 WHERE id=$1")
        .bind(issue)
        .bind(
            json!({ "goal": "", "done": long(1_000, "LASTDONE"), "next": long(1_000, "LASTNEXT"),
            "where": "", "open": "" }),
        )
        .execute(&lab.pool)
        .await
        .unwrap();
    let ask = async |question: String, options: [String; 2]| -> String {
        let id = Id::new_v4();
        let input = json!({ "id": id, "to": mara.id, "issue": issue, "question": question,
            "options": options, "deadline": Utc::now() + TimeDelta::hours(1) });
        let idem = format!("long-ask-{}", Id::new_v4());
        agent.op(&lab, "request.ask", input, &idem).await.is(200);
        format!("/approve/{id}")
    };
    let path = ask(
        long(1_200, "LASTQUESTION"),
        [long(900, "LASTOPTION"), "No".into()],
    );
    let path = path.await;
    let page = lab.get(&path, &mara.cookie).await.is(200);
    check_page("approve, long texts", &page);
    for last in ["LASTQUESTION", "LASTOPTION", "LASTDONE", "LASTNEXT"] {
        assert!(page.body.contains(last), "{last}");
    }
    assert!(!page.body.contains(CUT));
    press(&lab, &path, &mara.cookie, &page, "option:0")
        .await
        .is(303);

    let takeover: Id = sqlx::query_scalar(
        "INSERT INTO requests(workspace_id,kind,requester_id,target_id,state,parent_id,body)
         SELECT workspace_id,'takeover',$2,$3,'pending',id,$4 FROM requests
         WHERE workspace_id=$1 AND kind='ask' RETURNING id",
    )
    .bind(lab.ws)
    .bind(agent.id("actor_id"))
    .bind(mara.id)
    .bind(
        json!({ "type": "takeover", "instruction": long(3_980, "LASTSTEP"),
        "where": long(3_980, "LASTPLACE") }),
    )
    .fetch_one(&lab.pool)
    .await
    .unwrap();
    let page = lab.get(&format!("/approve/{takeover}"), &mara.cookie).await;
    let page = page.is(200);
    check_page("approve, a long takeover", &page);
    assert!(page.body.contains("LASTSTEP") && page.body.contains("LASTPLACE"));
    assert!(page.body.contains("value=\"approve\"") && !page.body.contains(CUT));

    // More than the page has room for. No answer works until all of it was there to read.
    let wide = |last: &str| format!("{} {last}", "&".repeat(3_900));
    let path = ask(wide("LASTQUESTION"), [wide("LASTOPTION"), "No".into()]).await;
    let page = lab.get(&path, &mara.cookie).await.is(200);
    check_page("approve, a question that is cut", &page);
    assert!(page.body.contains(CUT) && !page.body.contains("LASTQUESTION"));
    assert!(!page.body.contains("option:") && !page.body.contains("name=\"answer\""));
    let refused = press(&lab, &path, &mara.cookie, &page, "option:1").await;
    check_page("approve, refused answer", &refused.is(413));
    let (csrf, rev) = (page.hidden("csrf"), page.hidden("rev"));
    let own = [
        ("csrf", csrf.as_str()),
        ("rev", &rev),
        ("action", "answer"),
        ("answer", "Go"),
    ];
    lab.submit(&path, &mara.cookie, &own).await.is(413);
    let open =
        "SELECT count(*) FROM requests WHERE workspace_id=$1 AND kind='ask' AND state='pending'";
    // The form of the short view does not pass for a look at all of it.
    for (action, answer) in [("answer", "Go"), ("option:1", "")] {
        let claims = [
            ("csrf", csrf.as_str()),
            ("rev", &rev),
            ("action", action),
            ("answer", answer),
            ("all", "1"),
        ];
        let shown = lab.submit(&path, &mara.cookie, &claims).await.is(403);
        // Now all of it is there, and the form on this page may answer.
        assert!(shown.body.contains("LASTQUESTION") && shown.body.contains("LASTOPTION"));
        assert_ne!(shown.hidden("csrf"), csrf);
    }
    assert_eq!(lab.count(open).await, 1);
    // Behind "Show all" it can be answered, and both forms there say that all of it was shown.
    let full = lab.get(&format!("{path}?all=1"), &mara.cookie).await;
    let full = full.is(200);
    for last in ["LASTQUESTION", "LASTOPTION", "LASTDONE", "LASTNEXT"] {
        assert!(full.body.contains(last), "{last}");
    }
    assert_eq!(full.body.matches("name=\"all\"").count(), 2);
    press(&lab, &path, &mara.cookie, &full, "option:1")
        .await
        .is(303);
    assert_eq!(lab.count(open).await, 0);
}

#[tokio::test]
async fn cookies_of_a_secure_server_stay_on_it() {
    let lab = Lab::new().await;
    let mut core = Core::new(lab.core.pool.clone(), Some(root()));
    core.public_origin = "https://zack.example.test".into();
    let config = ServerConfig {
        slack_client_id: Some("123.456".into()),
        slack_signing_secret: Some(SLACK.into()),
        ..ServerConfig::default()
    };
    let server = lab.restarted(core, config);
    let page = server.get("/", "").await.is(200);
    let cookie = page.header("set-cookie");
    assert!(cookie.starts_with("__Host-zack_pre="), "{cookie}");
    assert!(cookie.contains("; Secure") && cookie.contains("Path=/;"));
    // Coming back from Slack clears its cookie, which a browser only does for a secure one.
    let (_, cookie) = lab.owner().await;
    let back = Request::get("/api/slack/callback?state=x&error=access_denied")
        .header(header::COOKIE, format!("__Host-{cookie}"));
    let back = server.send(back.body(Body::empty()).unwrap()).await;
    let cleared = back.header("set-cookie");
    assert!(cleared.starts_with("zack_slack_state=;"), "{cleared}");
    assert!(cleared.contains("; Secure"), "{cleared}");
}

#[tokio::test]
async fn a_key_sent_again_after_a_lost_answer_is_stored_once() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    lab.shared(&mara, "deploy", &[], &[mara.id]).await;
    let page = lab.get("/keys", &mara.cookie).await.is(200);
    check_page("keys, before saving", &page);
    let before = page.body.split(">Save key<").next().unwrap();
    assert!(before.contains("If the connection breaks, send it again. The key is stored once."));
    let csrf = page.hidden("csrf");
    let fields = [
        ("csrf", csrf.as_str()),
        ("collection", "deploy"),
        ("name", "TOKEN"),
        ("value", CANARY),
        ("action", "save"),
    ];
    for _ in 0..2 {
        let done = lab.submit("/keys", &mara.cookie, &fields).await.is(303);
        assert!(done.header("location").ends_with("saved=deploy/TOKEN"));
    }
    let versions = "SELECT count(*) FROM secret_versions WHERE workspace_id=$1";
    assert_eq!(lab.count(versions).await, 1);
    // From a new page it is a second key of the same name, and that is refused.
    let page = lab.get("/keys", &mara.cookie).await.is(200);
    let csrf = page.hidden("csrf");
    let mut fresh = fields;
    fresh[0].1 = &csrf;
    lab.submit("/keys", &mara.cookie, &fresh).await.is(409);
    assert_eq!(lab.count(versions).await, 1);
}

#[tokio::test]
async fn a_saved_key_is_answered_with_a_way_on() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    lab.shared(&mara, "deploy", &[], &[mara.id]).await;
    let done = lab.add_key(&mara.cookie, "deploy/TOKEN", CANARY).await;
    let to = done.is(303).header("location").to_owned();
    let page = lab.get(&to, &mara.cookie).await.is(200);
    check_page("keys, saved", &page);
    assert!(page.body.contains("Key saved") && page.body.contains("deploy/TOKEN"));
    // The address alone proves nothing.
    let page = lab.get(&to.replace("TOKEN", "NEVER"), &mara.cookie).await;
    assert!(!page.body.contains("Key saved"));
}

#[tokio::test]
async fn a_link_says_nothing_before_the_sign_in() {
    let lab = Lab::new().await;
    let key = keypair();
    let asked = lab.ask_as(&key, "SECRETLABEL", Some("SECRETHOST"), None);
    let asked = asked.await.is(200).json();
    let page = lab.get(&link(&asked), "").await.is(200);
    check_page("connect, signed out", &page);
    for text in [
        "SECRETLABEL",
        "SECRETHOST",
        asked["user_code"].as_str().unwrap(),
    ] {
        assert!(!page.body.contains(text), "{text}");
    }
    assert!(page.body.contains("Your email<input"));
}

#[tokio::test]
async fn names_with_characters_nobody_sees_are_refused() {
    let lab = Lab::new().await;
    for c in [
        '\u{200b}', '\u{200e}', '\u{200f}', '\u{202e}', '\u{2028}', '\u{2029}', '\u{2060}',
        '\u{2066}', '\u{feff}', '\u{61c}', '\n',
    ] {
        let name = format!("Co{c}dex");
        lab.ask_as(&keypair(), &name, None, None).await.is(400);
        lab.ask_as(&keypair(), "Codex", Some(&name), None)
            .await
            .is(400);
    }
    lab.ask_as(&keypair(), "Müller's Büro 日本 👩‍💻", Some("büro-1"), None)
        .await
        .is(200);
}

/// What a page asks about stands there with every sign that nobody sees spelled out.
#[tokio::test]
async fn a_page_spells_out_what_nobody_sees() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let agent = lab.on(&mara, "Codex", "studio").await;
    let id = Id::new_v4();
    let ask = json!({ "id": id, "to": mara.id, "question": "Go\u{200b}od\u{202e}?\u{61c} \u{645}\u{6cc}\u{200c}\u{62e} 👩\u{200d}💻",
        "options": ["y\u{2060}es", "one\u{2028}two"], "deadline": Utc::now() + TimeDelta::hours(1) });
    agent
        .op(&lab, "request.ask", ask, "ask-unseen-000001")
        .await
        .is(200);
    let path = format!("/approve/{id}");
    let page = lab.get(&path, &mara.cookie).await.is(200);
    let seen = "Go\\u{200b}od\\u{202e}?\\u{61c} \u{645}\u{6cc}\u{200c}\u{62e} 👩\u{200d}💻";
    assert!(page.body.contains(seen), "{}", page.body);
    // The names on a card and in the list as well.
    lab.exec_with(
        "UPDATE actors SET name='Co\u{202e}dex' WHERE workspace_id=$1 AND id=$2",
        agent.id("actor_id"),
    )
    .await;
    for path in [path.as_str(), "/"] {
        let page = lab.get(path, &mara.cookie).await.is(200);
        assert!(
            page.body.contains("Co\\u{202e}dex"),
            "{path}: {}",
            page.body
        );
        assert!(!page.body.contains('\u{202e}'), "{path}");
    }
}

/// One table of characters, the same for the pages and the app: on every kind of card, in every text,
/// a sign that nobody sees is spelled out, and one that deceives is not agreed to.
#[tokio::test]
async fn nobody_agrees_to_what_cannot_be_seen() {
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let agent = lab.on(&mara, "Codex", "studio").await;
    let worker = lab.on(&mara, "Worker", "studio").await;
    let me = agent.id("actor_id");
    let issue = lab.put_issue(mara.id, 7, "Refunds", "workspace").await;
    let stand = json!({ "goal": "", "done": "Built", "next": "Ship", "where": "", "open": "" });
    sqlx::query("UPDATE issues SET stand=$2 WHERE id=$1")
        .bind(issue)
        .bind(stand)
        .execute(&lab.pool)
        .await
        .unwrap();
    let deadline = Utc::now() + TimeDelta::hours(1);
    let (ask, handoff, page) = (Id::new_v4(), Id::new_v4(), Id::new_v4());
    let input = json!({ "id": ask, "to": mara.id, "issue": issue, "question": "Ship it?",
        "options": ["Yes", "No"], "fallback": "I wait", "deadline": deadline });
    agent
        .op(&lab, "request.ask", input, "signs-ask-000000001")
        .await
        .is(200);
    let input = json!({ "id": handoff, "target": worker.text("actor_id"), "domain": "deploy",
        "need": "Deploy", "reason": "It is ready", "success": "It runs", "form": "text",
        "deadline": deadline });
    agent
        .op(&lab, "request.handoff", input, "signs-hand-000000001")
        .await
        .is(200);
    let input = json!({ "id": handoff, "expected": "1" });
    worker
        .op(&lab, "request.claim", input, "signs-claim-000000001")
        .await
        .is(200);
    let slug = lab.shared(&mara, "front", &[me], &[mara.id]).await;
    lab.named(slug, &["ALPHA".into()]).await;
    let keys = wants(&lab, &agent, &["front/ALPHA".into()]).await;
    let made = async |kind: &str, body: Value| -> Id {
        sqlx::query_scalar(
            "INSERT INTO requests(workspace_id,kind,requester_id,target_id,state,parent_id,body)
             VALUES($1,$2,$3,$4,'pending',$5,$6) RETURNING id",
        )
        .bind(lab.ws)
        .bind(kind)
        .bind(me)
        .bind(mara.id)
        .bind(ask)
        .bind(body)
        .fetch_one(&lab.pool)
        .await
        .unwrap()
    };
    let body = json!({ "type": "takeover", "instruction": "Sign in", "where": "At the bank" });
    let takeover = made("takeover", body).await;
    let body = json!({ "type": "approval",
        "changes": [{ "field": "Price", "before": "1", "after": "2" }] });
    let approval = made("approval", body).await;
    let input = json!({ "id": page, "expected": "0", "slug": "refunds", "title": "Refunds",
        "markdown": "Ask first.", "purpose": "procedure", "scope": "workspace",
        "evidence": { "note": "Seen", "source_ref": format!("actor:{}", mara.id) } });
    let card = agent
        .op(&lab, "page.save", input, "signs-page-000000001")
        .await
        .is(202)
        .json();
    let proposal: Id = card["data"]["id"].as_str().unwrap().parse().unwrap();
    let keys: Id = keys.strip_prefix("/approve/").unwrap().parse().unwrap();

    let request = |path: &str| {
        format!(
            "UPDATE requests SET body=jsonb_set(body,'{{{path}}}',to_jsonb($2::text)) WHERE id=$1"
        )
    };
    let proposed = |path: &str| {
        format!(
            "UPDATE proposals SET frozen_input=jsonb_set(frozen_input,'{{{path}}}',to_jsonb($2::text)) WHERE id=$1"
        )
    };
    let stands = |path: &str| {
        format!(
            "UPDATE issues SET stand=jsonb_set(stand,'{{{path}}}',to_jsonb($2::text)) WHERE id=$1"
        )
    };
    // The card, the row with the text, how the text gets there, what stood there, and what agrees.
    let cases = [
        (ask, ask, request("question"), "Ship it?", "option:1"),
        (ask, ask, request("options,1"), "No", "option:1"),
        (ask, ask, request("fallback"), "I wait", "option:1"),
        (ask, issue, stands("done"), "Built", "option:1"),
        (ask, issue, stands("next"), "Ship", "option:1"),
        (handoff, handoff, request("need"), "Deploy", "without_key"),
        (handoff, handoff, request("reason"), "Ready", "without_key"),
        (handoff, handoff, request("success"), "Runs", "without_key"),
        (
            takeover,
            takeover,
            request("instruction"),
            "Sign in",
            "approve",
        ),
        (
            takeover,
            takeover,
            request("where"),
            "At the bank",
            "approve",
        ),
        (
            approval,
            approval,
            request("changes,0,after"),
            "2",
            "approve",
        ),
        (
            keys,
            keys,
            "UPDATE key_batches SET reason=$2 WHERE id=$1".into(),
            "To deploy",
            "approve",
        ),
        (
            proposal,
            proposal,
            proposed("markdown"),
            "Ask first.",
            "approve",
        ),
        (proposal, proposal, proposed("title"), "Refunds", "approve"),
    ];
    let table: Value =
        serde_json::from_str(include_str!("../../../zack-proto/tests/signs.json")).unwrap();
    let why = zack_proto::card::HIDDEN;
    for (card, row, set, was, action) in &cases {
        let path = format!("/approve/{card}");
        let put = async |text: &str| {
            let done = sqlx::query(set).bind(row).bind(text).execute(&lab.pool);
            assert_eq!(done.await.unwrap().rows_affected(), 1, "{set}");
            lab.get(&path, &mara.cookie).await.is(200)
        };
        for (sort, never) in [("plain", false), ("marked", false), ("deceiving", true)] {
            for text in table[sort].as_array().unwrap() {
                let text = text.as_str().unwrap();
                let what = format!("{set} {text:?}");
                let page = put(text).await;
                let agrees = page.body.contains(&format!("value=\"{action}\""));
                assert_eq!(agrees, !never, "{what}: {}", page.body);
                assert_eq!(page.body.contains(why), never, "{what}");
                // A change shows even the ends of lines.
                let marked = page.body.contains("\\u{");
                assert!(marked || sort == "plain", "{what}");
                if never {
                    let refused = press(&lab, &path, &mara.cookie, &page, action).await;
                    assert!(refused.is(413).body.contains(why), "{what}");
                }
            }
        }
        put(was).await;
    }
    // With clean words each of them is decided. The other two were not asked for in the usual way.
    for (card, action) in [
        (ask, "option:1"),
        (handoff, "without_key"),
        (keys, "approve"),
        (proposal, "approve"),
    ] {
        let path = format!("/approve/{card}");
        let page = lab.get(&path, &mara.cookie).await.is(200);
        press(&lab, &path, &mara.cookie, &page, action)
            .await
            .is(303);
    }
}

/// Hands the only connection of this pool to the request that waits for it, and takes it back
/// when that request gives it up. So the request gets on by one step.
async fn one_step(
    pool: &PgPool,
    held: sqlx::pool::PoolConnection<sqlx::Postgres>,
) -> sqlx::pool::PoolConnection<sqlx::Postgres> {
    // The pool serves whoever came first. The request came first, then this.
    let settle = || tokio::time::sleep(Duration::from_millis(30));
    settle().await;
    let next = tokio::spawn(pool.acquire());
    settle().await;
    drop(held);
    next.await.unwrap().unwrap()
}

#[tokio::test]
async fn a_second_tap_never_denies_what_the_first_one_decided() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let agent = lab.connect(&cookie, "Codex", "zack-cli").await;
    // The second tap goes through a server with one connection, which this test holds.
    let options: PgConnectOptions = std::env::var("DATABASE_URL").unwrap().parse().unwrap();
    let narrow = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(options.options([("role", "zack_runtime")]))
        .await
        .unwrap();
    let mut core = Core::new(narrow.clone(), Some(root()));
    core.public_origin = ORIGIN.into();
    core.dev_mode = true;
    let slow = Arc::new(lab.restarted(core, ServerConfig::default()));

    // The first tap comes through completely in every gap between two steps of the second.
    for gap in 0.. {
        assert!(gap < 40, "the second tap never came to its decision");
        let id = Id::new_v4();
        let ask = json!({ "id": id, "to": owner, "question": "Ship it?", "options": ["Yes", "Wait"],
            "recommended": "Wait", "fallback": "I wait", "deadline": Utc::now() + TimeDelta::hours(1) });
        agent
            .op(&lab, "request.ask", ask, &format!("two-taps-{gap:08}"))
            .await
            .is(200);
        let path = format!("/approve/{id}");
        let page = lab.get(&path, &cookie).await.is(200);
        let (csrf, rev) = (page.hidden("csrf"), page.hidden("rev"));
        let mut held = narrow.acquire().await.unwrap();
        let second = tokio::spawn({
            let (slow, path, cookie) = (slow.clone(), path.clone(), cookie.clone());
            let (csrf, rev) = (csrf.clone(), rev.clone());
            async move {
                let yes = [
                    ("csrf", &csrf[..]),
                    ("rev", &rev[..]),
                    ("action", "option:0"),
                ];
                slow.submit(&path, &cookie, &yes).await
            }
        });
        for _ in 0..gap {
            held = one_step(&narrow, held).await;
        }
        let yes = [
            ("csrf", &csrf[..]),
            ("rev", &rev[..]),
            ("action", "option:0"),
        ];
        lab.submit(&path, &cookie, &yes).await.is(303);
        let outcome = "SELECT coalesce(outcome->>'text','') FROM requests WHERE id=$1";
        let said = async || -> String {
            let said = sqlx::query_scalar(outcome).bind(id);
            said.fetch_one(&lab.pool).await.unwrap()
        };
        let first_decided = said().await == "Yes";
        drop(held);
        let second = second.await.unwrap();
        assert_eq!(second.status, 303, "gap {gap}: {}", second.body);
        assert_eq!(second.header("location"), path);
        assert_eq!(said().await, "Yes");
        if !first_decided {
            // Here the second tap had spent the form, so it was the one that decided.
            assert!(gap > 3, "it reads the session, the card and the form first");
            break;
        }
    }
}

/// Every form that works once is remembered by the text of its token. The same bytes in another
/// spelling are no second form.
#[tokio::test]
async fn a_form_token_counts_in_one_spelling_only() {
    fn respelled(token: &str) -> Vec<String> {
        let other = token.replace('-', "+").replace('_', "/");
        let all = [format!("{token}="), format!("{token}=="), other];
        all.into_iter().filter(|text| text != token).collect()
    }
    let lab = Lab::new().await;
    let mara = Person::new(&lab, "mara", "owner").await;
    let press = async |path: &str, cookie: &str, page: &Res, fields: &[(&str, &str)], good: u16| {
        let csrf = page.hidden("csrf");
        let send = async |token: &str| {
            let mut all = vec![("csrf", token)];
            all.extend_from_slice(fields);
            lab.submit(path, cookie, &all).await
        };
        send(&csrf).await.is(good);
        for token in respelled(&csrf) {
            send(&token).await.is(403);
        }
    };

    // A decision.
    let agent = lab.connect(&mara.cookie, "Codex", "zack-cli").await;
    let id = Id::new_v4();
    let ask = json!({ "id": id, "to": mara.id, "question": "Ship it?", "options": ["Yes", "Wait"],
        "recommended": "Wait", "fallback": "I wait", "deadline": Utc::now() + TimeDelta::hours(1) });
    agent
        .op(&lab, "request.ask", ask, "one-spelling-0001")
        .await
        .is(200);
    let path = format!("/approve/{id}");
    let page = lab.get(&path, &mara.cookie).await.is(200);
    let rev = page.hidden("rev");
    let yes = [("rev", &rev[..]), ("action", "option:0")];
    press(&path, &mara.cookie, &page, &yes, 303).await;
    let spent = "SELECT count(*) FROM auth_challenges WHERE workspace_id=$1 AND kind='csrf'";
    assert_eq!(lab.count(spent).await, 1);

    // A collection.
    let page = lab.get("/keys/collections", &mara.cookie).await.is(200);
    let (new, shown) = (page.hidden("id"), page.hidden("shown"));
    let approver = format!("ok:{}", mara.id);
    let fields = [
        ("id", &new[..]),
        ("rev", "0"),
        ("shown", &shown),
        ("name", "Deploy"),
        ("purpose", ""),
        (&approver, "1"),
    ];
    press("/keys/collections", &mara.cookie, &page, &fields, 303).await;
    let made = "SELECT count(*) FROM key_collections WHERE workspace_id=$1";
    assert_eq!(lab.count(made).await, 1);

    // A key.
    let page = lab.get("/keys", &mara.cookie).await.is(200);
    let fields = [
        ("collection", "deploy"),
        ("name", "TOKEN"),
        ("value", CANARY),
        ("action", "save"),
    ];
    press("/keys", &mara.cookie, &page, &fields, 303).await;
    let versions = "SELECT count(*) FROM secret_versions WHERE workspace_id=$1";
    assert_eq!(lab.count(versions).await, 1);

    // A sign-in mail.
    let (_, email) = lab.human("noor", "member").await;
    let page = lab.get("/", "").await.is(200);
    let codes = "SELECT count(*) FROM auth_challenges WHERE workspace_id=$1 AND kind='otp'";
    let before = lab.count(codes).await;
    let fields = [("action", "email"), ("email", &email[..])];
    press("/", &page.cookie(), &page, &fields, 200).await;
    assert_eq!(lab.count(codes).await, before + 1);
}
