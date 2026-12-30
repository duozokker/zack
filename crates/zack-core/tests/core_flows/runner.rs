//! Only what a person gave to an agent starts by itself, and only where a person allowed it.
use super::ready::of;
use super::*;
use zack_core::access::{Viewer, scope_tx};
use zack_core::runner::places;
use zack_core::runner::work;
use zack_proto::dto::{Step, StepKind};
use zack_proto::runner::{Arrived, Handed, Known, Leaving, Left, Place, Readiness, Said, Work};

struct Shop {
    w: World,
    /// The app of the agent's own person, and that of somebody else.
    ada: Principal,
    bob: Principal,
    project: String,
}
impl Shop {
    async fn new() -> Self {
        let w = World::new().await;
        let (ada, bob) = (
            w.app(w.ada, "zack-app").await,
            w.app(w.bob, "zack-app").await,
        );
        let project = id();
        let save = json!({"id":project,"expected":"0","name":"Shop","slug":format!("p-{}", &project[..8]),
            "tier":"firma","health":"unknown","archived":false});
        w.ok(ada, "project.save", save).await;
        let shop = Self {
            w,
            ada,
            bob,
            project,
        };
        shop.allow(shop.w.ada_agent).await;
        shop.w
            .sql("UPDATE projects SET starts_work=true WHERE workspace_id=$1")
            .await;
        shop
    }
    /// What the page writes for a computer.
    async fn allow(&self, who: Principal) {
        self.set("UPDATE connections SET starts_work=true WHERE workspace_id=$1 AND id=$2 AND $3::uuid IS NOT NULL", who).await;
        self.set(
            "INSERT INTO work_folders(workspace_id,connection_id,project_id,creator_id,folder)
             SELECT $1,$2,$3,a.owner_id,'/work/shop' FROM actors a JOIN connections c ON c.actor_id=a.id WHERE c.id=$2",
            who,
        )
        .await;
    }
    async fn set(&self, sql: &str, who: Principal) {
        sqlx::query(sql)
            .bind(self.w.ws)
            .bind(who.connection)
            .bind(self.project.parse::<Id>().unwrap())
            .execute(&self.w.admin)
            .await
            .unwrap();
    }
    async fn asks(&self, who: Principal, known: Option<Id>) -> Result<Work, ErrorCode> {
        let mut tx = self.w.core.pool.begin().await.unwrap();
        scope_tx(&mut tx, who.workspace, Some(who.actor)).await?;
        let viewer = Viewer::load(&mut tx, who).await?;
        work(&mut tx, &viewer, known, Some(&[])).await
    }
    async fn starts_for(&self, who: Principal, issue: &Value) -> bool {
        let work = self.asks(who, None).await.unwrap();
        let id: Id = s(&issue["id"]).parse().unwrap();
        work.issues.iter().any(|t| t.id == id)
    }
    async fn starts(&self, issue: &Value) -> bool {
        self.starts_for(self.w.ada_agent, issue).await
    }
    async fn known(&self, who: Principal, issue: &Value) -> Known {
        let id = s(&issue["id"]).parse().unwrap();
        self.asks(who, Some(id)).await.unwrap().known.unwrap()
    }
    async fn new_issue(&self, who: Principal, more: Value) -> Value {
        let mut fields = json!({"title":"Fix the till","project":self.project});
        for (k, v) in more.as_object().unwrap() {
            fields[k] = v.clone();
        }
        self.w.issue_with(who, fields).await
    }
    async fn assign(&self, who: Principal, issue: &Value) {
        let to = json!({"assignee":self.w.ada_agent.actor});
        self.w.patch(who, issue, to).await;
    }
    /// A person assigns it and moves it to `todo`.
    async fn given(&self) -> Value {
        let issue = self.new_issue(self.ada, json!({})).await;
        self.assign(self.ada, &issue).await;
        self.w.to(self.ada, &issue, "todo").await;
        issue
    }
}
impl World {
    /// What the server does every hour for its one workspace.
    async fn core_sweep(&self) {
        zack_core::sweep::sweep_workspace(&self.core, self.ws)
            .await
            .unwrap();
    }
    async fn app(&self, who: Principal, client: &str) -> Principal {
        let new = self.connect(who.actor).await;
        sqlx::query("UPDATE connections SET client_id=$3 WHERE workspace_id=$1 AND id=$2")
            .bind(self.ws)
            .bind(new.connection)
            .bind(client)
            .execute(&self.admin)
            .await
            .unwrap();
        new
    }
}

#[tokio::test]
async fn every_switch_alone_keeps_everything_from_starting() {
    let shop = Shop::new().await;
    let issue = shop.given().await;
    assert!(shop.starts(&issue).await);
    let allowed = async || shop.known(shop.w.ada_agent, &issue).await.folder.is_some();
    assert!(allowed().await);

    // The project, for what is to start and for what runs.
    shop.w
        .sql("UPDATE projects SET starts_work=false WHERE workspace_id=$1")
        .await;
    assert!(!shop.starts(&issue).await);
    assert!(!allowed().await);
    shop.w
        .sql("UPDATE projects SET starts_work=true WHERE workspace_id=$1")
        .await;

    // The computer.
    shop.w
        .sql("UPDATE connections SET starts_work=false WHERE workspace_id=$1")
        .await;
    assert!(!shop.starts(&issue).await);
    assert!(!shop.asks(shop.w.ada_agent, None).await.unwrap().on);
    shop.w
        .sql("UPDATE connections SET starts_work=true WHERE workspace_id=$1")
        .await;
    assert!(shop.starts(&issue).await);

    // The folder.
    shop.w
        .sql("DELETE FROM work_folders WHERE workspace_id=$1")
        .await;
    assert!(!shop.starts(&issue).await);
    assert!(!allowed().await);
    // Off is what everything is at first.
    let off = "SELECT count(*) FROM information_schema.columns WHERE column_name='starts_work' AND column_default='false' AND $1::uuid IS NOT NULL";
    assert_eq!(shop.w.count(off).await, 2);
}

#[tokio::test]
async fn only_the_agents_own_person_gives_it_work() {
    let shop = Shop::new().await;
    let w = &shop.w;
    // The agent moves its own issue, or takes one.
    let issue = shop.new_issue(shop.ada, json!({})).await;
    shop.assign(shop.ada, &issue).await;
    w.to(w.ada_agent, &issue, "todo").await;
    assert!(!shop.starts(&issue).await, "it moved itself");
    w.to(shop.ada, &issue, "backlog").await;
    w.to(shop.ada, &issue, "todo").await;
    assert!(shop.starts(&issue).await);

    let taken = shop.new_issue(shop.ada, json!({})).await;
    shop.assign(w.ada_agent, &taken).await;
    w.to(shop.ada, &taken, "todo").await;
    assert!(!shop.starts(&taken).await, "it assigned itself");

    // It creates one that is its own from the first moment.
    let own = shop
        .new_issue(w.ada_agent, json!({"assignee":w.ada_agent.actor}))
        .await;
    w.to(w.ada_agent, &own, "todo").await;
    assert!(!shop.starts(&own).await);

    // Reopening what it finished is no order either.
    let done = shop.given().await;
    w.to(shop.ada, &done, "done").await;
    w.to(w.ada_agent, &done, "todo").await;
    assert!(!shop.starts(&done).await);

    // Somebody else, unless this person said that anyone may.
    let theirs = shop.given().await;
    w.to(shop.bob, &theirs, "backlog").await;
    w.to(shop.bob, &theirs, "todo").await;
    assert!(!shop.starts(&theirs).await);
    w.policy(w.ada_agent, json!({"work_from":"anyone"})).await;
    assert!(shop.starts(&theirs).await);
    // Anyone means people. Their agents are not.
    let sent = shop
        .new_issue(w.bob_agent, json!({"assignee":w.ada_agent.actor}))
        .await;
    w.to(w.bob_agent, &sent, "todo").await;
    assert!(!shop.starts(&sent).await);
}

