use crate::i18n::messages;
use crate::{
    State, Submitted,
    api::{Edit, Field, InboxAction, InboxKind, Status, Undo},
    task_detail::Write,
};
use rune::Tx;

#[derive(Default)]
pub struct Activity {
    /// Undo receipts, oldest first, each with an id so a finished undo settles the receipt
    /// it was started for even when newer ones were added meanwhile.
    undo: Vec<(u64, Undo)>,
    next: u64,
    /// The receipt whose undo is on its way.
    running: Option<u64>,
    pub notice: Option<(String, bool)>,
    notice_receipt: Option<u64>,
    notice_until: Option<f64>,
    error: Option<(String, f64)>,
}

impl Edit {
    pub fn undo_caption(&self, by_agent: bool) -> Option<String> {
        let (num, action) = match self {
            Self::Area(_, name, enabled) => {
                return Some(if *enabled { messages::settings_area_on(name) } else { messages::settings_area_off(name) });
            }

            Self::Status(task, status, _) => (
                task.num,
                match task.status_after_change(*status, by_agent) {
                    Status::Done => messages::labels_status_done(),
                    Status::Doing => messages::desktop_activity_started(),
                    Status::Backlog => messages::desktop_activity_moved_to_backlog(),
                    Status::Trash => messages::desktop_activity_moved_to_trash(),
                    Status::Review => messages::desktop_activity_sent_for_approval(),
                    Status::Todo if task.status == Status::Doing => messages::desktop_activity_paused(),
                    Status::Todo if task.status == Status::Done => messages::desktop_activity_reopened(),
                    Status::Todo => messages::desktop_activity_moved_to_today(),
                    Status::Draft => messages::labels_status_draft(),
                    Status::Unknown => messages::desktop_activity_status_changed(),
                }
                .into(),
            ),
            Self::Approve(task) => (task.num, messages::desktop_activity_approved().into()),
            Self::Reject(task) => (
                task.num,
                if task.status == Status::Draft {
                    messages::desktop_activity_discarded()
                } else {
                    messages::desktop_activity_handed_back()
                }
                .into(),
            ),
            Self::Claim(task) => (task.num, messages::desktop_activity_claimed().into()),
            Self::Release(task) => (task.num, messages::desktop_activity_returned_to_pinboard().into()),
            Self::Assign(task, assignee) => (
                task.num,
                assignee.as_ref().map_or_else(
                    || messages::desktop_activity_unassigned().into(),
                    |handle| messages::desktop_activity_assigned(handle),
                ),
            ),
            Self::Block(task, _) => (task.num, messages::desktop_activity_blocker_set().into()),
            Self::Unblock(task) => (task.num, messages::desktop_activity_blocker_cleared().into()),
            Self::Update(task, field) => (
                task.num,
                match field {
                    Field::Priority(_) => messages::desktop_activity_priority_changed(),
                    Field::Weight(_) => messages::desktop_activity_weight_changed(),
                    Field::Due(_) => messages::desktop_activity_due_changed(),
                    Field::Project(_) => messages::desktop_activity_project_changed(),
                    Field::Side("sales") => crate::i18n::messages::project_task_side_moved_sales(),
                    Field::Side(_) => crate::i18n::messages::project_task_side_moved_product(),
                }
                .into(),
            ),
            // Where the answer went and what happens next: the one who asked hears it.
            Self::Answer(task, answer) => (task.num, crate::requests::answered_task(task, answer)),
            Self::Comment(task, _) => (task.num, messages::desktop_activity_commented().into()),
            Self::Suggestion(task, _, apply) => (
                task.num,
                if *apply { messages::desktop_activity_adopted() } else { messages::desktop_activity_discarded() }.into(),
            ),
            Self::Inbox(item, action) => {
                if let Some(idea) = &item.idea {
                    let action = match (item.kind, action) {
                        (InboxKind::ExperimentDue, InboxAction::Accept) => messages::desktop_activity_experiment_opened(),
                        (InboxKind::ExperimentDue, InboxAction::Drop) => messages::labels_status_done(),
                        (InboxKind::IdeaRevisit, InboxAction::Accept) => messages::desktop_activity_idea_reopened(),
                        (InboxKind::IdeaRevisit, InboxAction::Drop) => messages::desktop_activity_still_parked(),
                        (InboxKind::IdeaDraft, InboxAction::Accept) => messages::desktop_activity_idea_accepted(),
                        (InboxKind::IdeaDraft, InboxAction::Drop) => messages::desktop_activity_idea_suggestion_discarded(),
                        (InboxKind::IdeaSuggestion, InboxAction::Accept) => messages::desktop_activity_idea_suggestion_accepted(),
                        (InboxKind::IdeaSuggestion, InboxAction::Drop) => messages::desktop_activity_idea_suggestion_discarded(),
                        _ => return None,
                    };
                    return Some(format!("{action} · I-{}", idea.num));
                }
                let task = item.task.as_ref()?;
                let action = match (item.kind, action) {
                    (InboxKind::Expiry, InboxAction::Accept) => messages::desktop_activity_extended(),
                    (InboxKind::Expiry, InboxAction::Drop) => messages::desktop_activity_moved_to_trash(),
                    (InboxKind::Draft | InboxKind::Approval, InboxAction::Accept) => messages::desktop_activity_approved(),
                    (InboxKind::Suggestion, InboxAction::Accept) => messages::desktop_activity_adopted(),
                    (InboxKind::Draft | InboxKind::Suggestion, InboxAction::Drop) => messages::desktop_activity_discarded(),
                    (_, InboxAction::Accept) => messages::desktop_activity_accepted(),
                    (_, InboxAction::Later) => messages::desktop_activity_later(),
                    (_, InboxAction::Pass(_)) => messages::desktop_activity_handed_over(),
                    (_, InboxAction::Drop) => messages::desktop_activity_handed_back(),
                    (_, InboxAction::Answer(_)) => messages::desktop_activity_answered(),
                };
                (task.num, action.into())
            }
            Self::Panel(Write::Update(num, patch)) => {
                let caption = if patch.get("side").is_some() {
                    messages::desktop_activity_side_changed()
                } else if patch.get("dueOn").is_some() {
                    messages::desktop_activity_due_changed()
                } else if patch.get("options").is_some() {
                    messages::desktop_activity_answers_changed()
                } else {
                    messages::desktop_activity_task_changed()
                };
                (*num, caption.into())
            }
            Self::Panel(Write::Link { task, remove, .. }) => (
                *task,
                if *remove {
                    messages::desktop_activity_link_removed()
                } else {
                    messages::desktop_activity_linked()
                }
                .into(),
            ),
            Self::Extend(task) => (task.num, messages::desktop_activity_extended().into()),
            Self::Plan(task, on) => (task.num, match on.as_deref().and_then(crate::views::due_label) {
                Some((day, _)) => messages::desktop_activity_planned(day),
                None => messages::desktop_activity_unplanned().into(),
            }),
            Self::Restore(task, ..) => (task.num, messages::desktop_activity_restored().into()),
            Self::Idea(edit) => return edit.caption.clone(),
            Self::Request(edit) if edit.reply.undoable() => return Some(edit.caption()),
            Self::Clear(..) => return Some(messages::desktop_activity_seen().into()),
            Self::Drafts { approve, rows, .. } => {
                let count = rows.len();
                return Some(match (approve, count) {
                    (true, 1) => messages::desktop_activity_draft_accepted().into(),
                    (true, n) => messages::desktop_activity_drafts_accepted(n as i64),
                    (false, 1) => messages::desktop_activity_draft_discarded().into(),
                    (false, n) => messages::desktop_activity_drafts_discarded(n as i64),
                });
            }
            Self::Records(items) => {
                return Some(if items.len() == 1 {
                    messages::desktop_activity_record_kept().into()
                } else {
                    messages::desktop_activity_records_kept(items.len() as i64)
                });
            }
            _ => return None,
        };
        Some(format!("{action} · Z-{num}"))
    }
}

