//! Corrections keep the revision that was on screen when the writer started.
use super::*;

#[derive(Default)]
pub(crate) struct Revision {
    pub text: TextEdit,
    rev: String,
    seen: sync::Seen,
}

impl State {
    pub(crate) fn can_edit_comments(&self) -> bool {
        self.db.comment_edit
    }

    fn own_comment(&self, id: &str) -> Option<&Activity> {
        let issue = self.db.issue(self.open.as_ref()?)?;
        issue
            .act
            .iter()
            .find(|a| a.comment.as_ref().is_some_and(|c| c.id == id))
    }

    pub(super) fn follow_comments(&mut self, db: &Db) {
        if !self.revisions.is_empty()
            && let Some(issue) = self.open.as_ref().and_then(|id| db.issue(id))
            && self.revisions.keys().any(|id| {
                self.own_comment(id).is_some()
                    && !issue
                        .act
                        .iter()
                        .any(|a| a.comment.as_ref().is_some_and(|c| c.id == *id))
            })
        {
            self.warn(t!("edit.withdrawn"), ToastAct::None);
        }
    }

    pub(super) fn revise(&mut self, id: String) {
        if !self.can_edit_comments() {
            return;
        }
        let Some(a) = self.own_comment(&id) else {
            return;
        };
        let Some(live) = &self.live else { return };
        let edit = Revision {
            text: TextEdit::new(&a.text),
            rev: a.comment.as_ref().unwrap().rev.clone(),
            seen: live.seen("comment.edit", &id),
        };
        self.revisions.entry(id).or_insert(edit);
    }

    pub(super) fn save_comment(&mut self, id: &str) {
        let Some(a) = self.own_comment(id) else {
            return;
        };
        let Some(edit) = self.revisions.get(id) else {
            return;
        };
        let body = edit.text.text.clone();
        if body.trim().is_empty() || body.chars().count() > 4_000 {
            return self.warn(t!("edit.length"), ToastAct::None);
        }
        if body == a.text {
            self.revisions.remove(id);
            return;
        }
        let edit = self.revisions.remove(id).unwrap();
        let remote = Remote {
            id: id.into(),
            rev: edit.rev,
        };
        let issue = self.open.clone().unwrap();
        self.finally(|db| {
            if let Some(i) = db.issue_mut(&issue)
                && let Some(a) = i
                    .act
                    .iter_mut()
                    .find(|a| a.comment.as_ref().is_some_and(|c| c.id == id))
            {
                a.text.clone_from(&body);
            }
        });
        self.send_seen(
            "comment.edit",
            Some(remote),
            json!({"body":body}),
            Some(edit.seen),
        );
    }

    pub(super) fn revision_drafts(&self) -> Value {
        let mut drafts = json!({});
        for (id, edit) in &self.revisions {
            drafts[id] = json!({"rev":edit.rev,"body":edit.text.text,"seen":edit.seen.written()});
        }
        drafts
    }

    pub(super) fn restore_revisions(&mut self, drafts: &Value) {
        for (id, draft) in drafts.as_object().into_iter().flatten() {
            let (Some(rev), Some(body)) = (draft["rev"].as_str(), draft["body"].as_str()) else {
                continue;
            };
            self.revisions
                .entry(id.clone())
                .or_insert_with(|| Revision {
                    text: TextEdit::new(body),
                    rev: rev.into(),
                    seen: sync::Seen::waited(&draft["seen"]),
                });
        }
    }
}