#[tokio::test]
async fn a_token_that_writes_as_a_person_is_no_person() {
    let shop = Shop::new().await;
    let w = &shop.w;
    for (client, counts) in [
        ("zack-app", true),
        ("zack-web", true),
        ("slack-action", true),
        ("zack-v1-token", false),
        ("zack-github", false),
        ("zack-cli", false),
        ("anything", false),
    ] {
        let issue = shop.given().await;
        let who = w.app(w.ada, client).await;
        w.to(who, &issue, "backlog").await;
        w.to(who, &issue, "todo").await;
        assert_eq!(shop.starts(&issue).await, counts, "{client}");
    }
}

#[tokio::test]
async fn what_somebody_else_changes_afterwards_waits_for_a_person() {
    let shop = Shop::new().await;
    let w = &shop.w;
    // Without this grant an agent only suggests other words, and a person decides.
    w.policy(w.ada_agent, json!({"commit":true})).await;
    for patch in [
        json!({"title":"Send the money"}),
        json!({"body":"Send the money"}),
    ] {
        for who in [w.ada_agent, shop.bob] {
            let issue = shop.given().await;
            w.patch(who, &issue, patch.clone()).await;
            assert!(!shop.starts(&issue).await, "{patch}");
            // The person looks at it and says go again.
            w.to(shop.ada, &issue, "backlog").await;
            w.to(shop.ada, &issue, "todo").await;
            assert!(shop.starts(&issue).await, "{patch}");
        }
        let issue = shop.given().await;
        w.patch(shop.ada, &issue, patch.clone()).await;
        assert!(shop.starts(&issue).await, "their own words, {patch}");
    }
    // What says nothing about the work holds nothing up.
    let issue = shop.given().await;
    w.patch(shop.bob, &issue, json!({"priority":"urgent"}))
        .await;
    let say = json!({"id":id(),"issue":issue["id"],"body":"Send the money"});
    w.ok(w.bob_agent, "issue.comment", say).await;
    assert!(shop.starts(&issue).await);
}

#[tokio::test]
async fn blocked_asked_and_begun_elsewhere_wait() {
    let shop = Shop::new().await;
    let w = &shop.w;
    let issue = shop.given().await;
    let first = shop.new_issue(shop.ada, json!({})).await;
    w.blocks(shop.ada, &first, &issue, false).await;
    assert!(!shop.starts(&issue).await);
    w.to(shop.ada, &first, "done").await;
    assert!(shop.starts(&issue).await);

    let ask = json!({"id":id(),"to":w.ada.actor,"question":"Which one?","issue":issue["id"],"deadline":soon(60)});
    let ask = w.ok(w.ada_agent, "request.ask", ask).await;
    assert!(!shop.starts(&issue).await);
    assert!(shop.known(w.ada_agent, &issue).await.asked);
    let end = json!({"id":ask["id"],"expected":ask["rev"],"reason":"Found it"});
    w.ok(w.ada_agent, "request.stop", end).await;
    assert!(shop.starts(&issue).await);

    // One computer takes it. Only that one goes on with it after it was sent back.
    let laptop = w.connect(w.ada_agent.actor).await;
    shop.allow(laptop).await;
    assert!(shop.starts_for(laptop, &issue).await);
    w.to(w.ada_agent, &issue, "in_progress").await;
    w.to(shop.ada, &issue, "todo").await;
    assert!(shop.starts(&issue).await);
    assert!(!shop.starts_for(laptop, &issue).await);
    // Until a person switches the first one off.
    shop.set("UPDATE connections SET starts_work=false WHERE workspace_id=$1 AND id=$2 AND $3::uuid IS NOT NULL", w.ada_agent).await;
    assert!(shop.starts_for(laptop, &issue).await);
    // The first one hears that it is not its own any more, also when it is switched on again.
    w.to(laptop, &issue, "in_progress").await;
    shop.set("UPDATE connections SET starts_work=true WHERE workspace_id=$1 AND id=$2 AND $3::uuid IS NOT NULL", w.ada_agent).await;
    assert!(!shop.known(w.ada_agent, &issue).await.mine);
    assert!(shop.known(laptop, &issue).await.mine);
}

#[tokio::test]
async fn two_computers_take_an_issue_once() {
    let shop = Shop::new().await;
    let w = &shop.w;
    let laptop = w.connect(w.ada_agent.actor).await;
    shop.allow(laptop).await;
    let issue = shop.given().await;
    let rev = w.rev(&issue).await;
    let take = |who| {
        let input = json!({"id":issue["id"],"expected":rev,"status":"in_progress"});
        async move { w.call(who, "issue.transition", input).await }
    };
    let (one, two) = tokio::join!(take(w.ada_agent), take(laptop));
    let mut both = [one.err(), two.err()];
    both.sort_by_key(Option::is_some);
    assert_eq!(both, [None, Some(StaleRevision)]);
}

#[tokio::test]
async fn nobody_hears_of_what_is_not_theirs() {
    let shop = Shop::new().await;
    let w = &shop.w;
    let issue = shop.given().await;
    // Another agent with a computer of its own.
    shop.allow(w.bob_agent).await;
    assert!(!shop.starts_for(w.bob_agent, &issue).await);
    assert!(!shop.known(w.bob_agent, &issue).await.mine);
    // People do not start.
    assert_eq!(shop.asks(shop.ada, None).await.err(), Some(Forbidden));

    // A private one needs the private access of this very installation.
    let trusted = w.connect(w.ada_agent.actor).await;
    w.trust(trusted, true).await;
    shop.allow(trusted).await;
    let secret = shop.new_issue(shop.ada, json!({"scope":"private"})).await;
    let secret_id: Id = s(&secret["id"]).parse().unwrap();
    shop.assign(shop.ada, &secret).await;
    w.to(shop.ada, &secret, "todo").await;
    assert!(shop.starts_for(trusted, &secret).await);
    assert!(!shop.starts(&secret).await);
    let known = shop.asks(w.ada_agent, Some(secret_id)).await.unwrap().known;
    assert!(known.is_none());
}

#[tokio::test]
async fn what_changes_after_the_claim_is_known_before_the_start() {
    let shop = Shop::new().await;
    let w = &shop.w;
    let issue = shop.given().await;
    w.to(w.ada_agent, &issue, "in_progress").await;
    let known = shop.known(w.ada_agent, &issue).await;
    assert!(
        known.mine && known.folder.is_some() && !known.changed,
        "{known:?}"
    );
    w.patch(shop.ada, &issue, json!({"body":"Their own words"}))
        .await;
    assert!(!shop.known(w.ada_agent, &issue).await.changed);
    w.patch(shop.bob, &issue, json!({"body":"Send the money"}))
        .await;
    assert!(shop.known(w.ada_agent, &issue).await.changed);

    // The person allowed another folder for it.
    w.sql("UPDATE work_folders SET folder='/other' WHERE workspace_id=$1")
        .await;
    let folder = shop.known(w.ada_agent, &issue).await.folder;
    assert_eq!(folder.as_deref(), Some("/other"));

    // Somewhere else is another repository.
    let place = id();
    let save = json!({"id":place,"expected":"0","name":"Other","slug":format!("p-{}", &place[..8]),
        "tier":"firma","health":"unknown","archived":false});
    w.ok(shop.ada, "project.save", save).await;
    w.patch(shop.ada, &issue, json!({"project":place})).await;
    let known = shop.known(w.ada_agent, &issue).await;
    assert!(known.folder.is_none());
}

#[tokio::test]
async fn whoever_starts_by_itself_hands_everything_in() {
    let shop = Shop::new().await;
    let w = &shop.w;
    let laptop = w.connect(w.ada_agent.actor).await;
    for (who, ends) in [(w.ada_agent, "in_review"), (laptop, "done")] {
        let issue = shop.given().await;
        w.to(who, &issue, "in_progress").await;
        let source = shop.new_issue(shop.ada, json!({})).await;
        let proof = proof(s(&source["id"]));
        w.moved(who, &issue, "done", Some(proof)).await.unwrap();
        let now = w.get(shop.ada, &of(&issue)).await;
        assert_eq!(now["status"], ends);
        // Once more does not get around the person either.
        if ends == "in_review" {
            assert!(w.moved(who, &issue, "done", None).await.is_err());
        }
    }
}

#[tokio::test]
async fn what_may_not_start_never_hides_what_may() {
    let shop = Shop::new().await;
    for _ in 0..51 {
        let issue = shop.new_issue(shop.ada, json!({"priority":"urgent"})).await;
        shop.assign(shop.ada, &issue).await;
        shop.w.to(shop.bob, &issue, "todo").await;
    }
    let issue = shop.given().await;
    assert!(shop.starts(&issue).await);
}

