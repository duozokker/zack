//! What goes out after a write came back refused, and while evidence is being asked for.
use super::*;
use crate::store::Pending;
use crate::sync::fake::{self, Wire};
use crate::views;
use rune::{Env, Runtime};
use serde_json::{Value, json};

const URGENT: &str = "00000000-0000-4000-8000-0000000000aa";
const GONE: &str = "00000000-0000-4000-8000-0000000000bb";
const HOME: &str = "00000000-0000-4000-8000-0000000000cc";

struct Ui {
    rt: Runtime<State>,
    wire: Wire,
}
impl Ui {
    /// The demo workspace behind a wire. It has one label and one project the server knows.
    fn new(agent: bool) -> Self {
        let (handle, wire) = fake::handle();
        let mut state = State::mock();
        state.live = Some(handle);
        state.db.label_ids.insert("Urgent".into(), URGENT.into());
        state.db.projects[0].remote = Some(Remote {
            id: HOME.into(),
            rev: "1".into(),
        });
        if agent {
            let me = state.db.who.iter().find(|w| !w.human);
            state.db.me = me.expect("an agent in the demo").id.clone();
        }
        let env = Env::new(true, 1.0);
        let mut rt = Runtime::new(state, views::view, (1440.0, 900.0), env);
        rt.frame(0.0);
        Self { rt, wire }
    }
    fn run(&mut self, act: Act) {
        self.rt.update(|s, tx| s.run(act, tx));
        self.rt.frame(1.0 / 60.0);
    }
    fn refuse(&mut self, input: Value) {
        self.wire.refuse(Pending {
            key: "refused".into(),
            op: "issue.create".into(),
            input,
            base_rev: "0".into(),
        });
        self.rt.update(|s, tx| {
            s.poll(1.0, tx);
        });
        self.rt.frame(1.0 / 60.0);
        assert!(self.wire.sent().is_empty(), "nothing goes by itself");
    }
    fn state(&mut self) -> &mut State {
        &mut self.rt.state
    }
    /// The one write that went out: its fields, evidence and what it replaces.
    fn sent(&mut self) -> (Value, Value, Option<String>) {
        let mut all = self.wire.sent();
        assert_eq!(all.len(), 1, "{all:?}");
        let (write, replaces) = all.remove(0);
        assert_eq!(write.op, "issue.create");
        let input = write.input;
        (input["fields"].clone(), input["evidence"].clone(), replaces)
    }
}

fn old(scope: Option<&str>, evidence: bool) -> Value {
    let mut input = json!({"id": "kept", "mode": "commit", "fields": {
        "title": "Salary talk", "project": HOME, "labels": [URGENT, GONE],
    }});
    if let Some(scope) = scope {
        input["fields"]["scope"] = json!(scope);
    }
    if evidence {
        input["evidence"] = json!({"note": "Asked for it", "source_ref": "Z-1"});
    }
    input
}

#[test]
fn a_refused_issue_without_an_audience_is_asked_about_and_keeps_its_labels() {
    for (answer, scope) in [(true, "private"), (false, "workspace")] {
        let mut ui = Ui::new(false);
        ui.refuse(old(None, false));
        assert!(matches!(ui.state().ov, Some(Overlay::NewIssue)));
        ui.run(Act::Create);
        assert!(ui.wire.sent().is_empty(), "not before the answer");
        ui.run(Act::Capture(Do::Visible(answer)));
        ui.run(Act::Create);
        let (fields, _, replaces) = ui.sent();
        assert_eq!(fields["scope"], scope);
        // Also the one this device has no name for.
        assert_eq!(fields["labels"], json!([URGENT, GONE]));
        assert_eq!(fields["project"], HOME);
        assert_eq!(replaces.as_deref(), Some("refused"));
    }
}

