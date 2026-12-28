//! What the window writes about contacts, against the real server and its database.
use super::*;
use zack_app::{
    state::{Act, State, ToastAct, contacts::ContactAct},
    sync, views,
};

type Window = rune::Runtime<State>;

pub(super) async fn window(stack: &Stack, home: &Temp) -> Window {
    let (key, tokens) = stack.desktop().await;
    let login = sync::Login {
        origin: stack.origin.clone(),
        token: text(&tokens["access_token"]).into(),
        key: Some(key),
        profile: None,
    };
    let handle = sync::start(login, Some(home.0.join("replica.sqlite3")), || {}).unwrap();
    Window::new(
        State::live(handle),
        views::view,
        (1440., 900.),
        rune::Env::new(true, 1.),
    )
}
/// Runs the window until `ready`. A write that the server refuses fails at once.
pub(super) async fn until(ui: &mut Window, what: &str, ready: impl AsyncFn(&State) -> bool) {
    let end = Instant::now() + Duration::from_secs(25);
    loop {
        ui.update(|s, tx| {
            s.poll(0., tx);
        });
        if ready(&ui.state).await {
            return;
        }
        let toast = ui.state.toast.as_ref();
        assert!(
            Instant::now() < end && !toast.is_some_and(|t| matches!(t.act, ToastAct::Retry(_))),
            "{what}: {toast:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn contacts_reach_a_project_that_is_no_product() {
    let stack = Stack::new().await;
    let home = Temp::new();
    let project = Id::new_v4();
    stack
        .op(
            "project.save",
            json!({"id": project, "expected": "0", "name": "Fair", "slug": "fair",
                "tier": "firma", "health": "unknown", "archived": false}),
        )
        .await;
    let mut ui = window(&stack, &home).await;
    until(&mut ui, "the project", async |s| {
        s.db.project("fair").is_some() && !s.db.me.is_empty()
    })
    .await;
    // One act of the window, then until the database says `n`.
    macro_rules! act {
        ($a:expr, $sql:expr, $n:expr) => {{
            let act = $a;
            let what = format!("{act:?}");
            ui.state.apply(Act::Contact(act));
            until(&mut ui, &what, async |_| stack.count($sql).await == $n).await;
        }};
    }
    let shown = async |id: &str| {
        let all = stack.op("contact.list", json!({"id": id})).await;
        all["items"][0].clone()
    };

    ui.state.apply(Act::OpenProject("fair".into()));
    ui.state.contacts.add.text = "Anna Berg, anna@example.com, met at a fair\nBen Ray".into();
    act!(
        ContactAct::Add,
        "SELECT count(*) FROM contacts c LEFT JOIN contact_notes n ON n.contact_id=c.id \
         WHERE c.workspace_id=$1 AND (c.name='Ben Ray' OR n.text='met at a fair')",
        2
    );
    until(&mut ui, "both here", async |s| {
        s.db.contacts.iter().all(|c| c.remote.is_some())
    })
    .await;
    let anna = ui.state.db.contacts.iter().find(|c| c.name == "Anna Berg");
    let anna = anna.unwrap().id.clone();
    ui.state.apply(Act::Contact(ContactAct::Open(anna.clone())));

    // The next step becomes an issue, here without a side.
    ui.state.contacts.step.text = "Send the offer tomorrow".into();
    act!(
        ContactAct::SaveStep,
        "SELECT count(*) FROM contacts c JOIN issues i ON i.id=c.next_id AND i.project_id=c.project_id \
         WHERE c.workspace_id=$1 AND i.title='Anna Berg: Send the offer' AND i.side IS NULL",
        1
    );

    // A colleague names the company while the number is typed here. Both stay.
    ui.state.contacts.phone.text = "+49 30 123456".into();
    let mut theirs = shown(&anna).await["contact"].clone();
    theirs["company"] = json!("Example GmbH");
    theirs["expected"] = theirs["rev"].take();
    let fields = theirs.as_object_mut().unwrap();
    fields.retain(|k, _| k != "rev" && k != "creator");
    stack.op("contact.save", theirs).await;
    until(&mut ui, "their company", async |s| {
        s.db.contact(&anna)
            .is_some_and(|c| c.company == "Example GmbH")
    })
    .await;
    assert_eq!(ui.state.contacts.company.text, "Example GmbH");
    assert_eq!(ui.state.contacts.phone.text, "+49 30 123456");
    act!(
        ContactAct::Close,
        "SELECT count(*) FROM contacts WHERE workspace_id=$1 AND company='Example GmbH' \
         AND phone='+49 30 123456' AND email='anna@example.com' AND next_id IS NOT NULL",
        1
    );

    // A note is corrected, removed and brought back.
    ui.state.apply(Act::Contact(ContactAct::Open(anna.clone())));
    let note = ui.state.db.contact(&anna).unwrap().notes[0].id.clone();
    ui.state
        .apply(Act::Contact(ContactAct::FixNote(note.clone())));
    ui.state.contacts.words.text = "Met at the fair in Berlin".into();
    act!(
        ContactAct::Close,
        "SELECT count(*) FROM contact_notes WHERE workspace_id=$1 AND text='Met at the fair in Berlin'",
        1
    );
    until(&mut ui, "the new words", async |s| {
        s.db.contact(&anna).unwrap().notes[0].rev == "2"
    })
    .await;
    ui.state.apply(Act::Contact(ContactAct::Open(anna.clone())));
    const LIVE: &str =
        "SELECT count(*) FROM contact_notes WHERE workspace_id=$1 AND archived_at IS NULL";
    act!(ContactAct::RemoveNote(note), LIVE, 0);
    ui.state.apply(Act::Undo { sure: true });
    until(&mut ui, "the note again", async |s| {
        stack.count(LIVE).await == 1 && s.db.contact(&anna).unwrap().notes.len() == 1
    })
    .await;
    assert_eq!(
        ui.state.db.contact(&anna).unwrap().notes[0].text,
        "Met at the fair in Berlin"
    );
}