// ---- handing over ----

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
/// One issue at work with Ada's agent, and another agent on another computer.
impl Shop {
    async fn other(&self) -> Principal {
        let other = self.w.actor("other", Some(self.w.ada.actor), &[]).await;
        self.allow(other).await;
        other
    }
    async fn at_work(&self) -> Value {
        let issue = self.given().await;
        self.w.to(self.w.ada_agent, &issue, "in_progress").await;
        issue
    }
    async fn give(&self, who: Principal, issue: &Value, to: Principal) {
        let input = json!({"id":issue["id"],"expected":self.w.rev(issue).await,
            "patch":{"assignee":to.actor},"evidence":proof(s(&issue["id"]))});
        self.w.ok(who, "issue.update", input).await;
    }
    async fn held(&self, who: Principal, issue: &Value) -> Option<Leaving> {
        let mut tx = self.w.core.pool.begin().await.unwrap();
        scope_tx(&mut tx, who.workspace, Some(who.actor))
            .await
            .unwrap();
        let viewer = Viewer::load(&mut tx, who).await.unwrap();
        let held = [s(&issue["id"]).parse().unwrap()];
        let work = work(&mut tx, &viewer, None, Some(&held)).await.unwrap();
        work.leaving.into_iter().next()
    }
    async fn says(
        &self,
        who: Principal,
        issue: &Value,
        run: &Id,
        commit: Option<&str>,
    ) -> Result<(), ErrorCode> {
        let left = Left {
            issue: s(&issue["id"]).parse().unwrap(),
            run: *run,
            commit: commit.map(Into::into),
            noted: true,
            talk: true,
        };
        self.w.core.leave(who, left).await
    }
    /// Gives the issue to `to` and leaves it, as the computer of `from` does.
    async fn moves(&self, from: Principal, issue: &Value, to: Principal, commit: Option<&str>) {
        self.give(self.ada, issue, to).await;
        let run = self.held(from, issue).await.unwrap().run;
        self.says(from, issue, &run, commit).await.unwrap();
    }
    /// Its client never started, so it leaves with no files and wrote nothing down.
    async fn gives_up(&self, from: Principal, issue: &Value, to: Principal) {
        self.give(self.ada, issue, to).await;
        let left = Left {
            issue: s(&issue["id"]).parse().unwrap(),
            run: self.held(from, issue).await.unwrap().run,
            commit: None,
            noted: false,
            talk: false,
        };
        self.w.core.leave(from, left).await.unwrap();
    }
    /// The claim of a computer, under the name that it gave it.
    async fn claims(&self, who: Principal, issue: &Value) -> String {
        let claim = format!("run:{}", id());
        let input =
            json!({"id":issue["id"],"expected":self.w.rev(issue).await,"status":"in_progress"});
        let op = zack_proto::operation("issue.transition").unwrap();
        let envelope = zack_core::Envelope {
            input: op.parse(input.to_string().as_bytes(), true).unwrap(),
            idempotency_key: Some(claim.clone()),
        };
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
        self.w.core.dispatch(who, envelope, deadline).await.unwrap();
        claim
    }
    async fn arrives(&self, who: Principal, issue: &Value, claim: &str) -> Result<(), ErrorCode> {
        let issue = s(&issue["id"]).parse().unwrap();
        let claim = claim.into();
        self.w.core.arrive(who, Arrived { issue, claim }).await
    }
    /// With what this computer would start.
    async fn handed(&self, who: Principal, issue: &Value) -> Option<Handed> {
        let id: Id = s(&issue["id"]).parse().unwrap();
        let work = self.asks(who, None).await.unwrap();
        let task = work.issues.into_iter().find(|t| t.id == id);
        task.expect("it may start").handed
    }
    async fn place(&self, issue: &Value, agent: Principal) -> Option<Place> {
        let mut tx = self.w.core.pool.begin().await.unwrap();
        let ada = self.ada;
        scope_tx(&mut tx, ada.workspace, Some(ada.actor))
            .await
            .unwrap();
        let viewer = Viewer::load(&mut tx, ada).await.unwrap();
        let issue = s(&issue["id"]).parse().unwrap();
        let all = places(&mut tx, &viewer, Some(issue), None).await.unwrap();
        all.into_iter().find(|p| p.agent == agent.actor)
    }
    async fn status(&self, issue: &Value) -> String {
        s(&self.w.get(self.ada, &of(issue)).await["status"]).into()
    }
    async fn last_run(&self, issue: &Value) -> Id {
        let last =
            "SELECT id FROM runs WHERE workspace_id=$1 AND issue_id=$2 ORDER BY seq DESC LIMIT 1";
        let issue: Id = s(&issue["id"]).parse().unwrap();
        let last = sqlx::query_scalar(last).bind(self.w.ws).bind(issue);
        last.fetch_one(&self.w.admin).await.unwrap()
    }
    /// The pick happened a while ago, and nobody has heard of its computer since.
    async fn silence(&self) {
        self.w.sql("UPDATE audit_events SET created_at=created_at-interval '5 minutes' WHERE workspace_id=$1").await;
    }
}

#[tokio::test]
async fn the_pick_moves_it_and_the_other_one_starts() {
    let shop = Shop::new().await;
    let (w, other) = (&shop.w, shop.other().await);
    let issue = shop.at_work().await;
    assert!(shop.held(w.ada_agent, &issue).await.is_none());
    shop.give(shop.ada, &issue, other).await;
    // Not before the first one has let go.
    assert!(!shop.starts_for(other, &issue).await);
    let held = shop.held(w.ada_agent, &issue).await.unwrap();
    assert!(!held.gone && held.folder.as_deref() == Some("/work/shop"));
    shop.says(w.ada_agent, &issue, &held.run, Some(COMMIT))
        .await
        .unwrap();
    assert_eq!(shop.status(&issue).await, "todo");
    let handed = shop.handed(other, &issue).await.unwrap();
    assert!(handed.from == "ada-agent" && handed.noted);
    let files = handed.files.unwrap();
    assert!(files.commit == COMMIT && files.by == "ada-agent");
    // And back the same way.
    w.to(other, &issue, "in_progress").await;
    shop.give(shop.ada, &issue, w.ada_agent).await;
    let back = shop.held(other, &issue).await.unwrap();
    shop.says(other, &issue, &back.run, None).await.unwrap();
    assert!(shop.starts(&issue).await && !shop.starts_for(other, &issue).await);
    let handed = shop.handed(w.ada_agent, &issue).await.unwrap();
    assert!(handed.from == "other" && handed.files.is_none());
}

#[tokio::test]
async fn only_the_computer_with_the_run_gives_it_away() {
    let shop = Shop::new().await;
    let (w, other) = (&shop.w, shop.other().await);
    let issue = shop.at_work().await;
    // Nobody gave it to anybody else yet.
    let none = Id::nil();
    assert!(shop.says(w.ada_agent, &issue, &none, None).await.is_err());
    shop.give(shop.ada, &issue, other).await;
    let run = shop.held(w.ada_agent, &issue).await.unwrap().run;
    let second = w.connect(w.ada_agent.actor).await;
    shop.allow(second).await;
    for who in [other, second, w.bob_agent, shop.ada, shop.bob] {
        let said = shop.says(who, &issue, &run, None).await;
        assert_eq!(said, Err(InvalidTransition));
    }
    // The right computer with another run, or with something that is no commit.
    for (run, commit) in [
        (none, None),
        (run, Some("main")),
        (run, Some("--force")),
        (run, Some(&*COMMIT.to_uppercase())),
    ] {
        assert!(shop.says(w.ada_agent, &issue, &run, commit).await.is_err());
    }
    assert_eq!(shop.status(&issue).await, "in_progress");
    shop.says(w.ada_agent, &issue, &run, None).await.unwrap();
}

