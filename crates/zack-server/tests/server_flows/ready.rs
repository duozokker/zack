//! What a blocked issue and finished work look like from outside.
use super::*;

async fn op(lab: &Lab, who: &Device, name: &str, input: Value) -> Res {
    who.op(lab, name, input, &format!("ready-{}", Id::new_v4()))
        .await
}
async fn issue(lab: &Lab, who: &Device, fields: Value) -> Value {
    let input = json!({ "id": Id::new_v4(), "mode": "commit", "fields": fields });
    op(lab, who, "issue.create", input).await.is(200).json()["data"]["value"].clone()
}

#[tokio::test]
async fn a_refused_start_never_names_the_hidden_blocker() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let owner = lab.connect(&cookie, "Zack for Mac", "zack-app").await;
    let (_, email) = lab.human("noor", "member").await;
    let cookie = lab.sign_in(&email).await;
    let noor = lab.connect(&cookie, "Zack for Mac", "zack-app").await;
    let secret = json!({ "title": "Quiet acquisition", "scope": "private" });
    let secret = issue(&lab, &owner, secret).await;
    let task = issue(&lab, &owner, json!({ "title": "Task" })).await;
    let edge = json!({ "id": secret["id"], "expected": secret["rev"], "to": task["id"], "relation": "blocks", "remove": false });
    op(&lab, &owner, "issue.relate", edge).await.is(200);

    let start = json!({ "id": task["id"], "expected": task["rev"], "status": "in_progress" });
    let refused = op(&lab, &noor, "issue.transition", start).await;
    let error = refused.is(409).json()["error"].clone();
    assert_eq!(error["message"], "Another open issue blocks this one.");
    let text = error.to_string();
    assert!(!text.contains("Quiet") && !text.contains(secret["id"].as_str().unwrap()));
}

#[tokio::test]
async fn the_front_page_lists_finished_work_for_its_person() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let owner = lab.connect(&cookie, "Zack for Mac", "zack-app").await;
    let (_, email) = lab.human("noor", "member").await;
    let other = lab.sign_in(&email).await;
    let task = issue(&lab, &owner, json!({ "title": "Refund flow" })).await;
    let shown = async |cookie: &str| {
        let page = lab.get("/", cookie).await.is(200).body;
        page.contains("Finished work") && page.contains("Refund flow")
    };
    assert!(!shown(&cookie).await);
    let done = json!({ "id": task["id"], "expected": task["rev"], "status": "in_review" });
    op(&lab, &owner, "issue.transition", done).await.is(200);
    assert!(shown(&cookie).await);
    assert!(!shown(&other).await, "it waits for somebody else");
}