impl State {
    pub fn notice(&mut self, message: impl Into<String>, undo: bool) {
        self.activity.notice = Some((message.into(), undo));
        self.activity.notice_receipt = None;
        self.activity.notice_until = None;
    }

    pub fn clear_activity_notice(&mut self) {
        self.activity.notice = None;
        self.activity.notice_receipt = None;
        self.activity.notice_until = None;
    }

    pub fn record_undo(&mut self, undo: Undo, caption: Option<String>) {
        self.activity.next += 1;
        let id = self.activity.next;
        self.activity.undo.push((id, undo.clone()));
        self.undo = Some(undo);
        if let Some(caption) = caption {
            self.notice(caption, true);
            self.activity.notice_receipt = Some(id);
        } else if self.activity.notice.as_ref().is_some_and(|(_, can_undo)| *can_undo) {
            self.clear_activity_notice();
        }
    }

    /// The id of the newest undo entry.
    pub fn last_undo(&self) -> Option<u64> {
        self.activity.undo.last().map(|(id, _)| *id)
    }

    pub fn undo_last(&mut self, tx: &mut Tx) {
        if self.activity.running.is_some() {
            self.notice(messages::desktop_activity_undo_in_progress(), false);
            return;
        }
        if let Some(pending) = &self.pending {
            if matches!(
                pending.submitted,
                crate::Submitted::Project(crate::views::projects::Action::Moved)
            ) {
                self.projects.undo_move = true;
            }
            return;
        }
        let Some((id, undo)) = self.activity.undo.last().cloned() else {
            self.notice(messages::desktop_activity_nothing_to_undo(), false);
            return;
        };
        self.activity.running = Some(id);
        let started = match undo {
            Undo::Wiki(action) => self.wiki_undo(action, tx),
            undo => {
                self.submit(Edit::Undo(undo), Submitted::Undo, tx);
                true
            }
        };
        if !started {
            self.activity.running = None;
        }
    }