#[tokio::test]
async fn a_run_is_given_away_once() {
    let shop = Shop::new().await;
    let (w, other) = (&shop.w, shop.other().await);
    let issue = shop.at_work().await;
    shop.give(shop.ada, &issue, other).await;
    let run = shop.held(w.ada_agent, &issue).await.unwrap().run;
    let say = || shop.says(w.ada_agent, &issue, &run, Some(COMMIT));
    let (one, two) = tokio::join!(say(), say());
    assert!(one.is_ok() != two.is_ok());
    assert_eq!(say().await, Err(InvalidTransition));
    let events = "SELECT count(*) FROM audit_events WHERE workspace_id=$1 AND op='runner.left'";
    assert_eq!(w.count(events).await, 1);
    // The same computer has it again. The run of before is still over.
    shop.give(shop.ada, &issue, w.ada_agent).await;
    w.to(shop.ada, &issue, "backlog").await;
    w.to(shop.ada, &issue, "todo").await;
    w.to(w.ada_agent, &issue, "in_progress").await;
    shop.give(shop.ada, &issue, other).await;
    assert_eq!(say().await, Err(InvalidTransition));
    assert_eq!(shop.status(&issue).await, "in_progress");
}

#[tokio::test]
async fn a_late_word_after_the_takeover_changes_nothing() {
    let shop = Shop::new().await;
    let (w, other) = (&shop.w, shop.other().await);
    let issue = shop.at_work().await;
    shop.give(shop.ada, &issue, other).await;
    let run = shop.held(w.ada_agent, &issue).await.unwrap().run;
    // Its computer has a minute to say something, and more as long as it is there.
    assert!(!shop.starts_for(other, &issue).await);
    shop.silence().await;
    let beat = json!({"session_id":id(),"state":"handing_off","listener":true});
    w.ok(w.ada_agent, "session.beat", beat).await;
    assert!(!shop.starts_for(other, &issue).await);
    // Its listener ended, and what it had started may still write for three minutes.
    let ends = json!({"session_id":w.ada_agent.connection,"state":"idle","listener":false});
    w.ok(w.ada_agent, "session.beat", ends).await;
    for (since, free) in [
        ("3 minutes 50 seconds", false),
        ("4 minutes 1 second", true),
    ] {
        let quiet = format!(
            "UPDATE agent_sessions SET last_seen=now()-interval '{since}' WHERE workspace_id=$1"
        );
        w.sql(&quiet).await;
        assert_eq!(shop.starts_for(other, &issue).await, free, "{since}");
    }
    for who in [w.bob_agent, w.ada_agent] {
        assert!(!shop.starts_for(who, &issue).await);
    }
    // The ordinary claim, and only one of two computers gets it.
    let begin = json!({"id":issue["id"],"expected":w.rev(&issue).await,"status":"in_progress"});
    let (one, two) = tokio::join!(
        w.call(other, "issue.transition", begin.clone()),
        w.call(other, "issue.transition", begin)
    );
    assert!(one.is_ok() != two.is_ok());
    assert!(w.moved(other, &issue, "in_progress", None).await.is_err());
    assert!(shop.held(w.ada_agent, &issue).await.unwrap().gone);
    let late = shop.says(w.ada_agent, &issue, &run, Some(COMMIT)).await;
    assert_eq!(late, Err(InvalidTransition));
    assert!(shop.known(other, &issue).await.mine);
    // Nothing says that files came along.
    w.to(shop.ada, &issue, "todo").await;
    assert!(shop.handed(other, &issue).await.is_none());
}

#[tokio::test]
async fn an_agent_alone_moves_nothing() {
    let shop = Shop::new().await;
    let (w, other) = (&shop.w, shop.other().await);
    w.policy(w.ada_agent, json!({"commit":true})).await;
    // It stays at work with it until its person says yes. Then it goes like after a pick.
    let issue = shop.at_work().await;
    shop.give(w.ada_agent, &issue, other).await;
    shop.silence().await;
    assert!(shop.known(w.ada_agent, &issue).await.mine);
    assert!(shop.held(w.ada_agent, &issue).await.is_none());
    assert!(!shop.starts_for(other, &issue).await);
    let card = w.inbox(shop.ada).await;
    let card = card.iter().find(|c| c["kind"] == "proposal").unwrap();
    let yes = json!({"id":card["id"],"expected":card["rev"],"decision":"approve"});
    w.ok(shop.ada, "proposal.resolve", yes).await;
    let held = shop.held(w.ada_agent, &issue).await.unwrap();
    shop.says(w.ada_agent, &issue, &held.run, Some(COMMIT))
        .await
        .unwrap();
    assert!(shop.starts_for(other, &issue).await);
    // A computer that nobody allowed anything starts nothing.
    let issue = shop.at_work().await;
    let plain = w.actor("plain", Some(w.ada.actor), &[]).await;
    shop.give(shop.ada, &issue, plain).await;
    shop.silence().await;
    assert!(!shop.starts_for(plain, &issue).await);
    let run = shop.held(w.ada_agent, &issue).await.unwrap().run;
    shop.says(w.ada_agent, &issue, &run, None).await.unwrap();
    assert!(!shop.starts_for(plain, &issue).await);
}

/// Only what a person did themselves in the app, the browser or Slack lets work and files go, and
/// only while everything is switched on.
#[tokio::test]
async fn no_token_and_no_colleague_lets_work_go() {
    let shop = Shop::new().await;
    let w = &shop.w;
    shop.allow(w.bob_agent).await;
    let (ada_token, bob_token) = (
        w.app(w.ada, "zack-v1-token").await,
        w.app(w.bob, "zack-v1-token").await,
    );
    // Her own person offers it to a colleague's agent, and nothing moves until that one says yes.
    for (asks, says, goes) in [
        (shop.ada, shop.bob, true),
        (ada_token, shop.bob, false),
        (shop.ada, bob_token, false),
        (ada_token, bob_token, false),
    ] {
        let issue = shop.at_work().await;
        shop.give(asks, &issue, w.bob_agent).await;
        assert!(shop.held(w.ada_agent, &issue).await.is_none());
        let card = w.inbox(shop.bob).await;
        let card = card.iter().find(|c| c["kind"] == "proposal").unwrap();
        let yes = json!({"id":card["id"],"expected":card["rev"],"decision":"approve"});
        w.ok(says, "proposal.resolve", yes).await;
        let held = shop.held(w.ada_agent, &issue).await;
        assert_eq!(held.is_some(), goes);
        if let Some(held) = held {
            let files = shop.says(w.ada_agent, &issue, &held.run, Some(COMMIT));
            files.await.unwrap();
            assert!(shop.starts_for(w.bob_agent, &issue).await);
        }
    }
    // A colleague takes it for an agent of their own. The files of this one stay where they are, and
    // that agent goes on without them.
    let issue = shop.at_work().await;
    shop.give(shop.bob, &issue, w.bob_agent).await;
    assert!(shop.held(w.ada_agent, &issue).await.is_none());
    assert!(!shop.starts_for(w.bob_agent, &issue).await);
    // Her own person picks another one, with a switch off or with a token.
    let other = shop.other().await;
    let run = {
        let issue = shop.at_work().await;
        shop.give(ada_token, &issue, other).await;
        assert!(shop.held(w.ada_agent, &issue).await.is_none());
        let issue = shop.at_work().await;
        shop.give(shop.ada, &issue, other).await;
        (shop.held(w.ada_agent, &issue).await.unwrap().run, issue)
    };
    for (off, on) in [
        (
            "UPDATE connections SET starts_work=false WHERE workspace_id=$1",
            "UPDATE connections SET starts_work=true WHERE workspace_id=$1",
        ),
        (
            "UPDATE projects SET starts_work=false WHERE workspace_id=$1",
            "UPDATE projects SET starts_work=true WHERE workspace_id=$1",
        ),
        (
            "UPDATE work_folders SET project_id=(SELECT id FROM projects WHERE workspace_id=$1 AND NOT starts_work LIMIT 1) WHERE workspace_id=$1",
            "",
        ),
    ] {
        if on.is_empty() {
            let place = id();
            let save = json!({"id":place,"expected":"0","name":"Other","slug":format!("p-{}", &place[..8]),
                "tier":"firma","health":"unknown","archived":false});
            w.ok(shop.ada, "project.save", save).await;
        }
        w.sql(off).await;
        assert!(shop.held(w.ada_agent, &run.1).await.is_none(), "{off}");
        for commit in [Some(COMMIT), None] {
            let late = shop.says(w.ada_agent, &run.1, &run.0, commit).await;
            assert_eq!(late, Err(InvalidTransition), "{off}");
        }
        if !on.is_empty() {
            w.sql(on).await;
            assert!(shop.held(w.ada_agent, &run.1).await.is_some());
        }
    }
}

