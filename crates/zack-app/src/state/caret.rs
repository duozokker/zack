//! Where a person's caret stands. News never take it away: a field nobody typed in shows the new text
//! under the same caret, and where the field itself is gone, what they go on typing is no command.
use super::*;
use crate::document::edit::Spot;

/// The field is gone, or it is there without the caret.
const CUT_OFF: [&str; 2] = [
    "Not counted. The field you were typing in is gone. Press Esc to go on.",
    "Not counted. The cursor is no longer in the field. Press Esc to go on.",
];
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

/// Where a caret stands, by name. A name still says something when the caret is not there.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Place {
    /// A field of the issue, contact, note, page or question with this ID.
    Field(&'static str, String),
    Block(Spot),
    /// A field of a dialog.
    Dialog,
}
/// Somebody was writing, and then the field was gone or a dialog lay over it. Until that person shows
/// that they know what is on screen now, no letter they type is a command there.
pub(super) struct CutOff {
    place: Place,
    /// The last thing typed for that field, or the last time a dialog came or went.
    last: f64,
}

impl State {
    /// The fields on screen below any dialog, and whether the caret is there.
    fn fields(&self) -> Vec<(&'static str, &str, bool)> {
        let mut all = vec![];
        if let Some(id) = &self.open {
            if !self.revisions.is_empty()
                && let Some(i) = self.db.issue(id)
            {
                for comment in i.act.iter().filter_map(|a| a.comment.as_ref()) {
                    if let Some(edit) = self.revisions.get(&comment.id) {
                        all.push(("revision", comment.id.as_str(), edit.text.focused));
                    }
                }
            }
            // The number may come later, and it is the same issue.
            let id = self.db.issue(id).map_or(&**id, |i| i.lasting());
            let edits = [&self.title_edit, &self.desc_edit, &self.comment];
            let names = ["title", "description", "comment"];
            all.extend(
                names
                    .into_iter()
                    .zip(edits)
                    .map(|(n, e)| (n, id, e.focused)),
            );
            if self.props.adding == self.open {
                all.push(("sub", id, self.props.sub.focused));
            }
        }
        if let Some((id, _)) = &self.plan.typing
            && self.proj.as_ref() == Some(id)
        {
            all.push(("project", id, self.plan.words.focused));
        }
        let time = &self.time;
        if self.on_time() {
            all.push(("time", "", time.add.focused));
            if let Some((on, _)) = &time.cell {
                all.push((
                    "hours",
                    if on.issue.is_empty() {
                        &on.project
                    } else {
                        &on.issue
                    },
                    time.amount.focused,
                ));
            }
            if let Some(id) = &time.fix {
                all.push(("entry", id, time.words.focused));
            }
        } else if let Some(p) = self
            .proj
            .as_ref()
            .filter(|_| self.screen == Screen::Projects && self.db.is_admin())
        {
            all.push(("rate", p, time.rate.focused));
            all.push(("budget", p, time.budget.focused));
        }
        match self.screen {
            Screen::Wiki if zack_proto::House::reserved(&self.page) => {
                all.push(("house-team", "", self.house.team.text.focused));
                all.push(("house-own", "", self.house.own.text.focused));
            }
            Screen::Wiki => all.push(("page", &self.wiki.page, self.wiki.title.focused)),
            Screen::Inbox => {
                if let Some(id) = self.item.as_ref().filter(|id| self.ask(id).is_some()) {
                    let on = self.reply.get(id).is_some_and(|e| e.focused);
                    all.push(("reply", id, on));
                }
            }
            _ => {}
        }
        all.extend(self.crm_fields());
        all
    }
    /// Where the caret is, below any dialog.
    fn place_below(&self) -> Option<Place> {
        let field = self.fields().into_iter().find(|f| f.2);
        let field = field.map(|(name, id, _)| Place::Field(name, id.into()));
        let page = || self.place_in_page().filter(|_| self.screen == Screen::Wiki);
        field.or_else(page)
    }
    /// The place is still on screen, with the caret or without.
    fn stands(&self, place: &Place) -> bool {
        match place {
            Place::Field(name, id) => self.fields().iter().any(|f| f.0 == *name && f.1 == id),
            Place::Dialog => false,
            Place::Block(s) => self.screen == Screen::Wiki && self.stands_in_page(*s),
        }
    }
    /// The caret stands in a field that is on screen.
    pub(crate) fn writing(&self) -> bool {
        let any = |fields: &[&TextEdit]| fields.iter().any(|e| e.focused);
        match &self.ov {
            Some(Overlay::Palette { .. }) => any(&[&self.query]),
            Some(Overlay::NewIssue | Overlay::NewProject) => {
                any(&[&self.draft.title, &self.draft.desc])
            }
            Some(Overlay::Evidence) => any(&[&self.source_ref, &self.evidence]),
            Some(Overlay::Question { .. }) => any(&[&self.question]),
            Some(Overlay::Connect) => any(&[&self.server]),
            Some(Overlay::Feedback) => any(&[&self.feedback.text]),
            Some(Overlay::Props(_)) => any(&[&self.props.find]),
            Some(Overlay::Plan(_)) => any(&[&self.plan.text, &self.plan.days]),
            Some(Overlay::ViewForm) => any(&[&self.lists.form.name]),
            Some(Overlay::Merge) => any(&[&self.crm.merge.find]),
            Some(_) => false,
            None => self.place_below().is_some(),
        }
    }
    fn over(&self) -> Option<String> {
        let name = || self.dialog_name().unwrap_or_default();
        self.ov.as_ref().map(|_| name())
    }
    /// Before news: where somebody writes, and which dialog or menu is open.
    pub(super) fn before_caret(&self) -> (Option<Place>, Option<String>) {
        let sent = matches!(self.ov, Some(Overlay::Feedback)) && self.feedback.on_its_way();
        let place = if self.ov.is_some() {
            (self.writing() && !sent).then_some(Place::Dialog)
        } else {
            self.place_below()
        };
        (place, self.over())
    }
    /// After news. A reply has its own way to say that it was cut off.
    pub(super) fn after_caret(
        &mut self,
        (was, over): (Option<Place>, Option<String>),
        tx: &mut Tx,
    ) {
        let below = self.ov.is_none();
        if self.writing() {
            if below {
                self.release();
            }
            return;
        }
        if self.broken().is_some() || was.is_none() && over == self.over() {
            return;
        }
        // What was cut off in the page counts for more than a dialog that came over it.
        let known = self.cut_off.take().map(|c| c.place);
        let place = was
            .filter(|p| known.is_none() || *p != Place::Dialog)
            .or(known);
        let last = tx.clock();
        self.cut_off = place.map(|place| CutOff { place, last });
        // Rune would hand the focus to the next field or button. A field that is still there gets it
        // back once no dialog is over it.
        if below
            && self
                .cut_off
                .as_ref()
                .is_some_and(|c| !self.stands(&c.place))
        {
            self.leave(tx);
        }
    }
    /// The person did something. In a dialog that proves nothing about what is below it, unless it
    /// closed the dialog or put another one there.
    pub(super) fn person_did(&mut self, before: Option<CutOff>, on: Option<String>, tx: &mut Tx) {
        let Some(c) = before else {
            return;
        };
        if on.is_some() && on == self.dialog_name() {
            self.cut_off = Some(c);
            return;
        }
        self.release();
        if self.ov.is_none() && on.is_some() && !self.stands(&c.place) {
            self.leave(tx);
        }
    }
    /// The keys count again.
    fn release(&mut self) {
        self.cut_off = None;
        let hint = |t: &Toast| CUT_OFF.contains(&&*t.text);
        self.toast.take_if(|t| hint(t));
    }
    /// Why keys do nothing now. It stays on screen for as long as that is so.
    pub(super) fn hint(&self) -> Option<&'static str> {
        let c = self.cut_off.as_ref()?;
        let held = self.ov.is_none() && self.welcome.is_none() && !self.writing();
        held.then(|| CUT_OFF[usize::from(self.stands(&c.place))])
    }
    /// Says it as soon as no other message is on screen.
    pub(super) fn keep_hint(&mut self) -> bool {
        let hint = self.hint().filter(|_| self.toast.is_none());
        hint.inspect(|why| self.say(*why, ToastAct::None)).is_some()
    }
    /// Tells one open dialog from the next.
    pub(super) fn dialog_name(&self) -> Option<String> {
        Some(match self.dialog()? {
            Overlay::Conflict(p) => format!("conflict {}", p.key),
            o => format!("{:?}", std::mem::discriminant(o)),
        })
    }
    /// A key after a field was cut off. True: it does nothing to what is on screen now. That ends with
    /// Esc, with a click, with a dialog the person closes, or with an arrow in a list once the typing has
    /// paused. No letter ends it, not even J or K, for it may be the first of a word. No key in a dialog
    /// ends it either, but after a pause the letters are for the dialog.
    pub(crate) fn astray(&mut self, letter: bool, esc: bool, step: bool, tx: &mut Tx) -> bool {
        let Some(last) = self.cut_off.as_ref().map(|c| c.last) else {
            return false;
        };
        let now = tx.clock();
        let paused = now - last >= PAUSE;
        let over = self.ov.is_some();
        if self.writing() {
            if !over {
                self.release();
            }
            return false;
        }
        if over && (!letter || paused) {
            return false;
        }
        let list = self.is_list() || self.on_contacts() || self.on_crm();
        let list = list || self.screen == Screen::Inbox;
        let fresh = !tx.key_repeat();
        // The first arrow after a dialog closed by itself was still meant for the dialog.
        let arrow = step && !letter && !self.menu_lost;
        let knows = !over && fresh && (esc || arrow && paused && list);
        if knows {
            self.release();
            self.menu_lost = false;
            tx.instant();
            return esc;
        }
        if letter || !step {
            self.cut_off.as_mut().unwrap().last = now;
        }
        if !over {
            self.menu_lost &= !fresh;
            tx.instant();
            let why = self.hint().unwrap_or(CUT_OFF[0]);
            self.tell(why, tx);
        }
        true
    }

    /// The name and the text of what is open. A customer has no text.
    fn inspected(&self) -> Option<(String, String, Option<Remote>)> {
        let id = self.open.as_ref()?;
        match self.db.issue(id) {
            Some(i) => Some((i.title.clone(), i.desc.clone(), i.remote.clone())),
            None => Some((self.record()?.id, String::new(), None))
                .map(|(id, desc, none)| (self.customer_named(&id), desc, none)),
        }
    }
    /// What the server has said about it until now.
    fn inspector_now(&self, issue: Option<&Remote>) -> Option<sync::Seen> {
        if let Some(r) = self.record() {
            let named = self.db.customer_at(&r.id)?.named()?;
            return self.record_seen(&named);
        }
        let live = self.live.as_ref();
        issue.and_then(|r| live.map(|h| h.seen("issue.update", &r.id)))
    }
    /// Both fields of the open issue show what it says.
    pub fn load_inspector(&mut self) {
        let same = self.inspector_of.is_some() && self.inspector_of == self.open;
        self.inspector_of.clone_from(&self.open);
        self.inspector_base = self.inspected();
        let (title, desc, remote) = self.inspector_base.clone().unwrap_or_default();
        self.inspector_seen = self.inspector_now(remote.as_ref());
        if same {
            put(&mut self.title_edit, &title);
            put(&mut self.desc_edit, &desc);
        } else {
            (self.title_edit, self.desc_edit) = (TextEdit::new(title), TextEdit::new(desc));
        }
        self.look();
        self.trace();
        self.ask_files();
    }
    /// The open issue changed underneath. What is being typed stays and keeps the version it was
    /// typed on, the other field shows the news.
    pub(super) fn follow_inspector(&mut self) {
        let customer = self.record().is_some();
        let open = self.inspected().filter(|_| self.inspector_of == self.open);
        let latest = open.as_ref().and_then(|o| self.inspector_now(o.2.as_ref()));
        let (Some((title, desc, remote)), Some(base)) = (open, &mut self.inspector_base) else {
            return self.load_inspector();
        };
        let typing = [
            busy(&self.title_edit, &base.0),
            busy(&self.desc_edit, &base.1),
        ];
        if !typing[0] {
            put(&mut self.title_edit, &title);
            base.0 = title;
        }
        if !typing[1] {
            put(&mut self.desc_edit, &desc);
            base.1 = desc;
        }
        if !typing.contains(&true) {
            base.2 = remote;
            self.inspector_seen = latest;
        } else if let (Some(old), Some(latest)) = (&mut self.inspector_seen, &latest) {
            let title = if customer { "name" } else { "title" };
            old.follow(latest, [title, "body"], typing);
        }
        self.look();
        self.trace();
        self.ask_files();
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
