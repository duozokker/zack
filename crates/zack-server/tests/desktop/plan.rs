//! Projects, milestones and cycles changed in the window, against the real server.
use super::contacts::until;
use super::*;
use chrono::{Days, Local, NaiveDate};
use zack_app::state::plan::{Do, End, Part, Said, Sheet, Tier};
use zack_app::state::{Act, Overlay, Screen, State};
use zack_app::{sync, views};

type Window = rune::Runtime<State>;

async fn login(stack: &Stack) -> sync::Login {
    let (key, tokens) = stack.desktop().await;
    sync::Login {
        origin: stack.origin.clone(),
        token: text(&tokens["access_token"]).into(),
        key: Some(key),
        profile: None,
    }
}
async fn open(login: &sync::Login, home: &Temp) -> Window {
    let file = home.0.join("replica.sqlite3");
    let handle = sync::start(login.clone(), Some(file), || {}).unwrap();
    let mut ui = Window::new(
        State::live(handle),
        views::view,
        (1440., 900.),
        rune::Env::new(true, 1.),
    );
    until(&mut ui, "sign-in", async |s| !s.db.me.is_empty()).await;
    ui
}
fn plan(ui: &mut Window, act: Do) {
    ui.state.apply(Act::Plan(act));
}
/// Opens a form, types into it and presses Enter.
fn fill(ui: &mut Window, act: Do, text: &str) {
    plan(ui, act);
    ui.state.plan.text.text = text.into();
    let Some(Overlay::Plan(sheet)) = &ui.state.ov else {
        panic!("no form for {text}")
    };
    let said = ui.state.said(sheet);
    assert!(!matches!(said, Said::No(_)), "{text}: {said:?}");
    plan(ui, Do::Save);
}
async fn project(stack: &Stack, name: &str, tier: &str) -> Id {
    let id = Id::new_v4();
    let input = json!({"id": id, "expected": "0", "name": name, "slug": name, "tier": tier,
        "health": "unknown", "archived": false});
    stack.op("project.save", input).await;
    id
}
/// Until the database has exactly one row like this.
async fn stored(stack: &Stack, ui: &mut Window, what: &str, sql: &str) {
    let sql = format!("SELECT count(*) FROM {sql}");
    until(ui, what, async |_| stack.count(&sql).await == 1).await;
}

#[tokio::test]
async fn every_edit_of_a_project_is_kept() {
    let stack = Stack::new().await;
    let home = Temp::new();
    let mut ui = open(&login(&stack).await, &home).await;
    let today = Local::now().date_naive();
    let day = |n: u64| today + Days::new(n);

    // Made here, and changed twice before the server has answered once.
    ui.state.apply(Act::NewProject);
    ui.state.draft.title.text = "Bäckerei".into();
    ui.state.apply(Act::CreateProject);
    let id = ui.state.proj.clone().unwrap();
    assert_eq!(id, "baeckerei");
    plan(&mut ui, Do::Name(id.clone()));
    ui.state.plan.words.text = "Bakery".into();
    plan(&mut ui, Do::Goal(id.clone()));
    ui.state.plan.words.text = "Bread at seven.".into();
    ui.state.commit_inspector();
    fill(&mut ui, Do::Day(id.clone(), End::Start), "today");
    let target = day(30).to_string();
    fill(&mut ui, Do::Day(id.clone(), End::Target), &target);
    let all = format!(
        "projects WHERE workspace_id=$1 AND slug='baeckerei' AND name='Bakery' \
         AND goal='Bread at seven.' AND start_date='{today}' AND target_date='{target}' \
         AND lead_id IS NOT NULL AND tier='firma'"
    );
    stored(&stack, &mut ui, "all edits", &all).await;
    assert_eq!(ui.state.proj.as_deref(), Some("baeckerei"), "still open");

    // What can be set can be taken away.
    plan(&mut ui, Do::Lead(id.clone(), String::new()));
    plan(&mut ui, Do::Day(id.clone(), End::Target));
    plan(&mut ui, Do::NoDay);
    plan(&mut ui, Do::Goal(id.clone()));
    ui.state.plan.words.text.clear();
    ui.state.commit_inspector();
    let none = "projects WHERE workspace_id=$1 AND name='Bakery' AND goal IS NULL \
         AND lead_id IS NULL AND target_date IS NULL AND start_date IS NOT NULL";
    stored(&stack, &mut ui, "nothing left", none).await;
    ui.state.apply(Act::Undo { sure: true });
    let goal = "projects WHERE workspace_id=$1 AND goal='Bread at seven.' AND lead_id IS NULL";
    stored(&stack, &mut ui, "the goal again", goal).await;
}