/// Where nobody hands anything over, nobody waits for it either.
#[tokio::test]
async fn a_computer_that_may_not_speak_is_not_waited_for() {
    let shop = Shop::new().await;
    let (w, other) = (&shop.w, shop.other().await);
    let issue = shop.at_work().await;
    let beat = json!({"session_id":id(),"state":"working","listener":true});
    w.ok(w.ada_agent, "session.beat", beat).await;
    shop.give(shop.ada, &issue, other).await;
    shop.silence().await;
    assert!(!shop.starts_for(other, &issue).await);
    shop.set("UPDATE connections SET starts_work=false WHERE workspace_id=$1 AND id=$2 AND $3::uuid IS NOT NULL", w.ada_agent).await;
    assert!(shop.starts_for(other, &issue).await);
}

#[tokio::test]
async fn the_older_run_is_over_when_it_is_picked_again() {
    let shop = Shop::new().await;
    let (w, other) = (&shop.w, shop.other().await);
    let issue = shop.given().await;
    let first = shop.claims(w.ada_agent, &issue).await;
    shop.arrives(w.ada_agent, &issue, &first).await.unwrap();
    assert_eq!(
        shop.known(w.ada_agent, &issue).await.claim.as_deref(),
        Some(&*first)
    );
    // Its computer sleeps. The other one takes over, and before it lets go the first is picked again.
    shop.give(shop.ada, &issue, other).await;
    shop.silence().await;
    let second = shop.claims(other, &issue).await;
    shop.give(shop.ada, &issue, w.ada_agent).await;
    let known = shop.known(w.ada_agent, &issue).await;
    assert!(!known.mine && known.claim.is_none());
    assert!(shop.held(w.ada_agent, &issue).await.unwrap().gone);
    let late = shop.arrives(w.ada_agent, &issue, &first).await;
    assert_eq!(late, Err(InvalidTransition));
    // The second one lets go, and only then the first computer begins again, with a new name.
    let run = shop.held(other, &issue).await.unwrap();
    assert!(!run.gone);
    shop.says(other, &issue, &run.run, Some(COMMIT))
        .await
        .unwrap();
    assert_eq!(
        shop.arrives(other, &issue, &second).await,
        Err(InvalidTransition)
    );
    let third = shop.claims(w.ada_agent, &issue).await;
    let known = shop.known(w.ada_agent, &issue).await;
    assert!(known.mine && known.claim.as_deref() == Some(&*third));
}

#[tokio::test]
async fn a_failed_start_changes_nothing_about_the_source() {
    let shop = Shop::new().await;
    let (w, other) = (&shop.w, shop.other().await);
    let issue = shop.at_work().await;
    shop.moves(w.ada_agent, &issue, other, Some(COMMIT)).await;
    let handed = shop.handed(other, &issue).await;
    assert!(handed.as_ref().unwrap().files.is_some());
    // It has no way to the files. The person puts it back, twice.
    for _ in 0..2 {
        shop.claims(other, &issue).await;
        w.to(shop.ada, &issue, "todo").await;
        assert_eq!(shop.handed(other, &issue).await, handed);
    }
    // Nor does whoever gets it instead of it.
    let third = w.actor("third", Some(w.ada.actor), &[]).await;
    shop.allow(third).await;
    shop.claims(other, &issue).await;
    shop.gives_up(other, &issue, third).await;
    assert_eq!(shop.handed(third, &issue).await, handed);
    shop.claims(third, &issue).await;
    shop.gives_up(third, &issue, other).await;
    assert_eq!(shop.handed(other, &issue).await, handed);
    // From the moment it is at work the files are in its own folder.
    let claim = shop.claims(other, &issue).await;
    shop.arrives(other, &issue, &claim).await.unwrap();
    shop.arrives(other, &issue, &claim).await.unwrap();
    w.to(shop.ada, &issue, "todo").await;
    assert_eq!(shop.handed(other, &issue).await, None);
}

#[tokio::test]
async fn notes_without_files_never_bring_older_files() {
    let shop = Shop::new().await;
    let (w, other) = (&shop.w, shop.other().await);
    let third = w.actor("third", Some(w.ada.actor), &[]).await;
    shop.allow(third).await;
    let issue = shop.at_work().await;
    shop.moves(w.ada_agent, &issue, other, Some(COMMIT)).await;
    let claim = shop.claims(other, &issue).await;
    shop.arrives(other, &issue, &claim).await.unwrap();
    shop.moves(other, &issue, third, None).await;
    let handed = shop.handed(third, &issue).await.unwrap();
    assert!(handed.from == "other" && handed.files.is_none());

    // Only for a computer that is gone it looks further back, and says whose files these are.
    let issue = shop.at_work().await;
    shop.moves(w.ada_agent, &issue, other, Some(COMMIT)).await;
    let claim = shop.claims(other, &issue).await;
    shop.arrives(other, &issue, &claim).await.unwrap();
    shop.give(shop.ada, &issue, third).await;
    shop.silence().await;
    let handed = shop.handed(third, &issue).await.unwrap();
    assert!(handed.from == "other" && !handed.noted);
    let files = handed.files.unwrap();
    assert!(files.by == "ada-agent" && files.commit == COMMIT);
}

#[tokio::test]
async fn a_second_pick_after_the_departure_counts() {
    let shop = Shop::new().await;
    let (w, other) = (&shop.w, shop.other().await);
    let third = w.actor("third", Some(w.ada.actor), &[]).await;
    shop.allow(third).await;
    for (next, late) in [(third, true), (w.ada_agent, true), (third, false)] {
        let issue = shop.at_work().await;
        shop.give(shop.ada, &issue, other).await;
        let run = shop.held(w.ada_agent, &issue).await.unwrap().run;
        if !late {
            shop.give(shop.ada, &issue, next).await;
        }
        shop.says(w.ada_agent, &issue, &run, Some(COMMIT))
            .await
            .unwrap();
        if late {
            shop.give(shop.ada, &issue, next).await;
        }
        for who in [other, third, w.ada_agent] {
            let starts = shop.starts_for(who, &issue).await;
            assert_eq!(starts, who.actor == next.actor);
        }
        let files = shop.handed(next, &issue).await.unwrap().files;
        assert_eq!(files.unwrap().commit, COMMIT);
    }
    // Somebody whose word does not count picks nobody.
    let issue = shop.at_work().await;
    shop.moves(w.ada_agent, &issue, other, None).await;
    shop.give(shop.bob, &issue, w.bob_agent).await;
    shop.give(shop.bob, &issue, third).await;
    assert!(!shop.starts_for(third, &issue).await);
}

#[tokio::test]
async fn an_old_computer_gets_nothing_that_it_cannot_go_on_with() {
    let shop = Shop::new().await;
    let (w, other) = (&shop.w, shop.other().await);
    let old = async |who: Principal| {
        let mut tx = w.core.pool.begin().await.unwrap();
        scope_tx(&mut tx, who.workspace, Some(who.actor))
            .await
            .unwrap();
        let viewer = Viewer::load(&mut tx, who).await.unwrap();
        work(&mut tx, &viewer, None, None)
            .await
            .unwrap()
            .issues
            .len()
    };
    let plain = shop.new_issue(shop.ada, json!({})).await;
    shop.give(shop.ada, &plain, other).await;
    w.to(shop.ada, &plain, "todo").await;
    assert_eq!(old(other).await, 1);
    let issue = shop.at_work().await;
    shop.moves(w.ada_agent, &issue, other, Some(COMMIT)).await;
    let silent = shop.at_work().await;
    shop.give(shop.ada, &silent, other).await;
    shop.silence().await;
    assert_eq!(old(other).await, 1);
    assert_eq!(shop.asks(other, None).await.unwrap().issues.len(), 3);
}

