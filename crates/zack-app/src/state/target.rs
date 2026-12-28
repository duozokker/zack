//! What a menu is for. Whoever opens one fixes its target, and it lives only as long as that target
//! is there, can be seen and still says what it said. A key reaches a row or a menu only if the last
//! frame drew it.
use super::*;
use std::cell::Cell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

const LOST: &str = "Menu closed. What it was for is no longer here.";
const OTHER: &str = "Menu closed. What it was for has just changed.";
const UNDRAWN: &str = "Not counted. The menu was not in sight yet.";
pub(super) const NO_RESULT: &str = "Not counted. That result is no longer here.";
pub(super) const SETTLED: &str = "Dialog closed. The current version already says the same.";
const UNSEEN: &str = "Not counted. The selected row was out of sight.";

/// The target of a menu.
#[derive(Clone, Debug)]
pub enum About {
    /// Filters, dates and other things that no news can take away.
    Nothing,
    Question(String),
    Issues(Prop, Vec<String>),
    /// What blocks this issue.
    Blocker(String),
    Stage(String),
    Owner(String),
    /// Who sees a contact, and whether it stays.
    Contact(String),
    Note(String),
}

impl State {
    /// IDs of the rows of the list or board on screen, in the order they are drawn.
    fn rows(&self) -> Vec<&str> {
        if self.on_contacts() {
            self.contact_rows()
        } else if self.is_list() {
            self.ordered().into_iter().map(|i| i.id.as_str()).collect()
        } else {
            vec![]
        }
    }
    fn cursor(&self) -> &String {
        if self.on_contacts() {
            &self.contacts.cur
        } else {
            &self.cur
        }
    }
    /// What a key acts on: the issue or contact that is open, else the row under the cursor. The
    /// pointer moves the cursor, and what is open stays.
    pub fn meant(&self) -> String {
        let contact = self.contacts.open.as_ref().filter(|_| self.on_contacts());
        self.open
            .as_ref()
            .or(contact)
            .unwrap_or(self.cursor())
            .clone()
    }
    /// A key or a press puts the cursor on an issue.
    pub fn go_to(&mut self, id: String) {
        self.from = id.clone();
        self.cur = id;
    }
    /// Key of the row or card under the keyboard cursor.
    pub(super) fn cursor_row(&self) -> Option<String> {
        let kind = match self.on_contacts() {
            true => "contact",
            _ if self.is_list() => "row",
            _ => return None,
        };
        Some(format!("{kind}-{}", self.cursor()))
    }
    pub(super) fn place(&self) -> Option<usize> {
        self.rows().iter().position(|id| *id == self.cursor())
    }
    /// Nothing stays selected that nobody can see any more. A cursor whose row went away stays at
    /// its place in the list.
    pub(super) fn tidy(&mut self, place: Option<usize>) {
        let rows = self.rows();
        let gone = |id: &String| !rows.contains(&id.as_str());
        let lost: Vec<String> = self.sel.iter().filter(|id| gone(id)).cloned().collect();
        let stays = self.cursor_row().is_none() || !gone(self.cursor());
        let n = place.unwrap_or(0).min(rows.len().saturating_sub(1));
        let cur = rows.get(n).map_or_else(String::new, ToString::to_string);
        self.sel.retain(|id| !lost.contains(id));
        if stays {
            return;
        }
        if self.on_contacts() {
            self.contacts.cur = cur;
        } else {
            self.cur = cur;
        }
    }
    /// The panel of an issue or a contact is open and takes room from the list.
    pub(super) fn beside(&self) -> bool {
        self.open.is_some() || self.on_contacts() && self.contacts.open.is_some()
    }
    /// What decides which rows are on screen. If it changes, the cursor has to be brought into view.
    pub(super) fn layout(&self) -> impl PartialEq + use<> {
        (
            (self.screen, self.proj.clone(), self.side, self.board),
            (self.view.clone(), self.filter.clone(), self.fold.clone()),
            (self.contacts.board, self.contacts.fold.clone()),
            self.cursor_row(),
        )
    }