#[tokio::test]
async fn milestones_and_cycles_reach_the_server() {
    let stack = Stack::new().await;
    let home = Temp::new();
    project(&stack, "shop", "produkt").await;
    let mut ui = open(&login(&stack).await, &home).await;
    let ready = async |s: &State| s.db.project("shop").is_some();
    until(&mut ui, "the project", ready).await;
    let today = Local::now().date_naive();
    let in_ten = today + Days::new(10);

    let new = format!("Beta {in_ten}");
    fill(&mut ui, Do::NewMilestone("shop".into()), &new);
    let m = ui.state.db.project("shop").unwrap().ms[0].id.clone();
    fill(
        &mut ui,
        Do::EditMilestone(m.clone(), Part::Name),
        "Public beta",
    );
    let sql =
        format!("milestones WHERE workspace_id=$1 AND name='Public beta' AND due_on='{in_ten}'");
    stored(&stack, &mut ui, "the milestone", &sql).await;
    plan(&mut ui, Do::EditMilestone(m.clone(), Part::Day));
    plan(&mut ui, Do::NoDay);
    let sql = "milestones WHERE workspace_id=$1 AND name='Public beta' AND due_on IS NULL";
    stored(&stack, &mut ui, "no day", sql).await;

    // The proposal as it is: two weeks for everybody, then the next two for the project.
    plan(&mut ui, Do::NewCycle(String::new()));
    let Some(Overlay::Plan(sheet)) = ui.state.ov.clone() else {
        panic!("no form")
    };
    let Said::Span(name, a, b) = ui.state.said(&sheet) else {
        panic!("no days")
    };
    assert_eq!((name.as_str(), b), ("Cycle 1", a + Days::new(13)));
    plan(&mut ui, Do::Save);
    let sql = format!(
        "cycles WHERE workspace_id=$1 AND project_id IS NULL AND name='Cycle 1' \
         AND start_date='{a}' AND end_date='{b}'"
    );
    stored(&stack, &mut ui, "the cycle", &sql).await;
    plan(&mut ui, Do::NewCycle("shop".into()));
    plan(&mut ui, Do::Own(false));
    let Some(Overlay::Plan(Sheet::NewCycle { own: false, .. })) = &ui.state.ov else {
        panic!("it belongs to the workspace now")
    };
    plan(&mut ui, Do::Own(true));
    plan(&mut ui, Do::Save);
    let sql = "cycles c JOIN projects p ON p.id=c.project_id \
         WHERE c.workspace_id=$1 AND p.slug='shop' AND c.name='Cycle 1'";
    stored(&stack, &mut ui, "the project's own", sql).await;

    let own = |s: &State| s.db.cycles.iter().find(|c| c.project == "shop").cloned();
    let c = own(&ui.state).unwrap().id;
    fill(&mut ui, Do::EditCycle(c.clone(), Part::Name), "Sprint");
    let (a, b) = (today - Days::new(3), today + Days::new(4));
    fill(&mut ui, Do::EditCycle(c, Part::Day), &format!("{a} to {b}"));
    let sql = format!(
        "cycles WHERE workspace_id=$1 AND name='Sprint' AND start_date='{a}' AND end_date='{b}' \
         AND project_id IS NOT NULL"
    );
    stored(&stack, &mut ui, "new days", &sql).await;
}

/// One names the project anew while the other writes its goal. Neither has seen the other's.
#[tokio::test]
async fn two_people_edit_one_project_at_once() {
    let stack = Stack::new().await;
    let homes = [Temp::new(), Temp::new()];
    project(&stack, "shop", "produkt").await;
    let mut a = open(&login(&stack).await, &homes[0]).await;
    let mut b = open(&login(&stack).await, &homes[1]).await;
    let here = async |s: &State| s.db.project("shop").is_some();
    until(&mut a, "the project", here).await;
    until(&mut b, "the project", here).await;

    plan(&mut a, Do::Name("shop".into()));
    a.state.plan.words.text = "Storefront".into();
    plan(&mut b, Do::Goal("shop".into()));
    b.state.plan.words.text = "Sell a chair.".into();
    a.state.commit_inspector();
    b.state.commit_inspector();
    let both = async |s: &State| {
        let p = s.db.project("shop").unwrap();
        p.name == "Storefront" && p.goal == "Sell a chair."
    };
    until(&mut a, "both in the first window", both).await;
    until(&mut b, "both in the second window", both).await;
    let sql = "projects WHERE workspace_id=$1 AND slug='shop' AND name='Storefront' \
         AND goal='Sell a chair.'";
    stored(&stack, &mut a, "both on the server", sql).await;
}