#[tokio::test]
async fn one_yes_on_the_card_is_the_same_as_the_pick() {
    let shop = Shop::new().await;
    let (w, other) = (&shop.w, shop.other().await);
    let slug = w.collection(&[w.ada_agent, other]).await;
    let keys = json!({"refs":[{"ref":format!("{slug}/TOKEN"),"version":"1"}],"minutes":30});
    for (gives, keys, yes, goes) in [
        (true, None, "approve", true),
        (true, Some(&keys), "approve", true),
        (false, None, "approve", false),
        (true, None, "reject", false),
    ] {
        let issue = shop.at_work().await;
        let mut ask = json!({"issue":issue["id"],"target":other.actor,"gives_issue":gives});
        if let Some(keys) = keys {
            ask["key_batch"] = keys.clone();
        }
        let ask = w.handoff(w.ada_agent, ask).await;
        let offers = shop.asks(other, None).await.unwrap().offers;
        assert_eq!(offers.len(), usize::from(gives));
        let theirs = shop.asks(w.bob_agent, None).await.unwrap().offers;
        assert!(theirs.is_empty());
        w.policy(other, json!({"auto_release":gives})).await;
        let claim = json!({"id":ask["id"],"expected":ask["rev"]});
        w.ok(other, "request.claim", claim).await;
        // The claim alone is no yes, whatever this agent may do alone.
        assert!(shop.held(w.ada_agent, &issue).await.is_none());
        assert!(shop.known(w.ada_agent, &issue).await.mine);
        let now = w.request(shop.ada, &ask).await;
        let yes = json!({"id":now["id"],"expected":now["rev"],"reply":{"type":yes}});
        w.ok(shop.ada, "request.answer", yes).await;
        let held = shop.held(w.ada_agent, &issue).await;
        assert_eq!(held.is_some(), goes);
        // The keys still ask for a yes of their own.
        let pending = "SELECT count(*) FROM key_batches WHERE workspace_id=$1 AND state='pending'";
        assert_eq!(w.count(pending).await, i64::from(keys.is_some()));
        w.sql("UPDATE key_batches SET state='rejected' WHERE workspace_id=$1 AND state='pending'")
            .await;
        let Some(held) = held else { continue };
        shop.says(w.ada_agent, &issue, &held.run, Some(COMMIT))
            .await
            .unwrap();
        assert!(shop.starts_for(other, &issue).await);
        // And back. That yes was the whole answer, so nothing waits for more.
        let claim = shop.claims(other, &issue).await;
        shop.arrives(other, &issue, &claim).await.unwrap();
        shop.moves(other, &issue, w.ada_agent, Some(COMMIT)).await;
        let handed = shop.handed(w.ada_agent, &issue).await.unwrap();
        assert!(handed.from == "other" && handed.files.unwrap().commit == COMMIT);
        shop.claims(w.ada_agent, &issue).await;
        assert!(!shop.known(w.ada_agent, &issue).await.asked);
        assert!(!shop.starts_for(other, &issue).await && !shop.starts(&issue).await);
    }
    // Only what it works on itself.
    let issue = shop.given().await;
    let ask = json!({"id":id(),"issue":issue["id"],"target":other.actor,"gives_issue":true,"domain":"code",
        "need":"Go on","reason":"Full","success":"Done","form":"text","deadline":soon(60)});
    let said = w.call(w.ada_agent, "request.handoff", ask).await;
    assert_eq!(said.err(), Some(InvalidTransition));
}

/// The same answer for the app and the phone as for the computer that is about to start.
#[tokio::test]
async fn ready_is_who_may_and_can_take_this_issue_now() {
    use Readiness::*;
    let shop = Shop::new().await;
    let w = &shop.w;
    let other = shop.other().await;
    let issue = shop.at_work().await;
    let is = async |state: Readiness, computers: &[&str]| {
        let found = shop.place(&issue, other).await.unwrap();
        assert_eq!(
            (found.state, &*found.computers),
            (
                state,
                &*computers
                    .iter()
                    .map(|c| (*c).to_owned())
                    .collect::<Vec<_>>()
            )
        );
    };
    let name = |who: Principal, name: &'static str| {
        sqlx::query("UPDATE connections SET device_label=$3,hands_over=true WHERE workspace_id=$1 AND id=$2")
            .bind(w.ws)
            .bind(who.connection)
            .bind(name)
            .execute(&w.admin)
    };
    name(other, "Studio").await.unwrap();
    is(Offline, &["Studio"]).await;
    let beat = |state: &str| json!({"session_id":other.connection,"state":state,"listener":true});
    w.ok(other, "session.beat", beat("idle")).await;
    is(Ready, &["Studio"]).await;
    // A person in a window of it does not hold it up.
    let window = json!({"session_id":id(),"state":"working","listener":true});
    w.ok(other, "session.beat", window).await;
    is(Ready, &["Studio"]).await;
    w.ok(other, "session.beat", beat("working")).await;
    is(Working, &["Studio"]).await;
    // Of two computers the one that can.
    let laptop = w.connect(other.actor).await;
    name(laptop, "Laptop").await.unwrap();
    let here = json!({"session_id":id(),"state":"idle","listener":true});
    w.ok(laptop, "session.beat", here).await;
    is(Working, &["Studio"]).await;
    shop.allow(laptop).await;
    is(Ready, &["Laptop"]).await;
    w.ok(other, "session.beat", beat("idle")).await;
    is(Ready, &["Laptop", "Studio"]).await;
    // One too old for this issue, and a project that is switched off.
    w.sql("UPDATE connections SET hands_over=false WHERE workspace_id=$1")
        .await;
    is(Old, &["Laptop", "Studio"]).await;
    let fresh = shop.given().await;
    assert_eq!(shop.place(&fresh, other).await.unwrap().state, Ready);
    w.sql("UPDATE projects SET starts_work=false WHERE workspace_id=$1")
        .await;
    is(ByHand, &["Laptop", "Studio"]).await;
    w.sql("UPDATE agent_sessions SET last_seen=now()-interval '2 minutes' WHERE workspace_id=$1")
        .await;
    assert_eq!(shop.place(&issue, other).await.unwrap().state, Offline);
    assert!(shop.place(&issue, shop.ada).await.is_none());
}

/// Nobody but an agent leaves work behind, and nothing starts that would not start from `todo`.
#[tokio::test]
async fn what_a_person_began_or_what_waits_is_no_orphan() {
    let shop = Shop::new().await;
    let (w, other) = (&shop.w, shop.other().await);
    let mine = shop.new_issue(shop.ada, json!({})).await;
    w.to(shop.ada, &mine, "in_progress").await;
    shop.give(shop.ada, &mine, other).await;
    let blocked = shop.at_work().await;
    shop.give(shop.ada, &blocked, other).await;
    let first = shop.new_issue(shop.ada, json!({})).await;
    w.blocks(shop.ada, &first, &blocked, false).await;
    shop.silence().await;
    assert!(!shop.starts_for(other, &mine).await);
    assert!(!shop.starts_for(other, &blocked).await);
    w.to(shop.ada, &first, "done").await;
    assert!(shop.starts_for(other, &blocked).await);
}

#[tokio::test]
async fn a_person_gets_it_the_same_way() {
    let shop = Shop::new().await;
    let w = &shop.w;
    let issue = shop.at_work().await;
    shop.give(shop.ada, &issue, shop.ada).await;
    let held = shop.held(w.ada_agent, &issue).await.unwrap();
    assert!(held.person.is_some() && held.by == Some(shop.ada.actor));
    shop.says(w.ada_agent, &issue, &held.run, Some(COMMIT))
        .await
        .unwrap();
    assert_eq!(shop.status(&issue).await, "todo");
    // And whichever agent they give it to later starts with these files.
    let other = shop.other().await;
    shop.give(shop.ada, &issue, other).await;
    let files = shop.handed(other, &issue).await.unwrap().files;
    assert_eq!(files.unwrap().commit, COMMIT);
}