#[test]
fn an_agents_refused_issue_without_an_audience_never_skips_the_question() {
    let mut ui = Ui::new(true);
    ui.refuse(old(None, true));
    assert!(matches!(ui.state().ov, Some(Overlay::NewIssue)));
    ui.run(Act::Capture(Do::Visible(true)));
    ui.run(Act::Create);
    assert!(matches!(ui.state().ov, Some(Overlay::Evidence)));
    // Source and note are still there, also after going back once.
    ui.run(Act::CloseOverlay);
    assert!(matches!(ui.state().ov, Some(Overlay::NewIssue)));
    ui.run(Act::Create);
    assert_eq!(ui.state().evidence.text, "Asked for it");
    ui.run(Act::SubmitEvidence);
    let (fields, evidence, replaces) = ui.sent();
    assert_eq!(fields["scope"], "private");
    assert_eq!(fields["labels"], json!([URGENT, GONE]));
    assert_eq!(
        evidence,
        json!({"note": "Asked for it", "source_ref": "Z-1"})
    );
    assert_eq!(replaces.as_deref(), Some("refused"));
}

#[test]
fn an_agents_refused_issue_with_an_audience_goes_out_as_it_was() {
    // Sent from the evidence question, or edited after closing it.
    for close in [false, true] {
        let mut ui = Ui::new(true);
        ui.refuse(old(Some("private"), true));
        assert!(matches!(ui.state().ov, Some(Overlay::Evidence)));
        if close {
            ui.run(Act::CloseOverlay);
            ui.run(Act::Create);
        }
        ui.run(Act::SubmitEvidence);
        let (fields, evidence, replaces) = ui.sent();
        assert_eq!(fields["scope"], "private");
        assert_eq!(fields["labels"], json!([URGENT, GONE]));
        assert_eq!(evidence["note"], "Asked for it");
        assert_eq!(replaces.as_deref(), Some("refused"));
    }
}

#[test]
fn the_form_stays_until_its_evidence_is_sent() {
    let mut ui = Ui::new(true);
    ui.run(Act::New("Lock the door".into()));
    ui.run(Act::Capture(Do::CreateMore));
    assert!(matches!(ui.state().ov, Some(Overlay::Evidence)));
    ui.run(Act::CloseOverlay);
    assert!(matches!(ui.state().ov, Some(Overlay::NewIssue)));
    assert_eq!(ui.state().draft.title.text, "Lock the door");
    ui.run(Act::Capture(Do::CreateMore));
    ui.state().source_ref = TextEdit::new("Z-1");
    ui.state().evidence = TextEdit::new("Asked for it");
    ui.run(Act::SubmitEvidence);
    assert_eq!(ui.sent().0["title"], "Lock the door");
    // Now the dialog makes room for the next one.
    assert!(matches!(ui.state().ov, Some(Overlay::NewIssue)));
    assert!(ui.state().draft.title.text.is_empty());

    ui.run(Act::CloseOverlay);
    ui.run(Act::Capture(Do::Open));
    ui.state().capture.text = TextEdit::new("Call the printer");
    ui.run(Act::Capture(Do::Save));
    assert!(matches!(ui.state().ov, Some(Overlay::Evidence)));
    ui.run(Act::CloseOverlay);
    assert!(matches!(ui.state().ov, Some(Overlay::Capture)));
    assert_eq!(ui.state().capture.text.text, "Call the printer");
    assert!(ui.wire.sent().is_empty());
    ui.run(Act::Capture(Do::Save));
    ui.state().source_ref = TextEdit::new("Z-1");
    ui.state().evidence = TextEdit::new("Asked for it");
    ui.run(Act::SubmitEvidence);
    assert_eq!(ui.sent().0["title"], "Call the printer");
    assert!(ui.state().capture.text.text.is_empty());
}

#[test]
fn an_archived_project_is_private_on_the_chip_and_in_the_write() {
    let mut ui = Ui::new(false);
    let id = ui.state().db.projects[0].id.clone();
    ui.run(Act::Capture(Do::Open));
    ui.run(Act::Capture(Do::Place(id.clone())));
    assert_eq!(ui.state().destination(), id);
    // Archived while the line was open.
    ui.state().db.projects[0].archived = true;
    assert_eq!(ui.state().destination(), "");
    ui.state().capture.text = TextEdit::new("A thought");
    ui.run(Act::Capture(Do::Save));
    let (fields, ..) = ui.sent();
    assert_eq!(fields["scope"], "private");
    assert!(fields.get("project").is_none(), "{fields}");
}