    fn sync_undo(&mut self) {
        self.undo = self.activity.undo.last().map(|(_, undo)| undo.clone());
        if self.activity.notice_receipt.is_some()
            && self.activity.undo.last().map(|(id, _)| *id) != self.activity.notice_receipt
        {
            self.activity.notice = None;
            self.activity.notice_receipt = None;
            self.activity.notice_until = None;
        }
    }

    pub fn forget_reverted_event(&mut self, id: &str) {
        self.activity.undo.retain_mut(|(_, receipt)| match receipt {
            Undo::Remote { events, inverse } => {
                events.retain(|event| event != id);
                !events.is_empty() || inverse.is_some()
            }
            Undo::Wiki(action) => action.forget_event(id),
            Undo::Mock | Undo::ProjectMock(_) | Undo::GraphMock(_) | Undo::IdeasMock | Undo::AsseMock | Undo::TimeMock => true,
        });
        self.sync_undo();
    }

    /// The receipt the running undo was started for (the newest one when none runs); its id.
    fn settle_undo(&mut self, remaining: Option<Undo>, done: bool) -> Option<u64> {
        let remaining_was_some = remaining.is_some();
        let id = self.activity.running.take().or_else(|| self.activity.undo.last().map(|(id, _)| *id));
        if let Some(at) = self.activity.undo.iter().position(|(receipt, _)| Some(*receipt) == id) {
            match remaining.and_then(|undo| still_open(undo, &self.activity.undo[at].1)) {
                Some(undo) => self.activity.undo[at].1 = undo,
                None if remaining_was_some || done => {
                    self.activity.undo.remove(at);
                }
                None => {}
            }
        }
        self.sync_undo();
        id
    }

    /// An undo failed: its receipt stays, cut down to `remaining` when part of it went through.
    pub fn abandon_undo(&mut self, remaining: Option<Undo>) {
        self.settle_undo(remaining, false);
    }