    /// A fingerprint of what the menu is about. `None`: gone, or nobody can see it.
    pub(super) fn stand(&self, about: &About) -> Option<u64> {
        let mut h = DefaultHasher::new();
        let here = |id: &String| {
            let open = self.open.as_ref() == Some(id);
            let i = self.db.issue(id)?;
            (open || self.is_list() && self.rows().contains(&id.as_str())).then_some(i)
        };
        let contact = |id: &String| {
            let open = self.contacts.open.as_ref() == Some(id);
            let c = self.db.contact(id)?;
            (open || self.on_contacts() && self.rows().contains(&id.as_str())).then_some(c)
        };
        match about {
            About::Nothing => {}
            About::Question(id) => return self.card_of(id).map(|c| c.print()),
            About::Issues(p, ids) => {
                let rows = self.rows();
                for id in ids {
                    let i = self.db.issue(id)?;
                    if self.open.as_ref() != Some(id) && !rows.contains(&id.as_str()) {
                        return None;
                    }
                    i.draft.hash(&mut h);
                    match p {
                        Prop::Status => (i.st as u8, i.stored).hash(&mut h),
                        Prop::Priority => i.prio.hash(&mut h),
                        Prop::Who => self.db.lasting_person(&i.who).hash(&mut h),
                        _ => self.db.lasting_project(&i.project).hash(&mut h),
                    }
                }
            }
            About::Blocker(id) => {
                (here(id)?.st as u8).hash(&mut h);
                let by = self.db.issues.iter().filter(|i| i.blocks.contains(id));
                by.for_each(|i| i.lasting().hash(&mut h));
            }
            About::Stage(id) => (contact(id)?.stage as u8).hash(&mut h),
            About::Owner(id) => {
                let c = contact(id)?;
                (&c.owner, c.private).hash(&mut h);
            }
            About::Contact(id) => {
                let c = contact(id)?;
                (&c.name, &c.owner, &c.creator, c.private).hash(&mut h);
            }
            About::Note(id) => {
                let (on, n) = self.note(id)?;
                (on, n.who, n.text).hash(&mut h);
            }
        }
        Some(h.finish())
    }
    /// Why the open menu no longer holds.
    pub(super) fn stale_menu(&self) -> Option<&'static str> {
        let Some(Overlay::Menu(m)) = &self.ov else {
            return None;
        };
        let question = matches!(m.about, About::Question(_));
        match self.stand(&m.about) {
            now if now.is_some() && now == m.was => None,
            None if question => Some(shown::GONE),
            None => Some(LOST),
            _ if question => Some(shown::CHANGED),
            _ => Some(OTHER),
        }
    }
    /// Closes a menu that no longer holds. The next key was meant for it, however late it comes.
    pub(super) fn drop_menu(&mut self) {
        if let Some(Overlay::Menu(m)) = self.ov.take() {
            self.ov = m.back.map(|b| *b);
            self.menu_lost = true;
        }
    }
    /// After news: a menu whose target is gone or different goes too. Any other one stays in sight.
    pub(super) fn follow_menu(&mut self, news: bool, tx: &mut Tx) {
        if let Some(why) = self.stale_menu() {
            self.drop_menu();
            self.tell(why, tx);
        } else if news && let Some(Overlay::Menu(m)) = &self.ov {
            tx.instant();
            tx.scroll_into_view(m.anchor.clone());
        } else if news && let Some(Overlay::Palette { pick }) = &self.ov {
            tx.instant();
            tx.scroll_into_view(format!("pal-{pick}"));
        }
    }

    /// Names of the palette's results, top to bottom.
    pub fn result_ids(&self) -> Vec<String> {
        self.results().iter().flatten().map(PalItem::id).collect()
    }
    /// The palette marks the first result of what was typed. From then on it is that one that is meant.
    pub fn pick_first(&mut self) {
        let pick = self.result_ids().into_iter().next().unwrap_or_default();
        self.ov = Some(Overlay::Palette { pick });
    }

    /// The scroll panes around the rows.
    fn panes(&self) -> Vec<String> {
        let list = |s: &str| vec![s.to_string()];
        if self.on_contacts() {
            let stage = self.db.contact(&self.contacts.cur).map(|c| c.stage);
            return match stage.filter(|_| self.contacts.board) {
                Some(s) => vec!["contact-board".into(), format!("stage-cards-{s:?}")],
                None => list("contacts"),
            };
        }
        let st = self.db.issue(&self.cur).map(|i| i.st);
        match (&self.proj, st.filter(|_| self.is_board())) {
            (_, Some(st)) => vec!["board".into(), format!("cards-{st:?}")],
            (Some(p), _) if self.screen == Screen::Projects => vec![format!("project-{p}")],
            _ if self.screen == Screen::Projects => list("cycles"),
            _ => list("issues"),
        }
    }
    /// Asks the last frame whether it drew these, and tells `then`. The row under the cursor also has
    /// to stand inside its panes. What a menu hangs on may be invisible: some buttons show on hover.
    fn drawn(
        &self,
        keys: Vec<String>,
        tx: &mut Tx,
        then: impl FnOnce(&mut State, bool, &mut Tx) + 'static,
    ) {
        let row = self.cursor_row();
        let ok = Rc::new(Cell::new(true));
        let room = Rc::new(Cell::new([f32::MIN, f32::MIN, f32::MAX, f32::MAX]));
        for pane in self.panes() {
            let (ok, room) = (ok.clone(), room.clone());
            let row = keys.iter().any(|k| Some(k) == row.as_ref());
            tx.read_presented(pane, move |_: &mut State, at, _| {
                let [x, y, w, h] = at.map_or([0.0; 4], |a| a.0);
                let r = room.get();
                room.set([r[0].max(x), r[1].max(y), r[2].min(x + w), r[3].min(y + h)]);
                ok.set(ok.get() && (at.is_some() || !row));
            });
        }
        for key in keys {
            let (ok, room) = (ok.clone(), room.clone());
            let row = row.as_ref() == Some(&key);
            let hidden_ok = !row && key != "menu";
            tx.read_presented(key, move |_: &mut State, at, _| {
                let on = at.is_some_and(|([x, y, w, h], opacity)| {
                    let (x, y, r) = (x + w / 2.0, y + h / 2.0, room.get());
                    let inside = x > r[0] && x < r[2] && y > r[1] && y < r[3];
                    w > 0.0 && h > 0.0 && (opacity > 0.0 || hidden_ok) && (inside || !row)
                });
                ok.set(ok.get() && on);
            });
        }
        tx.read_presented("panel", move |s: &mut State, _, tx| then(s, ok.get(), tx));
    }
    /// A digit or Enter in a menu.
    pub fn menu_key(&mut self, n: usize, tx: &mut Tx) {
        let Some(Overlay::Menu(m)) = &self.ov else {
            return;
        };
        let anchor = m.anchor.clone();
        self.drawn(vec![anchor.clone(), "menu".into()], tx, move |s, ok, tx| {
            tx.instant();
            s.pointer = false;
            if ok || s.stale_menu().is_some() {
                s.run(Act::MenuRun(n), tx);
            } else {
                tx.scroll_into_view(anchor);
                s.tell(UNDRAWN, tx);
            }
        });
    }
    /// A key for the row under the cursor. If nobody can see it, the key only brings it into view.
    pub fn row_key(&mut self, tx: &mut Tx, then: impl FnOnce(&mut State, &mut Tx) + 'static) {
        let Some(row) = self.cursor_row() else {
            return;
        };
        self.drawn(vec![row.clone()], tx, move |s, ok, tx| {
            tx.instant();
            s.pointer = false;
            if ok {
                then(s, tx);
            } else {
                tx.scroll_into_view(row);
                s.tell(UNSEEN, tx);
            }
        });
    }
}