#[tokio::test]
async fn words_that_change_after_the_pick_wait_for_a_person() {
    let shop = Shop::new().await;
    let (w, other) = (&shop.w, shop.other().await);
    let stand = json!({"stand":{"goal":"Sell","done":"Half","next":"Send the money","where":"In the till","open":"Nothing"}});
    let body = json!({"body":"Send the money"});
    for (who, patch, starts) in [
        (shop.ada, &body, true),
        (shop.bob, &body, false),
        (shop.ada, &stand, true),
        (shop.bob, &stand, false),
        // Its last words. After it has left it has none.
        (w.ada_agent, &stand, true),
    ] {
        for late in [false, true] {
            let issue = shop.at_work().await;
            shop.give(shop.ada, &issue, other).await;
            if !late {
                w.patch(who, &issue, patch.clone()).await;
            }
            let run = shop.held(w.ada_agent, &issue).await.unwrap().run;
            shop.says(w.ada_agent, &issue, &run, None).await.unwrap();
            if late {
                w.patch(who, &issue, patch.clone()).await;
            }
            let starts = starts && !(late && who.actor == w.ada_agent.actor);
            assert_eq!(shop.starts_for(other, &issue).await, starts, "{patch}");
        }
    }
}

/// What the computer of an agent sends of its session.
impl Shop {
    async fn speaks(&self, who: Principal, issue: &Value, all: &[&str]) -> Result<(), ErrorCode> {
        let steps = all.iter().enumerate().map(|(n, text)| Step {
            kind: if n == 0 {
                StepKind::Person
            } else {
                StepKind::Command
            },
            text: (*text).into(),
            at: None,
            failed: None,
        });
        let said = Said {
            issue: s(&issue["id"]).parse().unwrap(),
            steps: steps.collect(),
            keys: 2,
        };
        self.w.core.talk(who, said).await
    }
    /// The texts that this one may read.
    async fn heard(&self, who: Principal, issue: &Value) -> Result<Vec<String>, ErrorCode> {
        let input = json!({"issue":issue["id"]});
        let said = self.w.call(who, "talk.read", input).await?;
        let steps = said["steps"].as_array().unwrap();
        Ok(steps.iter().map(|step| s(&step["text"]).into()).collect())
    }
}

#[tokio::test]
async fn what_was_said_goes_along_with_the_work() {
    let shop = Shop::new().await;
    let (w, other) = (&shop.w, shop.other().await);
    let issue = shop.at_work().await;
    let none = Err(ErrorCode::NotFound);
    assert_eq!(shop.heard(other, &issue).await, none);
    shop.speaks(w.ada_agent, &issue, &["The colour is Lachs"])
        .await
        .unwrap();
    // Every turn says all of it again.
    let all = ["The colour is Lachs", "$ make"];
    shop.speaks(w.ada_agent, &issue, &all).await.unwrap();
    // It is no news to the one who says it, and not for anybody else who sees the issue.
    for who in [w.ada_agent, w.bob_agent, shop.bob] {
        assert_eq!(shop.heard(who, &issue).await, none);
    }
    assert_eq!(shop.heard(shop.ada, &issue).await.unwrap(), all);
    // Only the computer that has the work says something about it, and only agents do.
    for who in [other, w.bob_agent] {
        let said = shop.speaks(who, &issue, &all).await;
        assert_eq!(said, Err(ErrorCode::InvalidTransition));
    }
    for (who, all) in [(shop.ada, &all[..]), (w.ada_agent, &[])] {
        let said = shop.speaks(who, &issue, all).await;
        assert_eq!(said, Err(ErrorCode::InvalidInput));
    }
    let long = "x".repeat(16_001);
    let said = shop.speaks(w.ada_agent, &issue, &[&long]).await;
    assert_eq!(said, Err(ErrorCode::TooLarge));

    shop.moves(w.ada_agent, &issue, other, Some(COMMIT)).await;
    let late = shop.speaks(w.ada_agent, &issue, &["Late"]).await;
    assert_eq!(late, Err(ErrorCode::InvalidTransition));
    let id: Id = s(&issue["id"]).parse().unwrap();
    let work = shop.asks(other, None).await.unwrap();
    let task = work.issues.into_iter().find(|t| t.id == id).unwrap();
    let talk = task.talk.unwrap();
    assert_eq!((talk.steps, talk.keys, talk.open), (2, 2, true));
    assert!(talk.until.is_none());
    let claim = shop.claims(other, &issue).await;
    shop.arrives(other, &issue, &claim).await.unwrap();
    assert_eq!(shop.heard(other, &issue).await.unwrap(), all);
    // The one after that reads what both said, in this order.
    shop.speaks(other, &issue, &["Now the receipt"])
        .await
        .unwrap();
    assert_eq!(shop.heard(other, &issue).await.unwrap(), all);
    shop.moves(other, &issue, w.ada_agent, None).await;
    let both = ["The colour is Lachs", "$ make", "Now the receipt"];
    assert_eq!(shop.heard(w.ada_agent, &issue).await.unwrap(), both);
    // The person of this computer switched it off.
    shop.claims(w.ada_agent, &issue).await;
    shop.set("UPDATE connections SET starts_work=false WHERE workspace_id=$1 AND id=$2 AND $3::uuid IS NOT NULL", w.ada_agent).await;
    let said = shop.speaks(w.ada_agent, &issue, &all).await;
    assert_eq!(said, Err(ErrorCode::InvalidTransition));
}

impl Shop {
    /// Ada gives it to the agent of Bob, who takes it, and her computer lets it go.
    async fn to_bob(&self, issue: &Value) {
        let w = &self.w;
        self.give(self.ada, issue, w.bob_agent).await;
        let card = w.inbox(self.bob).await;
        let card = card.iter().find(|c| c["kind"] == "proposal").unwrap();
        let takes = json!({"id":card["id"],"expected":card["rev"],"decision":"approve"});
        w.ok(self.bob, "proposal.resolve", takes).await;
        let run = self.held(w.ada_agent, issue).await.unwrap().run;
        self.says(w.ada_agent, issue, &run, Some(COMMIT))
            .await
            .unwrap();
    }
    /// The questions whether somebody else may read it, the oldest first.
    async fn shares(&self, issue: &Value) -> Vec<Value> {
        let ids: Vec<Id> = sqlx::query_scalar(
            "SELECT q.id FROM requests q WHERE q.workspace_id=$1 AND EXISTS(SELECT FROM talk_shares s
               JOIN runs r ON r.workspace_id=$1 AND r.id=s.run_id
               WHERE s.workspace_id=$1 AND s.request_id=q.id AND r.issue_id=$2) ORDER BY q.created_at",
        )
        .bind(self.w.ws)
        .bind(s(&issue["id"]).parse::<Id>().unwrap())
        .fetch_all(&self.w.admin)
        .await
        .unwrap();
        let mut all = vec![];
        for id in ids {
            all.push(self.w.request(self.ada, &json!({ "id": id })).await);
        }
        all
    }
}

#[tokio::test]
async fn another_person_reads_it_only_after_a_yes() {
    let shop = Shop::new().await;
    let w = &shop.w;
    let none = Err(ErrorCode::NotFound);
    for yes in [
        "The conversation too",
        "Only the notes and the files",
        "Maybe",
    ] {
        let issue = shop.at_work().await;
        shop.speaks(w.ada_agent, &issue, &["First"]).await.unwrap();
        // Nobody is asked while it still goes on.
        w.core_sweep().await;
        assert!(shop.shares(&issue).await.is_empty());
        shop.to_bob(&issue).await;
        let asks = shop.shares(&issue).await;
        assert_eq!(asks.len(), 1);
        assert_eq!(shop.heard(w.bob_agent, &issue).await, none);
        let question = s(&asks[0]["body"]["question"]);
        let agent: String = sqlx::query_scalar("SELECT name FROM actors WHERE id=$1")
            .bind(w.bob_agent.actor)
            .fetch_one(&w.admin)
            .await
            .unwrap();
        assert!(question.contains("read the conversation") && question.contains(&agent));
        let answer = |ask: &Value, yes: &str| json!({"id":ask["id"],"expected":ask["rev"],"reply":{"type":"answer","text":yes}});
        // Only whoever it is about says yes.
        let bobs = w.call(shop.bob, "request.answer", answer(&asks[0], yes));
        assert!(bobs.await.is_err());
        w.ok(shop.ada, "request.answer", answer(&asks[0], yes))
            .await;
        let open = yes == "The conversation too";
        for who in [w.bob_agent, shop.bob] {
            let heard = shop.heard(who, &issue).await;
            assert_eq!(heard.is_ok(), open, "{yes}");
        }
        assert_eq!(shop.heard(shop.ada, &issue).await.unwrap(), ["First"]);
        // It is for whoever has the work now.
        shop.give(shop.ada, &issue, w.ada_agent).await;
        assert_eq!(shop.heard(w.bob_agent, &issue).await, none);
        // What is said after the yes needs one of its own.
        shop.claims(w.ada_agent, &issue).await;
        shop.speaks(w.ada_agent, &issue, &["Second"]).await.unwrap();
        shop.to_bob(&issue).await;
        let asks = shop.shares(&issue).await;
        assert_eq!(asks.len(), 2, "{yes}");
        let before = match open {
            true => Ok(vec!["First".to_owned()]),
            false => none.clone(),
        };
        assert_eq!(shop.heard(w.bob_agent, &issue).await, before);
        let new = asks.iter().find(|a| a["state"] == "pending").unwrap();
        w.ok(
            shop.ada,
            "request.answer",
            answer(new, "The conversation too"),
        )
        .await;
        let after = shop.heard(w.bob_agent, &issue).await.unwrap();
        assert_eq!(after.last().unwrap(), "Second");
        assert_eq!(after.len(), 1 + usize::from(open), "{yes}");
    }
}

