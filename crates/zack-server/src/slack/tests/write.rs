use super::*;

fn open(msg: &Value) -> Value {
    let button = msg["blocks"][1]["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["action_id"] == "zack.write")
        .unwrap();
    assert_eq!(button["text"]["text"], "Write an answer");
    json!({"type":"block_actions","team":{"id":"T1"},"user":{"id":"UA"},
        "channel":{"id":msg["channel"]},"container":{"message_ts":msg["ts"]},"trigger_id":"trigger",
        "actions":[{"action_ts":"4","action_id":"zack.write","value":button["value"]}]})
}

async fn interact(l: &Lab, payload: &Value) -> (StatusCode, Value) {
    l.signed("/api/slack/actions", json!({"payload":payload.to_string()}))
        .await
}

async fn compose(l: &Lab, msg: &Value, text: &str) -> Value {
    let button = open(msg);
    assert_eq!(interact(l, &button).await.0, 200);
    assert_eq!(interact(l, &button).await.0, 200);
    let f = l.fake.lock().unwrap();
    assert_eq!(f.views.len(), 1);
    assert_eq!(f.views[0]["trigger_id"], "trigger");
    let view = &f.views[0]["view"];
    assert_eq!(view["type"], "modal");
    assert_eq!(view["blocks"].as_array().unwrap().len(), 1);
    let block = &view["blocks"][0];
    assert_eq!(block["element"]["type"], "plain_text_input");
    json!({"type":"view_submission","team":{"id":"T1"},"user":{"id":"UA"},
        "view":{"id":"V1","callback_id":view["callback_id"],"private_metadata":view["private_metadata"],
          "state":{"values":{(block["block_id"].as_str().unwrap()):{(block["element"]["action_id"].as_str().unwrap()):{"value":text}}}}}})
}

#[tokio::test]
async fn written_answer_survives_an_outage_only_once_and_wakes_the_agent() {
    let l = setup().await;
    let id = l.ask().await;
    let msg = l.last().await;
    let since: i64 = sqlx::query_scalar("SELECT sync_seq FROM workspaces WHERE id=$1")
        .bind(l.ws)
        .fetch_one(&l.db)
        .await
        .unwrap();
    let text = "Freitag statt heute.\nBitte nach 15 Uhr.";
    let submission = compose(&l, &msg, text).await;
    l.fake.lock().unwrap().fail_member = true;
    for _ in 0..2 {
        let (status, reply) = interact(&l, &submission).await;
        assert_eq!(status, 200);
        assert_eq!(reply["response_action"], "clear");
    }
    let pending:String=sqlx::query_scalar("SELECT safe_payload::text FROM connector_deliveries WHERE workspace_id=$1 AND state='pending'")
        .bind(l.ws).fetch_one(&l.db).await.unwrap();
    assert!(!pending.contains("Freitag"));
    l.sql("UPDATE connector_deliveries SET slack_next_attempt=now() WHERE workspace_id=$1")
        .await;
    webhooks::recover_answer(&l.app, l.ws).await.unwrap();
    l.drain().await;
    let answers:Vec<String>=sqlx::query_scalar("SELECT reply->>'text' FROM request_messages WHERE workspace_id=$1 AND request_id=$2 AND reply->>'type'='answer'")
        .bind(l.ws).bind(id).fetch_all(&l.db).await.unwrap();
    assert_eq!(answers, [text]);
    let wake = l
        .op(
            l.agent,
            "request.wait",
            json!({"since":since.to_string(),"id":id,"seconds":0}),
        )
        .await;
    assert_eq!(wake["current"]["text"], text);
    assert_eq!(wake["items"].as_array().unwrap().len(), 1);
    let f = l.fake.lock().unwrap();
    assert_eq!(f.edits.len(), 1);
    assert_eq!(f.edits[0]["ts"], msg["ts"]);
    assert!(!f.edits[0].to_string().contains("zack.write"));
    assert!(!f.edits[0].to_string().contains("Freitag"));
}

#[tokio::test]
async fn written_answer_checks_the_target_card_and_live_revision() {
    let l = setup().await;
    l.ask().await;
    let msg = l.last().await;
    let mut button = open(&msg);
    button["user"]["id"] = json!("UB");
    assert_eq!(interact(&l, &button).await.0, 403);
    assert!(l.fake.lock().unwrap().views.is_empty());
    let submission = compose(&l, &msg, "A different answer").await;
    for (field, bad) in [
        ("/user/id", "UB"),
        ("/team/id", "T2"),
        ("/view/private_metadata", "invalid"),
    ] {
        let mut other = submission.clone();
        *other.pointer_mut(field).unwrap() = json!(bad);
        assert_eq!(interact(&l, &other).await.0, 403);
    }
    let mut blank = submission.clone();
    blank["view"]["state"]["values"]["answer"]["text"]["value"] = json!("  ");
    assert_eq!(interact(&l, &blank).await.1["response_action"], "errors");
    assert_eq!(l.press(&msg, "UA", "5").await.1["status"], "answered");
    assert_eq!(
        interact(&l, &submission).await.1["response_action"],
        "errors"
    );
    let answer: String =
        sqlx::query_scalar("SELECT outcome->>'text' FROM requests WHERE workspace_id=$1")
            .bind(l.ws)
            .fetch_one(&l.db)
            .await
            .unwrap();
    assert_eq!(answer, "Yes");
}

#[tokio::test]
async fn privacy_change_while_typing_denies_the_answer_and_future_windows() {
    let l = setup().await;
    let issue = l.issue(l.a.actor).await;
    l.op(l.agent,"request.ask",json!({"id":Id::new_v4(),"issue":issue,"to":l.a.actor,"question":"Proceed?","deadline":soon()})).await;
    let msg = l.last().await;
    let submission = compose(&l, &msg, "Private").await;
    l.sql("UPDATE connections SET scopes=ARRAY['private'] WHERE workspace_id=$1")
        .await;
    l.op(
        l.a,
        "issue.update",
        json!({"id":issue,"expected":"1","patch":{"scope":"private"}}),
    )
    .await;
    assert_eq!(interact(&l, &submission).await.0, 403);
    assert_eq!(interact(&l, &open(&msg)).await.0, 403);
    assert_eq!(l.fake.lock().unwrap().views.len(), 1);
    l.drain().await;
    assert!(
        l.fake
            .lock()
            .unwrap()
            .edits
            .iter()
            .all(|edit| !edit.to_string().contains("zack.write"))
    );
}

#[tokio::test]
async fn question_without_choices_takes_a_written_answer() {
    let l = setup().await;
    l.op(
        l.agent,
        "request.ask",
        json!({"id":Id::new_v4(),"to":l.a.actor,"question":"What next?","deadline":soon()}),
    )
    .await;
    let msg = l.last().await;
    let payload = compose(&l, &msg, "Order tomorrow").await;
    let (code, reply) = interact(&l, &payload).await;
    assert_eq!(code, 200);
    assert_eq!(reply["response_action"], "clear");
    let stored:(String,bool)=sqlx::query_as(
        "SELECT r.outcome->>'text',d.safe_payload->'tap' ? 'sealed' FROM requests r
           JOIN connector_deliveries d ON d.workspace_id=r.workspace_id AND d.safe_payload->>'type'='answer'
           WHERE r.workspace_id=$1 AND d.state='processed'"
    ).bind(l.ws).fetch_one(&l.db).await.unwrap();
    assert_eq!(stored, ("Order tomorrow".to_owned(), false));
}

#[tokio::test]
async fn a_notice_can_only_be_answered_in_the_original_window() {
    let l = setup().await;
    l.op(l.agent,"request.ask",json!({"id":Id::new_v4(),"to":l.a.actor,"question":"Answer on your laptop","notice":true,"deadline":soon()})).await;
    let msg = l.last().await;
    let buttons = msg["blocks"][1]["elements"].as_array().unwrap();
    assert_eq!(buttons.len(), 1);
    assert_eq!(buttons[0]["action_id"], "zack.open");
}