/// Somebody else renames the project while its name is being typed here. Theirs is not lost without a
/// word. What they change next to the typed field is nothing to ask about.
#[tokio::test]
async fn a_name_that_changed_while_typing_is_asked_about() {
    let stack = Stack::new().await;
    let home = Temp::new();
    let shop = project(&stack, "shop", "produkt").await;
    let mut ui = open(&login(&stack).await, &home).await;
    until(&mut ui, "the project", async |s| {
        s.db.project("shop").is_some()
    })
    .await;
    let theirs = async |rev: &str, name: &str| {
        let input = json!({"id": shop, "expected": rev, "name": name, "slug": "shop",
            "tier": "produkt", "health": "unknown", "archived": false});
        stack.op("project.save", input).await;
    };
    let named = |s: &State, name: &str| s.db.project("shop").unwrap().name == name;

    plan(&mut ui, Do::Name("shop".into()));
    ui.state.plan.words.text = "Storefront".into();
    theirs("1", "Market").await;
    until(&mut ui, "their name", async |s| named(s, "Market")).await;
    ui.state.commit_inspector();
    until(
        &mut ui,
        "the question",
        async |s| matches!(&s.ov, Some(Overlay::Conflict(p)) if p.input["name"] == "Storefront"),
    )
    .await;
    let sql = "projects WHERE workspace_id=$1 AND name='Market'";
    stored(&stack, &mut ui, "theirs until somebody decides", sql).await;
    let Some(Overlay::Conflict(p)) = &ui.state.ov else {
        panic!("no question")
    };
    let mine = Act::Retry(p.key.clone());
    ui.state.apply(mine);
    let sql = "projects WHERE workspace_id=$1 AND name='Storefront' AND rev=3";
    stored(&stack, &mut ui, "mine", sql).await;
    until(&mut ui, "all sent", async |s| {
        s.queued == 0 && named(s, "Storefront")
    })
    .await;

    plan(&mut ui, Do::Goal("shop".into()));
    ui.state.plan.words.text = "Sell a chair.".into();
    theirs("3", "Fair").await;
    until(&mut ui, "their next name", async |s| named(s, "Fair")).await;
    ui.state.commit_inspector();
    let sql = "projects WHERE workspace_id=$1 AND name='Fair' AND goal='Sell a chair.'";
    stored(&stack, &mut ui, "both", sql).await;
    assert!(ui.state.ov.is_none());
}

#[tokio::test]
async fn a_product_becomes_a_company_and_one_undo_brings_it_back() {
    let stack = Stack::new().await;
    let home = Temp::new();
    let shop = project(&stack, "shop", "produkt").await;
    for side in ["sales", "produkt"] {
        let fields = json!({"title": side, "project": shop, "side": side});
        let input = json!({"id": Id::new_v4(), "mode": "commit", "fields": fields});
        stack.op("issue.create", input).await;
    }
    let mut ui = open(&login(&stack).await, &home).await;
    let ready = async |s: &State| s.sided("shop").len() == 2;
    until(&mut ui, "both sides", ready).await;

    plan(&mut ui, Do::Kind("shop".into(), Tier::Company));
    assert!(matches!(
        &ui.state.ov,
        Some(Overlay::Plan(Sheet::Sides { .. }))
    ));
    plan(&mut ui, Do::Save);
    let sql = "projects p WHERE p.workspace_id=$1 AND p.tier='firma' AND \
         (SELECT count(*) FROM issues i WHERE i.project_id=p.id AND i.side IS NULL)=2";
    stored(&stack, &mut ui, "a company", sql).await;
    // Give the last receipt time to arrive, so the Undo is one on the server.
    let ready = async |s: &State| s.queued == 0 && s.db.project("shop").unwrap().tier == "firma";
    until(&mut ui, "the receipt", ready).await;

    ui.state.apply(Act::Undo { sure: true });
    let sql = "projects p WHERE p.workspace_id=$1 AND p.tier='produkt' AND \
         (SELECT count(DISTINCT i.side) FROM issues i WHERE i.project_id=p.id)=2";
    stored(&stack, &mut ui, "a product again", sql).await;
    until(&mut ui, "both sides here", async |s| {
        s.sided("shop").len() == 2
    })
    .await;
}

