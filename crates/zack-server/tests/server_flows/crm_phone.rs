//! The customers on the phone: what a salesperson does between two visits, and what nobody else may.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

/// The team of one salesperson, with a firm, a person there and its stage.
struct Round {
    lab: Lab,
    mara: Id,
    email: String,
    cookie: String,
    company: Id,
    anna: Id,
    deal: Id,
}

/// One write of the signed-in person, as the app would send it.
async fn put(lab: &Lab, cookie: &str, op: &str, input: Value) -> Value {
    lab.browser_op(cookie, op, &input).await.is(200).json()["data"].clone()
}
async fn read(lab: &Lab, cookie: &str, op: &str, input: Value) -> Value {
    lab.browser_op(cookie, op, &input).await.is(200).json()["data"].clone()
}
/// The words of a page, without its styles and tags.
fn words_of(body: &str) -> String {
    let body = body.split("<body").nth(1).unwrap_or(body);
    let mut out = String::new();
    let mut inside = false;
    for c in body.chars() {
        match c {
            '<' => inside = true,
            '>' => {
                inside = false;
                out.push(' ');
            }
            c if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

#[tokio::test]
async fn a_fact_from_a_call_links_to_the_customer_even_when_only_the_deal_was_named() {
    let round = Round::new().await;
    let lab = &round.lab;
    let page = lab
        .put_page(round.mara, "hours", "Hours", "workspace", "Monday")
        .await;
    let call = Id::new_v4();
    let input = json!({"id":call,"expected":"0","about":{"deals":[round.deal]},
        "kind":"call","text":"Open Monday"});
    put(lab, &round.cookie, "note.save", input).await;
    let input = json!({"id":Id::new_v4(),"page":page,"kind":"decision","text":"Visit Monday",
        "source_ref":format!("contact_note:{call}"),"source":"Our call","quote":"Open Monday","valid_from":Utc::now()});
    put(lab, &round.cookie, "fact.record", input).await;
    let html = lab
        .get(&format!("/wiki/{page}"), &round.cookie)
        .await
        .is(200)
        .body;
    assert!(
        html.contains(&format!("href=\"{}\">Our call</a>", round.firm())),
        "{html}"
    );
    assert!(html.contains("Open Monday"));
    lab.exec("INSERT INTO workspace_parts(workspace_id,id,off) VALUES($1,$1,ARRAY['contacts'])")
        .await;
    let html = lab
        .get(&format!("/wiki/{page}"), &round.cookie)
        .await
        .is(200)
        .body;
    assert!(!html.contains(&round.firm()));
}

impl Round {
    async fn new() -> Self {
        let lab = Lab::new().await;
        let (mara, email) = lab.human("mara", "owner").await;
        let cookie = lab.sign_in(&email).await;
        let (company, anna, deal) = (Id::new_v4(), Id::new_v4(), Id::new_v4());
        put(
            &lab,
            &cookie,
            "company.save",
            json!({"id":company,"expected":"0","name":"Nordwind Optik",
                   "phone":"+49 431 55 20","domain":"nordwind.example"}),
        )
        .await;
        put(
            &lab,
            &cookie,
            "contact.save",
            json!({"id":anna,"expected":"0","name":"Anna Berger","role":"Owner",
                   "email":"anna@nordwind.example","phone":"+49 (170) 123-45 67",
                   "companies":[company],"owner":mara}),
        )
        .await;
        put(
            &lab,
            &cookie,
            "deal.save",
            json!({"id":deal,"expected":"0","name":"New till for two shops",
                   "companies":[company],"contacts":[anna],"owner":mara}),
        )
        .await;
        Self {
            lab,
            mara,
            email,
            cookie,
            company,
            anna,
            deal,
        }
    }
    async fn page(&self, path: &str) -> Res {
        let page = self.lab.get(path, &self.cookie).await.is(200);
        check_page(path, &page);
        page
    }
    fn firm(&self) -> String {
        format!("/crm/company/{}", self.company)
    }
    /// Fills in a form of a page as it came.
    async fn press(&self, path: &str, fields: &[(&str, &str)]) -> Res {
        let csrf = self.page(path).await.hidden("csrf");
        let mut all = vec![("csrf", csrf.as_str())];
        all.extend_from_slice(fields);
        self.lab.submit(path, &self.cookie, &all).await
    }
    async fn notes(&self) -> Vec<Value> {
        let input = json!({"company":self.company});
        let found = read(&self.lab, &self.cookie, "note.list", input).await;
        found["items"].as_array().unwrap().clone()
    }
    async fn issues(&self) -> Vec<Value> {
        let found = read(&self.lab, &self.cookie, "issue.list", json!({})).await;
        found["items"].as_array().unwrap().clone()
    }
    async fn deals(&self) -> Vec<Value> {
        let found = read(&self.lab, &self.cookie, "deal.list", json!({})).await;
        found["items"].as_array().unwrap().clone()
    }
    async fn stage(&self, name: &str) -> String {
        let setup = read(&self.lab, &self.cookie, "crm.setup", json!({"of":"deal"})).await;
        let stages = setup["pipelines"][0]["stages"].as_array().unwrap();
        let found = stages.iter().find(|s| s["name"] == name).unwrap();
        found["id"].as_str().unwrap().to_owned()
    }
    async fn writes(&self) -> i64 {
        self.lab
            .count(
                "SELECT count(*) FROM audit_events WHERE workspace_id=$1 AND op IN
                 ('note.save','issue.create','deal.save')",
            )
            .await
    }
    async fn today(&self, ahead: i64) -> String {
        sqlx::query_scalar("SELECT ((now() AT TIME ZONE 'UTC')::date+$1::int)::text")
            .bind(ahead)
            .fetch_one(&self.lab.pool)
            .await
            .unwrap()
    }
}

/// What comes next is in the project of the customer, as when somebody writes it in the window.
#[tokio::test]
async fn a_step_is_in_the_project_of_the_customer() {
    let round = Round::new().await;
    let project = Id::new_v4();
    let new = json!({"id":project,"expected":"0","slug":"shops","name":"Shops","tier":"firma","health":"unknown","archived":false});
    put(&round.lab, &round.cookie, "project.save", new).await;
    let deal = json!({"id":round.deal,"expected":"1","project":project});
    put(&round.lab, &round.cookie, "deal.save", deal).await;
    let step = [("action", "step"), ("step", "Bring the samples")];
    round.press(&round.firm(), &step).await.is(303);
    let call = [
        ("action", "log"),
        ("kind", "call"),
        ("text", "Budget is fine."),
        ("then", "send the offer tomorrow"),
    ];
    round.press(&round.firm(), &call).await.is(303);
    let issues = round.issues().await;
    assert_eq!(issues.len(), 2);
    for issue in issues {
        assert_eq!(issue["project"], json!(project), "{issue}");
    }
}

#[tokio::test]
async fn one_line_leads_to_one_list_by_stage() {
    let round = Round::new().await;
    let start = round.lab.get("/", &round.cookie).await.is(200).body;
    assert!(start.contains("<a href=\"/crm\">Customers</a>"), "{start}");
    let list = round.page("/crm").await.body;
    assert!(list.contains("<h2>Lead <span>1</span></h2>"), "{list}");
    let row = format!("href=\"{}\"", round.firm());
    assert!(list.contains(&row));
    assert!(list.contains("<b>Nordwind Optik</b> <span>Anna Berger</span>"));
    assert!(list.contains("No next step"));
    // The deal has no name on the screen, and no record has its kind on it.
    let said = words_of(&list);
    for word in ["New till", "Contact", "Company", "Deal"] {
        assert!(!said.contains(word), "{word}");
    }
    // A second open one of the same firm is a second row, which its name tells apart.
    put(
        &round.lab,
        &round.cookie,
        "deal.save",
        json!({"id":Id::new_v4(),"expected":"0","name":"Second shop","companies":[round.company]}),
    )
    .await;
    let list = round.page("/crm").await.body;
    assert_eq!(list.matches(&row).count(), 2);
    assert!(list.contains("<b>Nordwind Optik</b> <span>Second shop</span>"));
    // With two, each stage menu on the page says which it moves. One alone says no name.
    let page = round.page(&round.firm()).await.body;
    assert!(
        page.contains("Lead · New till for two shops</summary>"),
        "{page}"
    );
    assert!(page.contains("Lead · Second shop</summary>"), "{page}");

    // Found by the firm, by the person and by what the deal is called, once, with its stage.
    for q in ["nordwind", "berger", "two+shops"] {
        let body = round.page(&format!("/crm?q={q}")).await.body;
        assert_eq!(body.matches(&row).count(), 1, "{q}: {body}");
        assert!(body.contains("<em>Lead</em>"), "{q}");
    }
    assert!(
        round
            .page("/crm?q=zebra")
            .await
            .body
            .contains("Nothing found")
    );
    // Markup that somebody typed stays text.
    let odd = round.page("/crm?q=%22%3E%3Cscript%3E").await.body;
    assert!(odd.contains("&quot;&gt;&lt;script&gt;"));
}

#[tokio::test]
async fn won_lost_and_without_a_stage_are_folded_and_found() {
    let round = Round::new().await;
    let lab = &round.lab;
    let (bare, alone) = (Id::new_v4(), Id::new_v4());
    let input = json!({"id":bare,"expected":"0","name":"Quiet Harbour"});
    put(lab, &round.cookie, "company.save", input).await;
    let input = json!({"id":alone,"expected":"0","name":"Jonas Alone","phone":"+49 171 000"});
    put(lab, &round.cookie, "contact.save", input).await;
    let list = round.page("/crm").await.body;
    assert!(!list.contains("Quiet Harbour") && !list.contains("Jonas Alone"));
    assert!(list.contains("href=\"/crm?rest=all\">Won, lost, without a stage</a>"));
    let rest = round.page("/crm?rest=all").await.body;
    assert!(rest.contains("No stage"));
    assert!(rest.contains(&format!("href=\"/crm/company/{bare}\"")));
    assert!(rest.contains(&format!("href=\"/crm/contact/{alone}\"")));
    assert!(!rest.contains("Nordwind"));
    assert!(
        round
            .page("/crm?q=quiet")
            .await
            .body
            .contains("<em>No stage</em>")
    );

    // A person without a firm is a customer, and the first tap on a stage gives them one.
    let path = format!("/crm/contact/{alone}");
    let page = round.page(&path).await.body;
    assert!(page.contains("href=\"tel:+49171000\"") && page.contains("No stage"));
    let offer = round.stage("Offer").await;
    let fields = [("stage", offer.as_str()), ("deal", ""), ("rev", "")];
    round.press(&path, &fields).await.is(303);
    let list = round.page("/crm").await.body;
    assert!(list.contains("<h2>Offer <span>1</span></h2>"), "{list}");
    assert!(list.contains("<b>Jonas Alone</b>"));

    // One tap moves the firm on; once won it leaves the list and is under the fold.
    let won = round.stage("Won").await;
    let deal = round.deal.to_string();
    let rev = round
        .deals()
        .await
        .iter()
        .find(|d| d["id"] == json!(round.deal))
        .unwrap()["rev"]
        .as_str()
        .unwrap()
        .to_owned();
    let fields = [("stage", won.as_str()), ("deal", &deal), ("rev", &rev)];
    round.press(&round.firm(), &fields).await.is(303);
    assert!(!round.page("/crm").await.body.contains("Nordwind"));
    let rest = round.page("/crm?rest=all").await.body;
    assert!(rest.contains("<h2>Won <span>1</span></h2>") && rest.contains("Nordwind"));
    // The history says who moved it where.
    let page = round.page(&round.firm()).await.body;
    assert!(page.contains("Lead → Won · mara · Today"), "{page}");
    // A page that was open before it was moved moves nothing.
    let lost = round.stage("Lost").await;
    let fields = [("stage", lost.as_str()), ("deal", &deal), ("rev", &rev)];
    let page = round.press(&round.firm(), &fields).await.is(409);
    assert!(page.body.contains("Nothing was saved"), "{}", page.body);
}

#[tokio::test]
async fn one_page_holds_the_customer() {
    let round = Round::new().await;
    let page = round.page(&round.firm()).await.body;
    let order = [
        "<h1>Nordwind Optik</h1>",
        "Lead</summary>",
        "class=\"charge\">Assignee: mara<",
        "<h2>Next steps</h2>",
        "<h2>People</h2>",
        "<h2>History</h2>",
        "<textarea",
        "Then …",
    ];
    let at: Vec<usize> = order
        .iter()
        .map(|part| page.find(part).unwrap_or_else(|| panic!("{part}\n{page}")))
        .collect();
    assert!(at.is_sorted(), "{at:?}");
    assert!(page.contains("href=\"tel:+491701234567\""));
    assert!(page.contains("href=\"mailto:anna@nordwind.example\""));
    assert!(page.contains("href=\"tel:+494315520\""));
    let said = words_of(&page);
    for word in ["Contact", "Company", "Deal"] {
        assert!(!said.contains(word), "{word}");
    }
    // Who belongs to a firm has no page of their own.
    let person = round
        .lab
        .get(&format!("/crm/contact/{}", round.anna), &round.cookie)
        .await
        .is(303);
    assert_eq!(person.header("location"), round.firm());
}

/// What names another firm stays there, also when it is about somebody who works here now.
#[tokio::test]
async fn a_page_shows_nothing_of_the_firm_before() {
    let round = Round::new().await;
    let before = Id::new_v4();
    let firm = json!({"id":before,"expected":"0","name":"Sundial"});
    put(&round.lab, &round.cookie, "company.save", firm).await;
    for (title, firms) in [("Old step", json!([before])), ("New step", json!([]))] {
        let about = json!({"contacts":[round.anna],"companies":firms,"deals":[]});
        let fields = json!({"title":title,"assignee":round.mara,"about":about});
        let issue = json!({"id":Id::new_v4(),"mode":"commit","fields":fields});
        put(&round.lab, &round.cookie, "issue.create", issue).await;
        let note = json!({"id":Id::new_v4(),"expected":"0","about":about,"kind":"call",
                          "text":format!("{title} was said")});
        put(&round.lab, &round.cookie, "note.save", note).await;
    }
    let here = round.page(&round.firm()).await.body;
    let there = round.page(&format!("/crm/company/{before}")).await.body;
    for (page, has, not) in [
        (&here, "New step", "Old step"),
        (&there, "Old step", "New step"),
    ] {
        assert_eq!(page.matches(has).count(), 2, "{has}: {page}");
        assert!(!page.contains(not), "{not}: {page}");
    }
}

#[tokio::test]
async fn what_was_said_and_what_comes_next_are_one_box() {
    let round = Round::new().await;
    let path = round.firm();
    let csrf = round.page(&path).await.hidden("csrf");
    let fields = [
        ("csrf", csrf.as_str()),
        ("action", "log"),
        ("kind", "call"),
        ("text", "Wants the offer for two tills.\r\nBudget is fine."),
        ("then", "send the offer tomorrow"),
    ];
    let done = round
        .lab
        .submit(&path, &round.cookie, &fields)
        .await
        .is(303);
    assert_eq!(done.header("location"), format!("{path}?ok=saved"));
    let notes = round.notes().await;
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0]["kind"], "call");
    assert_eq!(notes[0]["outcome"], "connected");
    assert_eq!(notes[0]["direction"], "out");
    assert_eq!(
        notes[0]["text"],
        "Wants the offer for two tills.\nBudget is fine."
    );
    let tasks = round.issues().await;
    assert_eq!(tasks.len(), 1);
    let task = &tasks[0];
    assert_eq!(task["title"], "Send the offer");
    assert_eq!(task["due_on"], round.today(1).await);
    assert_eq!(task["assignee"], json!(round.mara));
    assert_eq!(task["about"]["companies"], json!([round.company]));
    assert_eq!(task["about"]["deals"], json!([round.deal]));
    // The same form again is the same write.
    round
        .lab
        .submit(&path, &round.cookie, &fields)
        .await
        .is(303);
    assert_eq!(
        (round.notes().await.len(), round.issues().await.len()),
        (1, 1)
    );

    // A call nobody took needs no word.
    let fields = [("action", "log"), ("kind", "missed")];
    round.press(&path, &fields).await.is(303);
    let notes = round.notes().await;
    assert_eq!(notes[0]["outcome"], "no_answer");
    // One line under the next steps adds one, with or without a day.
    let fields = [("action", "step"), ("step", "Bring the samples")];
    round.press(&path, &fields).await.is(303);
    assert_eq!(round.issues().await.len(), 2);

    let page = round.page(&format!("{path}?ok=saved")).await.body;
    assert!(page.contains("Saved."));
    assert!(page.contains("Budget is fine.") && page.contains("<small>No answer · mara · Today"));
    assert!(page.contains("Send the offer") && page.contains("Bring the samples"));
    // The list shows the one with the day, and that there is one more.
    let list = round.page("/crm").await.body;
    assert!(
        list.contains(
            "<i>Send the offer</i><span class=\"day\">+1</span><span class=\"day\">Tomorrow</span>"
        ),
        "{list}"
    );

    // What comes next is an ordinary issue: its page and its rows carry the customer's name.
    let id = task["id"].as_str().unwrap();
    let issue = round.page(&format!("/issues/{id}")).await.body;
    let link = format!("<a class=\"cust\" href=\"{path}\">Nordwind Optik</a>");
    assert!(
        issue.contains("<dt>Customer</dt>") && issue.contains(&link),
        "{issue}"
    );
    for rows in ["/find?show=mine", "/find?show=triage", "/find?q=offer"] {
        let page = round.page(rows).await;
        assert!(page.body.contains(&link), "{rows}: {}", page.body);
        // Every style of the page, also the one that came with the name, is one the policy allows.
        let policy = page.header("content-security-policy");
        for style in page.body.split("<style>").skip(1) {
            let style = style.split("</style>").next().unwrap();
            let hash = STANDARD.encode(keys::sha256(style.as_bytes()));
            assert!(
                policy.contains(&format!("'sha256-{hash}'")),
                "{rows}: {style}"
            );
        }
    }

    // Nothing said and nothing planned writes nothing, and says so with the form again.
    let before = round.writes().await;
    let page = round.press(&path, &[("action", "log")]).await.is(400);
    assert!(page.body.contains("Write what happened"));
    let page = round.press(&path, &[("action", "step")]).await.is(400);
    assert!(page.body.contains("Write what happened"));
    let long = "x".repeat(4001);
    let page = round
        .press(&path, &[("action", "log"), ("text", &long)])
        .await
        .is(413);
    assert!(page.body.contains(&long), "what was typed comes back");
    assert_eq!(round.writes().await, before);
}

#[tokio::test]
async fn somebody_elses_private_customer_is_nowhere() {
    let round = Round::new().await;
    let lab = &round.lab;
    let (_, email) = lab.human("noor", "member").await;
    let theirs = lab.sign_in(&email).await;
    let secret = Id::new_v4();
    put(
        lab,
        &theirs,
        "contact.save",
        json!({"id":secret,"expected":"0","name":"NOORSECRET Person","phone":"+49 1111",
               "scope":"private"}),
    )
    .await;
    let path = format!("/crm/contact/{secret}");
    lab.get(&path, &round.cookie).await.is(404);
    for list in ["/crm", "/crm?q=NOORSECRET", "/crm?rest=all"] {
        let body = lab.get(list, &round.cookie).await.is(200).body;
        assert!(!body.contains("NOORSECRET Person"), "{list}");
    }
    // A form with a token of another page, sent to the hidden record.
    let csrf = round.page(&round.firm()).await.hidden("csrf");
    let fields = [("csrf", csrf.as_str()), ("action", "log"), ("text", "mine")];
    lab.submit(&path, &round.cookie, &fields).await.is(404);
    let theirs_page = lab.get(&path, &theirs).await.is(200);
    assert!(theirs_page.body.contains("NOORSECRET Person"));
    // What the owner writes about it stays with them.
    let csrf = theirs_page.hidden("csrf");
    let fields = [
        ("csrf", csrf.as_str()),
        ("action", "log"),
        ("kind", "call"),
        ("text", "NOORSECRET words"),
        ("then", "NOORSECRET step"),
    ];
    lab.submit(&path, &theirs, &fields).await.is(303);
    for list in ["/crm", "/find", "/find?q=NOORSECRET", "/", &round.firm()] {
        let body = lab.get(list, &round.cookie).await.is(200).body;
        let body = body.replace("value=\"NOORSECRET\"", "");
        assert!(!body.contains("NOORSECRET"), "{list}: {body}");
    }
    // Ids of something that was never there look the same.
    for path in [
        format!("/crm/contact/{}", Id::new_v4()),
        format!("/crm/company/{}", round.anna),
        "/crm/contact/nonsense".into(),
        format!("/crm/deal/{}", round.deal),
    ] {
        lab.get(&path, &round.cookie).await.is(404);
    }
}

#[tokio::test]
async fn switched_off_there_is_no_way_in() {
    let round = Round::new().await;
    let lab = &round.lab;
    let fields = [("action", "step"), ("step", "Visit")];
    round.press(&round.firm(), &fields).await.is(303);
    let csrf = round.page(&round.firm()).await.hidden("csrf");
    let issue = round.issues().await[0]["id"].as_str().unwrap().to_owned();
    lab.exec("INSERT INTO workspace_parts(workspace_id,id,off) VALUES($1,$1,ARRAY['contacts'])")
        .await;
    for path in [
        "/crm".to_owned(),
        "/crm?q=nordwind".to_owned(),
        round.firm(),
        format!("/crm/contact/{}", round.anna),
    ] {
        let page = lab.get(&path, &round.cookie).await.is(403);
        assert!(page.body.contains("Customers are switched off"), "{path}");
        assert!(!page.body.contains("Anna Berger") && !page.body.contains("Nordwind"));
    }
    let inbox = lab.get("/", &round.cookie).await.is(200).body;
    assert!(!inbox.contains("href=\"/crm\""));
    for path in [format!("/issues/{issue}"), "/find?show=mine".into()] {
        let body = round.page(&path).await.body;
        assert!(
            body.contains("Visit") && !body.contains("Nordwind"),
            "{path}"
        );
    }
    let before = round.writes().await;
    let fields = [("csrf", csrf.as_str()), ("action", "log"), ("text", "x")];
    lab.submit(&round.firm(), &round.cookie, &fields)
        .await
        .is(403);
    assert_eq!(round.writes().await, before);
}

#[tokio::test]
async fn a_forged_form_writes_nothing_and_a_lost_sign_in_loses_nothing() {
    let round = Round::new().await;
    let lab = &round.lab;
    let path = round.firm();
    let csrf = round.page(&path).await.hidden("csrf");
    let start = round.writes().await;
    let page = lab
        .submit(
            &path,
            &round.cookie,
            &[("csrf", "AAAA"), ("action", "log"), ("text", "Kept words")],
        )
        .await
        .is(403);
    assert!(page.body.contains("Kept words"));
    // From another site.
    let body = format!("csrf={csrf}&action=log&text=x");
    let request = Request::post(&path)
        .header(header::CONTENT_TYPE, FORM)
        .header(header::COOKIE, &round.cookie)
        .header(header::ORIGIN, "https://evil.example")
        .header("sec-fetch-site", "cross-site");
    lab.send(request.body(Body::from(body)).unwrap())
        .await
        .is(403);
    assert_eq!(round.writes().await, start);
    // Signed out while writing: the words wait behind the sign-in.
    let me = round.mara.to_string();
    let typed = [
        ("by", me.as_str()),
        ("kind", "note"),
        ("text", "Said on the road"),
    ];
    let mut all = vec![("csrf", csrf.as_str()), ("action", "log")];
    all.extend(typed);
    let door = lab.submit(&path, "", &all).await;
    assert!(door.body.contains("Said on the road"), "{}", door.body);
    let (pre, csrf) = (door.cookie(), door.hidden("csrf"));
    let mut mail = vec![
        ("csrf", csrf.as_str()),
        ("action", "email"),
        ("email", round.email.as_str()),
    ];
    mail.extend(typed);
    let code = lab.submit(&path, &pre, &mail).await.is(200);
    let magic = keys::b64(&keys::random::<32>());
    lab.plant(&json!(code.hidden("challenge")), &magic).await;
    let csrf = code.hidden("csrf");
    let mut press = vec![
        ("csrf", csrf.as_str()),
        ("action", "verify"),
        ("magic", &magic),
    ];
    press.extend(typed);
    let back = lab.submit(&path, &pre, &press).await.is(200);
    assert!(back.cookie().starts_with("zack_session="));
    assert!(back.body.contains("Said on the road"));
    assert_eq!(round.writes().await, start);
    // And somebody who is not signed in sees nothing of the customer.
    let door = lab.get(&path, "").await.is(200);
    assert!(!door.body.contains("Anna"));
}

/// The pages speak German to a German phone and keep far below their limit with much in them.
#[tokio::test]
async fn german_and_a_long_history_stay_within_a_page() {
    let round = Round::new().await;
    let lab = &round.lab;
    for n in 0..14 {
        put(
            lab,
            &round.cookie,
            "note.save",
            json!({"id":Id::new_v4(),"expected":"0","about":{"companies":[round.company]},
                   "kind":"note","text":format!("Entry {n} {}", "\"<&>".repeat(900))}),
        )
        .await;
    }
    let page = round.page(&round.firm()).await;
    assert!(page.body.contains("Show older") && page.body.contains("Entry 13"));
    let at = page.body.find("?before=").unwrap();
    let older = page.body[at..].split('#').next().unwrap().to_owned();
    let older = round.page(&format!("{}{older}", round.firm())).await;
    assert!(older.body.contains("Entry 0"), "{}", older.body.len());
    let german = async |path: String| {
        let request = Request::get(&path)
            .header(header::COOKIE, &round.cookie)
            .header(header::ACCEPT_LANGUAGE, "de-DE,de;q=0.9");
        let page = lab.send(request.body(Body::empty()).unwrap()).await.is(200);
        check_page(&path, &page);
        page.body
    };
    // A call somebody logged without words in English has no English word left over.
    put(
        lab,
        &round.cookie,
        "note.save",
        json!({"id":Id::new_v4(),"expected":"0","about":{"companies":[round.company]},
               "kind":"call","title":"Call"}),
    )
    .await;
    let body = german(round.firm()).await;
    assert!(!body.contains("<b>Call</b>"));
    for word in [
        "Kein nächster Schritt",
        "Nächste Schritte",
        "Personen",
        "Anrufen",
        "Verlauf",
        "Notiz",
        "Nicht erreicht",
        "Treffen",
        "Was ist passiert?",
        "Danach …",
    ] {
        assert!(body.contains(word), "{word}");
    }
    let said = words_of(&body);
    for word in ["Kontakt", "Firma", "Deal"] {
        assert!(!said.contains(word), "{word}");
    }
    let body = german("/crm".into()).await;
    for word in ["Kunden suchen", "Gewonnen, verloren, ohne Phase"] {
        assert!(body.contains(word), "{word}");
    }
}