    pub fn finish_undo(&mut self, remaining: Option<Undo>) {
        let id = self.settle_undo(remaining, true);
        // The answer was taken back: what its receipt said no longer holds, whatever the next
        // refresh brings.
        if id.is_some() && self.inbox_ui.receipt.as_ref().is_some_and(|r| r.undo == id) {
            self.inbox_ui.receipt = None;
        }
        if self.error.is_none() {
            self.notice(messages::desktop_activity_undone(), false);
        } else {
            self.activity.notice = None;
        }
        self.refresh_task_log();
    }

    pub fn poll_activity(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        if self.activity.notice.is_some() {
            let until = *self.activity.notice_until.get_or_insert(clock + 6.0);
            if clock >= until {
                self.activity.notice = None;
                changed = true;
            } else {
                tx.wake_at(until);
            }
        }
        if let Some(message) = &self.error {
            let until = match &self.activity.error {
                Some((previous, until)) if previous == message => *until,
                _ => {
                    let until = clock + 8.0;
                    self.activity.error = Some((message.clone(), until));
                    until
                }
            };
            if clock >= until {
                self.error = None;
                self.activity.error = None;
                changed = true;
            } else {
                tx.wake_at(until);
            }
        } else {
            self.activity.error = None;
        }
        changed
    }
}

/// What an undo left to do, without the events pruned from its receipt meanwhile (reverted in
/// Verlauf while the undo ran); `None` when nothing is left.
fn still_open(mut remaining: Undo, receipt: &Undo) -> Option<Undo> {
    let left = match (&mut remaining, receipt) {
        (Undo::Wiki(action), Undo::Wiki(current)) => action.keep_events_of(current),
        (Undo::Remote { events, inverse }, Undo::Remote { events: current, .. }) => {
            events.retain(|event| current.contains(event));
            !events.is_empty() || inverse.is_some()
        }
        _ => true,
    };
    left.then_some(remaining)
}

#[cfg(test)]
#[test]
fn history_revert_prunes_only_the_matching_undo_event() {
    fn receipt(events: &[&str]) -> Undo {
        Undo::events(events.iter().map(|event| (*event).to_owned()).collect()).unwrap()
    }
    let mut state = State::new();
    state.record_undo(receipt(&["old"]), None);
    state.record_undo(receipt(&["sibling", "middle"]), None);
    state.record_undo(receipt(&["latest"]), None);
    state.finish_panel_write(Submitted::PanelRevert("latest".into()), false);
    assert!(
        matches!(state.undo.as_ref(), Some(Undo::Remote { events, .. }) if events == &["sibling", "middle"])
    );

    state.finish_panel_write(Submitted::PanelRevert("middle".into()), false);
    assert!(
        matches!(state.undo.as_ref(), Some(Undo::Remote { events, .. }) if events == &["sibling"])
    );
    state.finish_undo(None);
    assert!(matches!(state.undo.as_ref(), Some(Undo::Remote { events, .. }) if events == &["old"]));
}

#[cfg(test)]
#[test]
fn captionless_undo_dismisses_stale_undo_toast() {
    let mut state = State::new();
    let first = Undo::events(vec!["evt-win".into()]).unwrap();
    let second = Undo::events(vec!["evt-routine".into()]).unwrap();
    state.record_undo(first, Some("Erfolg festgehalten.".into()));
    assert_eq!(
        state.activity.notice,
        Some(("Erfolg festgehalten.".into(), true))
    );
    // A later write without its own caption pushes a newer undo target: the old toast must go.
    state.record_undo(second, None);
    assert_eq!(state.activity.notice, None);
    assert!(matches!(
        state.undo.as_ref(),
        Some(Undo::Remote { events, .. }) if events == &["evt-routine"]
    ));
}

#[cfg(test)]
#[test]
fn clearing_the_activity_notice_keeps_undo_available() {
    let mut state = State::new();
    state.record_undo(Undo::events(vec!["evt-task".into()]).unwrap(), Some("Erledigt".into()));
    let receipt = state.last_undo();
    state.clear_activity_notice();
    assert_eq!(state.activity.notice, None);
    assert_eq!(state.last_undo(), receipt);
    assert!(matches!(state.undo.as_ref(), Some(Undo::Remote { events, .. }) if events == &["evt-task"]));
}