#[tokio::test]
async fn an_archived_project_comes_back_as_it_was() {
    let stack = Stack::new().await;
    let home = Temp::new();
    let mut ids = vec![];
    for name in ["attic", "bakery", "cellar"] {
        ids.push(project(&stack, name, "firma").await);
    }
    let milestone = json!({"id": Id::new_v4(), "expected": "0", "project": ids[1],
        "name": "Opening", "due_on": "2027-06-01"});
    stack.op("milestone.save", milestone).await;
    for title in ["Buy flour", "Heat the oven"] {
        let fields = json!({"title": title, "project": ids[1]});
        let input = json!({"id": Id::new_v4(), "mode": "commit", "fields": fields});
        stack.op("issue.create", input).await;
    }
    let login = login(&stack).await;
    let mut ui = open(&login, &home).await;
    until(&mut ui, "both issues", async |s| s.db.issues.len() == 2).await;
    /// Everything the archive must not touch.
    fn seen(s: &State) -> (Vec<String>, Vec<String>, Vec<String>) {
        let mut issues: Vec<_> = s.db.issues.iter().map(|i| i.id.clone()).collect();
        issues.sort();
        let ms = s.db.project("bakery").unwrap().ms.iter();
        let row = s.db.active().map(|p| p.id.clone()).collect();
        (issues, ms.map(|m| format!("{m:?}")).collect(), row)
    }
    let before = seen(&ui.state);
    assert_eq!(before.2.len(), 3);

    plan(&mut ui, Do::Archive("bakery".into()));
    let sql = "projects WHERE workspace_id=$1 AND slug='bakery' AND archived_at IS NOT NULL";
    stored(&stack, &mut ui, "put away", sql).await;
    until(&mut ui, "the receipt", async |s| s.queued == 0).await;
    drop(ui);

    let mut ui = open(&login, &home).await;
    until(&mut ui, "still away", async |s| {
        s.db.project("bakery").is_some_and(|p| p.archived)
    })
    .await;
    ui.state.apply(Act::Go(Screen::Issues));
    assert!(ui.state.pool().is_empty(), "nothing of it in the lists");
    assert_eq!(seen(&ui.state).0, before.0, "and nothing is lost");
    plan(&mut ui, Do::Restore("bakery".into()));
    let sql = "projects WHERE workspace_id=$1 AND slug='bakery' AND archived_at IS NULL";
    stored(&stack, &mut ui, "back", sql).await;
    until(&mut ui, "the receipt", async |s| s.queued == 0).await;
    assert_eq!(seen(&ui.state), before);
}

#[tokio::test]
async fn earlier_cycles_count_like_the_server() {
    let stack = Stack::new().await;
    let home = Temp::new();
    let cycle = Id::new_v4();
    let today: NaiveDate = Local::now().date_naive();
    let input = json!({"id": cycle, "expected": "0", "name": "Before",
        "start": (today - Days::new(20)).to_string(), "end": (today - Days::new(7)).to_string()});
    stack.op("cycle.save", input).await;
    for n in 0..3 {
        let id = Id::new_v4();
        let fields = json!({"title": format!("Step {n}"), "cycle": cycle});
        let input = json!({"id": id, "mode": "commit", "fields": fields});
        let made = stack.op("issue.create", input).await;
        if n < 2 {
            let done = json!({"id": id, "expected": made["value"]["rev"], "status": "done"});
            stack.op("issue.transition", done).await;
        }
    }
    let mut ui = open(&login(&stack).await, &home).await;
    until(&mut ui, "all issues", async |s| s.db.issues.len() == 3).await;
    let c = ui.state.db.cycles[0].clone();
    assert!(c.to < ui.state.db.timeline.today, "it is over");
    let of = |done: &str| {
        format!(
            "SELECT count(*) FROM issues WHERE workspace_id=$1 AND cycle_id='{cycle}' AND {done}"
        )
    };
    let done = stack.count(&of("status='done'")).await;
    let all = stack.count(&of("true")).await;
    assert_eq!((done, all), (2, 3));
    assert_eq!(ui.state.cycle_progress(&c.id), (2, 3));
}
