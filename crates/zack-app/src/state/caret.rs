//! Where a person's caret stands. News never take it away: a field nobody typed in shows the new text
//! under the same caret, and where the field itself is gone, what they go on typing is no command.
use super::*;

const CUT_OFF: &str = "Not counted. The field you were typing in is gone. Press Esc to go on.";
/// After this pause what is typed is meant for the dialog that came in between.
const PAUSE: f64 = 1.0;

/// Shows another text in a field. Focus stays, and so does the caret: at its place in what both texts
/// share, at the end if it was there, and around everything if everything was selected.
pub(crate) fn put(edit: &mut TextEdit, text: &str) {
    if edit.text == text {
        return;
    }
    let old = edit.text.clone();
    let same = |(a, b): &(char, char)| a == b;
    let head = old.chars().zip(text.chars()).take_while(same);
    let head: usize = head.map(|(c, _)| c.len_utf8()).sum();
    let tail = old[head..].chars().rev().zip(text[head..].chars().rev());
    let tail: usize = tail.take_while(same).map(|(c, _)| c.len_utf8()).sum();
    let to = |at: usize| match at {
        _ if at == old.len() => text.len(),
        _ if at <= head => at,
        _ if at >= old.len() - tail => text.len() - (old.len() - at),
        _ => text.len() - tail,
    };
    let (anchor, focus) = (to(edit.anchor), to(edit.focus));
    edit.replace_text(text);
    (edit.anchor, edit.focus) = (anchor, focus);
}
/// Somebody changed the text, or is in the middle of a letter.
pub(super) fn busy(edit: &TextEdit, was: &str) -> bool {
    edit.text != was || edit.is_composing()
}

impl State {
    /// The caret stands in a field that is on screen.
    pub(crate) fn writing(&self) -> bool {
        let any = |fields: &[&TextEdit]| fields.iter().any(|e| e.focused);
        match &self.ov {
            Some(Overlay::Palette { .. }) => return any(&[&self.query]),
            Some(Overlay::NewIssue | Overlay::NewProject) => {
                return any(&[&self.draft.title, &self.draft.desc]);
            }
            Some(Overlay::Evidence) => return any(&[&self.source_ref, &self.evidence]),
            Some(Overlay::Question { .. }) => return any(&[&self.question]),
            Some(Overlay::Connect) => return any(&[&self.server]),
            Some(_) => return false,
            None => {}
        }
        if self.open.is_some() && any(&[&self.title_edit, &self.desc_edit, &self.comment]) {
            return true;
        }
        let c = &self.contacts;
        if self.on_contacts() {
            if any(&[&c.add]) {
                return true;
            }
            if let Some(on) = c.open.as_ref().and_then(|id| self.db.contact(id)) {
                return any(&[&c.name, &c.company, &c.email, &c.phone, &c.note])
                    || c.meeting && any(&[&c.with])
                    || c.fix.is_some() && any(&[&c.words])
                    || self.db.next_step(on).is_none() && any(&[&c.step]);
            }
        }
        let reply = |id| self.reply.get(id).is_some_and(|e| e.focused);
        match self.screen {
            Screen::Wiki => self.writing_page(),
            Screen::Inbox => self.item.as_ref().is_some_and(reply),
            _ => false,
        }
    }
    /// After news. `was`: somebody was writing before them. A reply has its own way to say so.
    pub(super) fn after_caret(&mut self, was: bool, tx: &mut Tx) {
        if was && !self.writing() && self.broken().is_none() {
            self.cut_off = Some(tx.clock());
            // Rune would hand the focus to the next field or button. A dialog gives it back itself.
            if self.ov.is_none() {
                self.leave(tx);
            }
        }
    }
    /// A key for a field that news took away. It does nothing to what is on screen now: until Esc,
    /// or, if a dialog came in between, until the typing pauses.
    pub(crate) fn astray(&mut self, letter: bool, esc: bool, tx: &mut Tx) -> bool {
        let Some(last) = self.cut_off.take() else {
            return false;
        };
        let now = tx.clock();
        if self.writing() {
            return false;
        }
        if self.ov.is_some() {
            let more = letter && now - last < PAUSE;
            self.cut_off = more.then_some(now);
            return more;
        }
        tx.instant();
        if !esc {
            self.cut_off = Some(now);
            self.tell(CUT_OFF, tx);
        } else if self.toast.as_ref().is_some_and(|t| t.text == CUT_OFF) {
            self.toast = None;
        }
        true
    }

    /// Both fields of the open issue show what it says.
    pub fn load_inspector(&mut self) {
        let same = self.inspector_of.is_some() && self.inspector_of == self.open;
        self.inspector_of.clone_from(&self.open);
        let open = self.open.as_ref().and_then(|id| self.db.issue(id));
        self.inspector_base = open.map(|i| (i.title.clone(), i.desc.clone(), i.remote.clone()));
        let (title, desc, remote) = self.inspector_base.clone().unwrap_or_default();
        self.inspector_seen = remote.and_then(|r| self.live.as_ref().map(|h| h.seen(&r.id)));
        if same {
            put(&mut self.title_edit, &title);
            put(&mut self.desc_edit, &desc);
        } else {
            (self.title_edit, self.desc_edit) = (TextEdit::new(title), TextEdit::new(desc));
        }
    }
    /// The open issue changed underneath. What is being typed stays and keeps the version it was
    /// typed on, the other field shows the news.
    pub(super) fn follow_inspector(&mut self) {
        let open = self
            .open
            .as_ref()
            .filter(|_| self.inspector_of == self.open);
        let (Some(i), Some(base)) = (
            open.and_then(|id| self.db.issue(id)),
            &mut self.inspector_base,
        ) else {
            return self.load_inspector();
        };
        let typing = [
            busy(&self.title_edit, &base.0),
            busy(&self.desc_edit, &base.1),
        ];
        if !typing[0] {
            put(&mut self.title_edit, &i.title);
            base.0.clone_from(&i.title);
        }
        if !typing[1] {
            put(&mut self.desc_edit, &i.desc);
            base.1.clone_from(&i.desc);
        }
        let latest = i.remote.as_ref();
        let latest = latest.and_then(|r| self.live.as_ref().map(|h| h.seen(&r.id)));
        if !typing.contains(&true) {
            base.2.clone_from(&i.remote);
            self.inspector_seen = latest;
        } else if let (Some(old), Some(latest)) = (&mut self.inspector_seen, &latest) {
            old.follow(latest, ["title", "body"], typing);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_text_keeps_the_caret() {
        for (old, at, new, to) in [
            ("One two", (0, 7), "Three", (0, 5)),
            ("One two", (0, 7), "One two three", (0, 13)),
            ("One two", (7, 7), "One", (3, 3)),
            ("One two", (4, 4), "One and two", (4, 4)),
            ("One two", (5, 5), "Once more, One two", (16, 16)),
            ("One two", (5, 5), "One zwo", (5, 5)),
            ("Käse", (3, 3), "Küche", (5, 5)),
            ("", (0, 0), "New", (3, 3)),
            ("One", (1, 1), "", (0, 0)),
        ] {
            let mut e = TextEdit::new(old);
            (e.anchor, e.focus, e.focused) = (at.0, at.1, true);
            put(&mut e, new);
            assert_eq!((&*e.text, (e.anchor, e.focus)), (new, to), "{old}, {at:?}");
            assert!(e.focused);
        }
    }
}
