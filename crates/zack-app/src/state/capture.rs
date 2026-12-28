//! New issues: the dialog, dates as words, the global shortcut.
use super::*;
use crate::actions::{On, Row};

/// Fields of the New issue and New project dialogs.
#[derive(Clone, Debug)]
pub struct Draft {
    /// The refused issue this one is made from. It goes once this one is on disk.
    pub(super) replaces: Option<String>,
    pub title: TextEdit,
    pub desc: TextEdit,
    pub project: String,
    pub prio: u8,
    pub who: String,
    pub lead: String,
    pub target: String,
}

pub(super) fn draft() -> Draft {
    Draft {
        replaces: None,
        title: TextEdit::default(),
        desc: TextEdit::default(),
        project: String::new(),
        prio: 2,
        who: String::new(),
        lead: String::new(),
        target: String::new(),
    }
}

/// Every action of this part. `Act::Capture` carries it.
#[derive(Clone, Debug)]
pub enum Do {
    /// Create what the dialog holds and keep it open for the next one.
    CreateMore,
}
/// What this part remembers while the window is open.
#[derive(Clone, Debug, Default)]
pub struct Local {}

/// The rows for right-click, Cmd K and keys.
pub fn rows(_: &State, _: &On) -> Vec<Row> {
    vec![]
}
/// Extra rows of the collection choice in the Add key sheet.
pub fn key_rows(_: &State) -> Vec<Row> {
    vec![]
}

impl State {
    pub(super) fn capture(&mut self, act: Do) {
        match act {
            Do::CreateMore => self.create_issue(),
        }
    }
    /// The fields of a refused issue that only this part knows.
    pub(super) fn refused_issue(&self, _: &Value, _: &mut Draft) {}

    pub(super) fn new_issue(&mut self, title: String) {
        if title.is_empty()
            && let Some(draft) = self.refused_drafts.pop()
        {
            self.draft = draft;
            self.ov = Some(Overlay::NewIssue);
            return;
        }
        self.draft = draft();
        self.draft.title = TextEdit::new(title);
        self.draft.project = self
            .proj
            .clone()
            .or_else(|| self.db.active().next().map(|p| p.id.clone()))
            .unwrap_or_default();
        self.draft.who = self.db.me.clone();
        self.ov = Some(Overlay::NewIssue);
    }
    pub(super) fn create_issue(&mut self) {
        let d = self.draft.clone();
        let title = d.title.text.trim().to_string();
        if title.is_empty() {
            return;
        }
        self.ov = None;
        self.seq += 1;
        let id = if self.live.is_some() {
            format!("New {}", self.seq)
        } else {
            format!("Z-{}", self.seq)
        };
        let desc = d.desc.text.trim().to_string();
        let issue = Issue {
            project: d.project.clone(),
            prio: d.prio,
            who: d.who.clone(),
            up: "now".into(),
            desc: if desc.is_empty() {
                "No details yet.".into()
            } else {
                desc.clone()
            },
            side: self.side,
            ..Issue::new(&id, &title, Stored::Todo)
        };
        let msg = if self.live.is_some() {
            "Issue added locally".into()
        } else {
            format!("{id} created")
        };
        self.change(msg, |db| db.issues.insert(0, issue));
        self.cur = id;
        let mut fields = json!({
            "title": title, "body": desc, "project": self.project_id(&d.project),
            "priority": PRIORITY_WIRE[d.prio as usize], "assignee": self.person_id(&d.who),
        });
        // Unlike a patch, absent create fields must be omitted.
        fields.as_object_mut().unwrap().retain(|_, v| !v.is_null());
        let input =
            json!({"id": uuid::Uuid::new_v4(), "mode": zack_proto::Mode::Commit, "fields": fields});
        self.send("issue.create", None, input);
    }
}