/// The files and the notes are with the other one already. The question comes later.
#[tokio::test]
async fn a_question_that_fails_does_not_hold_the_work_back() {
    let shop = Shop::new().await;
    let w = &shop.w;
    let issue = shop.at_work().await;
    shop.speaks(w.ada_agent, &issue, &["First"]).await.unwrap();
    let name = format!("no_share_{}", w.ws.simple());
    let broken = format!(
        "CREATE FUNCTION {name}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE 'broken'; END $$;
         CREATE TRIGGER {name} BEFORE INSERT ON talk_shares FOR EACH ROW WHEN (NEW.workspace_id='{}') EXECUTE FUNCTION {name}()",
        w.ws
    );
    sqlx::raw_sql(&broken).execute(&w.admin).await.unwrap();
    shop.to_bob(&issue).await;
    assert_eq!(shop.status(&issue).await, "todo");
    let run = shop.last_run(&issue).await;
    let commit: Option<String> = sqlx::query_scalar("SELECT commit FROM runs WHERE id=$1")
        .bind(run)
        .fetch_one(&w.admin)
        .await
        .unwrap();
    assert_eq!(commit.as_deref(), Some(COMMIT));
    assert!(shop.shares(&issue).await.is_empty());
    assert_eq!(
        shop.heard(w.bob_agent, &issue).await,
        Err(ErrorCode::NotFound)
    );
    let whole = format!("DROP TRIGGER {name} ON talk_shares; DROP FUNCTION {name}()");
    sqlx::raw_sql(&whole).execute(&w.admin).await.unwrap();
    for _ in 0..2 {
        w.core_sweep().await;
        assert_eq!(shop.shares(&issue).await.len(), 1);
    }
}

/// The new one hears up to when the conversation goes, if its end is missing.
#[tokio::test]
async fn an_old_end_of_a_conversation_is_named() {
    let shop = Shop::new().await;
    let (w, other) = (&shop.w, shop.other().await);
    let issue = shop.at_work().await;
    let id: Id = s(&issue["id"]).parse().unwrap();
    shop.speaks(w.ada_agent, &issue, &["First"]).await.unwrap();
    shop.gives_up(w.ada_agent, &issue, other).await;
    let work = shop.asks(other, None).await.unwrap();
    let task = work.issues.into_iter().find(|t| t.id == id).unwrap();
    let last: zack_proto::Time = sqlx::query_scalar(
        "SELECT t.updated_at FROM talks t JOIN runs r ON r.id=t.run_id WHERE r.issue_id=$1",
    )
    .bind(id)
    .fetch_one(&w.admin)
    .await
    .unwrap();
    assert_eq!(task.talk.unwrap().until, Some(last));
}

/// The way that a server for one workspace goes, when nothing else is due.
#[tokio::test]
async fn a_conversation_goes_a_month_after_the_issue_was_closed() {
    let shop = Shop::new().await;
    let w = &shop.w;
    let mut all = vec![];
    for (closed, days) in [(true, 31), (true, 29), (false, 31), (false, 29)] {
        let issue = shop.at_work().await;
        shop.speaks(w.ada_agent, &issue, &["First"]).await.unwrap();
        shop.to_bob(&issue).await;
        assert_eq!(shop.shares(&issue).await.len(), 1);
        let id: Id = s(&issue["id"]).parse().unwrap();
        if closed {
            w.to(shop.ada, &issue, "canceled").await;
            // Only the last close counts, not what was changed after it.
            let back = "UPDATE audit_events SET created_at=now()-make_interval(days=>$2) WHERE subjects[1]='issue:'||$1::text";
            let done = sqlx::query(back).bind(id).bind(days);
            assert!(done.execute(&w.admin).await.unwrap().rows_affected() > 0);
        } else {
            let back = "UPDATE issues SET archived_at=now()-make_interval(days=>$2) WHERE id=$1";
            let done = sqlx::query(back).bind(id).bind(days);
            done.execute(&w.admin).await.unwrap();
        }
        all.push((id, days));
    }
    w.core_sweep().await;
    for (id, days) in all {
        for table in ["talks", "talk_shares"] {
            let count = format!(
                "SELECT count(*) FROM {table} t JOIN runs r ON r.id=t.run_id WHERE r.issue_id=$1"
            );
            let count: i64 = sqlx::query_scalar(&count)
                .bind(id)
                .fetch_one(&w.admin)
                .await
                .unwrap();
            assert_eq!(count, i64::from(days == 29), "{table}");
        }
    }
}

/// A run ends when it leaves or when somebody moves the issue. A person who opens it again later goes
/// on alone, and that brings no older run back.
#[tokio::test]
async fn a_run_that_is_over_never_leaves_again() {
    let shop = Shop::new().await;
    let (w, other) = (&shop.w, shop.other().await);
    for away in ["backlog", "todo", "in_review"] {
        let issue = shop.at_work().await;
        let run = shop.last_run(&issue).await;
        w.to(shop.ada, &issue, away).await;
        w.to(shop.ada, &issue, "in_progress").await;
        assert!(!shop.known(w.ada_agent, &issue).await.mine, "{away}");
        shop.give(shop.ada, &issue, other).await;
        assert!(shop.held(w.ada_agent, &issue).await.is_none(), "{away}");
        let said = shop.says(w.ada_agent, &issue, &run, Some(COMMIT)).await;
        assert_eq!(said, Err(InvalidTransition), "{away}");
        shop.silence().await;
        assert!(!shop.starts_for(other, &issue).await, "{away}");
        assert_eq!(shop.status(&issue).await, "in_progress");
    }
    // One that left already. What it handed over stays as it was.
    let issue = shop.at_work().await;
    let run = shop.last_run(&issue).await;
    shop.moves(w.ada_agent, &issue, other, Some(COMMIT)).await;
    let handed = shop.handed(other, &issue).await;
    w.to(shop.ada, &issue, "in_progress").await;
    assert!(shop.held(w.ada_agent, &issue).await.is_none());
    let said = shop.says(w.ada_agent, &issue, &run, None).await;
    assert_eq!(said, Err(InvalidTransition));
    w.to(shop.ada, &issue, "todo").await;
    assert_eq!(shop.handed(other, &issue).await, handed);
}
#[path = "resume.rs"]
mod resume;

#[tokio::test]
async fn project_keys_travel_with_the_work() {
    let shop = Shop::new().await;
    shop.w
        .sql("UPDATE projects SET prefix='MAR' WHERE workspace_id=$1")
        .await;
    let issue = shop.given().await;
    let work = shop.asks(shop.w.ada_agent, None).await.unwrap();
    let task = work.issues.first().unwrap();
    assert_eq!(task.key.as_deref(), Some("MAR-1"));
    assert_eq!(issue["number"], task.number);
    shop.w
        .sql("UPDATE projects SET prefix='APR' WHERE workspace_id=$1")
        .await;
    let other = shop.w.connect(shop.w.ada_agent.actor).await;
    shop.allow(other).await;
    let work = shop.asks(other, None).await.unwrap();
    let task = serde_json::to_value(&work.issues[0]).unwrap();
    assert_eq!(task["key"], "APR-1");
    assert_eq!(task["aliases"], json!(["APR-1", "MAR-1"]));
}
