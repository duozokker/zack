//! Putting records away through the doors people and agents use.
use super::*;

fn key() -> String {
    format!("records-{}", Id::new_v4())
}

#[tokio::test]
async fn a_refused_archive_names_the_open_question() {
    let lab = Lab::new().await;
    let (owner, cookie) = lab.owner().await;
    let person = lab.connect(&cookie, "Zack for Mac", "zack-app").await;
    let agent = lab.connect(&cookie, "Codex", "zack-cli").await;
    let id = Id::new_v4();
    let create = json!({"id":id,"mode":"commit","fields":{"title":"Colors"}});
    let made = person.op(&lab, "issue.create", create, &key()).await;
    let number = made.is(200).json()["data"]["value"]["number"].clone();
    let ask = json!({"id":Id::new_v4(),"to":owner,"issue":id,"question":"Blue?","fallback":"Blue",
        "deadline":chrono::Utc::now()+chrono::Duration::hours(2)});
    let asked = agent.op(&lab, "request.ask", ask, &key()).await;
    let asked = asked.is(200).json()["data"].clone();

    let archive = |rev: &str, on: bool| json!({"id":id,"expected":rev,"patch":{"archived":on}});
    let refused = person
        .op(&lab, "issue.update", archive("1", true), &key())
        .await;
    let error = refused.is(409).json()["error"].clone();
    assert_eq!(error["code"], "invalid_transition");
    let sentence = format!("Answer the question on Z-{number} first.");
    assert_eq!(error["message"], sentence);
    // Another refusal of the same operation does not blame the question.
    let renew = json!({"id":id,"expected":"1","patch":{"renew_backlog":true}});
    let refused = person.op(&lab, "issue.update", renew, &key()).await;
    assert_ne!(refused.is(409).json()["error"]["message"], sentence);

    let answer =
        json!({"id":asked["id"],"expected":asked["rev"],"reply":{"type":"answer","text":"Red"}});
    person
        .op(&lab, "request.answer", answer, &key())
        .await
        .is(200);
    agent
        .op(&lab, "issue.update", archive("1", true), &key())
        .await
        .is(403);
    let gone = person
        .op(&lab, "issue.update", archive("1", true), &key())
        .await;
    assert_eq!(gone.is(200).json()["data"]["value"]["archived"], true);
    let list = json!({"archived":true});
    let list = person
        .op(&lab, "issue.list", list, &key())
        .await
        .is(200)
        .json();
    assert_eq!(list["data"]["items"][0]["title"], "Colors");
    person
        .op(&lab, "issue.update", archive("2", false), &key())
        .await
        .is(200);
}

#[tokio::test]
async fn a_label_that_lost_its_name_says_so() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let person = lab.connect(&cookie, "Zack for Mac", "zack-app").await;
    let save = |id: Id, rev: &str, archived: Option<bool>| {
        let mut input = json!({"id":id,"expected":rev,"name":"bug","color":"red"});
        if let Some(archived) = archived {
            input["archived"] = archived.into();
        }
        input
    };
    let (first, second) = (Id::new_v4(), Id::new_v4());
    for input in [
        save(first, "0", None),
        save(first, "1", Some(true)),
        save(second, "0", None),
    ] {
        person.op(&lab, "label.save", input, &key()).await.is(200);
    }
    let subject = json!({"subject":format!("label:{first}"),"limit":1});
    let events = person.op(&lab, "event.list", subject, &key()).await;
    let event = events.is(200).json()["data"]["items"][0]["id"].clone();
    for (op, input) in [
        ("label.save", save(first, "2", Some(false))),
        ("event.undo", json!({"event_id":event})),
        ("label.save", save(Id::new_v4(), "0", None)),
    ] {
        let refused = person.op(&lab, op, input, &key()).await;
        let error = refused.is(400).json()["error"].clone();
        assert_eq!(
            error["message"], "Another label already has this name.",
            "{op}"
        );
    }
}
