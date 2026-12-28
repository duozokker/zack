//! Typed text that no queue has yet: in a dialog, a comment, an answer, or handed back because the
//! disk or the server refused it. Before the screen is cleared, by a quit, a lock or a sign-out, all
//! of it is on this disk, in the replica of the person who wrote it, and it comes back from there.
use super::*;

/// Everybody who holds typed text hands it to the local store here. [`State::keep_text`] asks all of
/// them and waits for the store, so another place to type in is one more line.
const KEEPERS: [fn(&mut State); 3] = [
    State::commit_inspector,
    State::wiki_save,
    State::keep_drafts,
];

/// Text only this window has. See [`State::unsent`].
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Unsent {
    kinds: Vec<&'static str>,
    /// Every word and where it belongs, so a warning about one text never covers another.
    sum: [u8; 32],
}
impl Unsent {
    fn add(&mut self, kind: &'static str, words: &[&str]) {
        use sha2::{Digest, Sha256};
        let mut sum = Sha256::new_with_prefix(self.sum);
        for part in std::iter::once(&kind).chain(words) {
            sum.update((part.len() as u64).to_le_bytes());
            sum.update(part);
        }
        self.sum = sum.finalize().into();
        if !self.kinds.contains(&kind) {
            self.kinds.push(kind);
        }
    }
    /// "new issue is", "new issue and comment are".
    pub fn words(&self) -> String {
        match self.kinds.split_last() {
            Some((one, [])) => format!("{one} is"),
            Some((last, rest)) => format!("{} and {last} are", rest.join(", ")),
            None => String::new(),
        }
    }
}

fn text(v: &Value, k: &str) -> TextEdit {
    TextEdit::new(v[k].as_str().unwrap_or_default())
}
fn waiting(p: &Pending) -> Value {
    json!({"key": p.key, "op": p.op, "input": p.input, "base": p.base_rev})
}
fn write_of(v: &Value) -> Pending {
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    Pending {
        key: s("key"),
        op: s("op"),
        input: v["input"].clone(),
        base_rev: s("base"),
    }
}
fn typed_in(of: &HashMap<String, TextEdit>) -> Value {
    let open = of.iter().filter(|(_, e)| typed(e));
    open.map(|(id, e)| (id.clone(), json!(e.text))).collect()
}
fn dialog(kind: &str, d: &Draft) -> Value {
    json!({"key": d.replaces, "kind": kind, "title": d.title.text, "body": d.desc.text, "project": d.project,
        "prio": d.prio, "who": d.who, "lead": d.lead, "target": d.target})
}
fn draft_of(d: &Value) -> Draft {
    let s = |k: &str| d[k].as_str().unwrap_or_default().to_string();
    Draft {
        title: text(d, "title"),
        desc: text(d, "body"),
        project: s("project"),
        prio: d["prio"].as_u64().unwrap_or(2) as u8,
        who: s("who"),
        lead: s("lead"),
        target: s("target"),
        replaces: d["key"].as_str().map(String::from),
    }
}

impl State {
    /// All of it.
    fn drafts(&self) -> Value {
        let mut comments = typed_in(&self.comments);
        let mut refused: Vec<_> = self.refused_comments.iter().map(waiting).collect();
        if typed(&self.comment) {
            let of = self.editing_comment.as_ref();
            match refused
                .iter_mut()
                .find(|p| Some(&p["key"]) == of.map(|k| json!(k)).as_ref())
            {
                Some(p) => p["input"]["body"] = json!(self.comment.text),
                None => comments[&self.comment_on] = json!(self.comment.text),
            }
        } else if let Some(key) = &self.editing_comment {
            refused.retain(|p| p["key"] != json!(key));
        }
        let mut dialogs = vec![];
        if self.holding() {
            match self.dialog() {
                Some(Overlay::NewIssue) => dialogs.push(dialog("issue", &self.draft)),
                Some(Overlay::NewProject) => dialogs.push(dialog("project", &self.draft)),
                Some(Overlay::Question { issue }) => dialogs
                    .push(json!({"kind": "question", "issue": issue, "text": self.question.text})),
                _ => {}
            }
        }
        dialogs.extend(self.returning.iter().cloned());
        dialogs.extend(self.refused_drafts.iter().map(|d| dialog("issue", d)));
        // The evidence somebody is writing belongs to every change it is for.
        let proof = json!({"note": self.evidence.text, "source_ref": self.source_ref.text});
        let mut proofs: Vec<_> = self
            .awaiting_proof
            .iter()
            .enumerate()
            .map(|(n, (op, base, input, _))| {
                let mut input = input.clone();
                input["evidence"] = proof.clone();
                // What it takes the place of, as in `Act::SubmitEvidence`.
                let key = self.refused_proof.as_deref().filter(|_| n == 0);
                json!({"key": key.unwrap_or_default(), "op": op, "input": input, "base": base})
            })
            .collect();
        proofs.extend(self.refused_proofs.iter().map(waiting));
        let mut contacts = self.contacts.half.clone();
        contacts.extend(self.contacts.typed_half());
        let line = Some(&self.contacts.add).filter(|e| typed(e));
        let lines: Vec<_> = line.iter().map(|e| &e.text).collect();
        json!({"contacts": contacts, "contact_lines": lines, "comments": comments, "refused": refused, "answers": typed_in(&self.reply),
            "dialogs": dialogs, "proofs": proofs})
    }

    /// What of it a person would lose if the window went now. With a workspace that is nothing: all of
    /// it is on the disk after [`State::keep_text`]. The sample has no disk.
    pub(crate) fn unsent(&self) -> Option<Unsent> {
        let mut all = Unsent::default();
        if !self.stored() {
            let kept = self.drafts();
            let list = |k: &str| kept[k].as_array().cloned().unwrap_or_default();
            for d in list("dialogs") {
                let kind = match d["kind"].as_str() {
                    Some("project") => "new project",
                    Some("question") => "question",
                    _ => "new issue",
                };
                all.add(kind, &[&d.to_string()]);
            }
            for p in list("proofs") {
                all.add("change", &[&p.to_string()]);
            }
            for p in list("refused") {
                all.add("comment", &[&p.to_string()]);
            }
            for (kind, of) in [("note", "contacts"), ("new contact", "contact_lines")] {
                for v in list(of) {
                    all.add(kind, &[&v.to_string()]);
                }
            }
            for (kind, of) in [("comment", "comments"), ("answer", "answers")] {
                for (id, words) in kept[of].as_object().into_iter().flatten() {
                    all.add(kind, &[id, &words.to_string()]);
                }
            }
        }
        for (page, t) in &self.wiki.stranded {
            all.add("page", &[page, &t.title, &t.md]);
        }
        (!all.kinds.is_empty()).then_some(all)
    }
    /// Whether the store takes drafts. Before the first list nobody knows what it already holds.
    fn stored(&self) -> bool {
        self.drafts_known && self.live.as_ref().is_some_and(|l| !l.gone())
    }
    fn keep_drafts(&mut self) {
        if !self.stored() {
            return;
        }
        let drafts = self.drafts();
        let empty = |v: &Value| match v {
            Value::Array(a) => a.is_empty(),
            Value::Object(o) => o.is_empty(),
            _ => true,
        };
        let none = drafts.as_object().is_some_and(|o| o.values().all(empty));
        self.drafts_kept = !none;
        if let Some(live) = &mut self.live {
            live.drafts((!none).then_some(drafts));
        }
    }
    /// After something was sent, the disk must not offer it again.
    pub(super) fn refresh_drafts(&mut self) {
        if self.drafts_kept {
            self.keep_drafts();
        }
    }
    /// Puts every typed word on this disk and waits until it is there. Never waits for the network.
    /// Whoever clears the screen asks this first, and clears nothing if it fails.
    pub(crate) fn keep_text(&mut self) -> Result<(), String> {
        for keep in KEEPERS {
            keep(self);
        }
        self.live.as_mut().map_or(Ok(()), |l| l.settle())
    }

    /// What the last window left behind.
    pub(super) fn bring_back(&mut self, drafts: Option<Value>) {
        // A window that kept its text knows better than the disk.
        if std::mem::replace(&mut self.drafts_known, true) {
            return;
        }
        let Some(d) = self.typed_last.take().or(drafts) else {
            return;
        };
        self.drafts_kept = true;
        let list = |k: &str| d[k].as_array().cloned().unwrap_or_default();
        for (of, to) in [
            ("comments", &mut self.comments),
            ("answers", &mut self.reply),
        ] {
            for (id, words) in d[of].as_object().into_iter().flatten() {
                let words = words.as_str().unwrap_or_default();
                to.entry(id.clone()).or_insert_with(|| TextEdit::new(words));
            }
        }
        if !typed(&self.comment)
            && let Some(words) = self.comments.remove(&self.comment_on)
        {
            caret::put(&mut self.comment, &words.text);
        }
        for p in list("refused").iter().map(write_of) {
            // The store may have brought it already, without what was typed since.
            match self.refused_comments.iter_mut().find(|x| x.key == p.key) {
                Some(x) => x.input = p.input,
                None => self.refused_comments.push_back(p),
            }
        }
        // The same for the other two: under its key each comes back once, with the newest words.
        for p in list("proofs").iter().map(write_of) {
            let same = |key: &str| !key.is_empty() && key == p.key;
            if self.refused_proof.as_deref().is_some_and(same) {
                let of = |k: &str| p.input["evidence"][k].as_str().unwrap_or_default();
                caret::put(&mut self.evidence, of("note"));
                caret::put(&mut self.source_ref, of("source_ref"));
            } else if let Some(x) = self.refused_proofs.iter_mut().find(|x| same(&x.key)) {
                x.input = p.input;
            } else {
                self.refused_proofs.push_back(p);
            }
        }
        for d in list("dialogs") {
            let open = std::iter::once(&mut self.draft).chain(&mut self.refused_drafts);
            let mut open = open.filter(|x| x.replaces.is_some());
            match open.find(|x| d["key"].as_str() == x.replaces.as_deref()) {
                Some(x) => *x = draft_of(&d),
                None => self.returning.push_back(d),
            }
        }
        self.contacts.half.extend(list("contacts"));
        self.contacts.take_half();
        if !typed(&self.contacts.add) {
            let lines = list("contact_lines");
            let lines = lines.iter().filter_map(Value::as_str).collect::<Vec<_>>();
            if !lines.is_empty() {
                caret::put(&mut self.contacts.add, &lines.join("\n"));
            }
        }
        self.offer_comment();
    }
    /// One dialog at a time comes back, once nothing else is open.
    pub(super) fn offer_dialog(&mut self) {
        if self.ov.is_some() {
            return;
        }
        let Some(d) = self.returning.pop_front() else {
            return;
        };
        let s = |k: &str| d[k].as_str().unwrap_or_default().to_string();
        if d["kind"] == "question" {
            self.question = text(&d, "text");
            self.ov = Some(Overlay::Question { issue: s("issue") });
            return;
        }
        self.draft = draft_of(&d);
        self.ov = Some(if d["kind"] == "project" {
            Overlay::NewProject
        } else {
            Overlay::NewIssue
        });
    }

    /// The login ended. The screen is cleared once every word on it is on the disk, and not before.
    /// True if it is cleared.
    pub(crate) fn close(&mut self, why: String) -> bool {
        // Nothing of the workspace is on screen, only what somebody typed over the empty window.
        if !self.drafts_known && self.db.who.is_empty() {
            self.locked = Some(why);
            return true;
        }
        let news = self.closing.as_ref() != Some(&why) || self.toast.is_none();
        match self.keep_text() {
            Err(e) if !self.gone() || self.unsent().is_some() => {
                if news {
                    self.say(format!("{why} {e}"), ToastAct::None);
                }
                self.closing = Some(why);
                self.after(2.0, Timer::Close);
                false
            }
            _ => {
                let last = self.drafts();
                self.lock(why);
                self.typed_last = Some(last);
                true
            }
        }
    }
    pub(super) fn gone(&self) -> bool {
        self.live.as_ref().is_some_and(|l| l.gone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::edit::Spot;
    use crate::state::contacts::ContactAct;
    use crate::state::wiki::Do;

    /// Every place to type in that is about the workspace: its name, how to get there, the word, and
    /// typing it. Left out: the search and the address of a server, which are nobody's work.
    type Field = (
        &'static str,
        Vec<Act>,
        &'static str,
        fn(&mut State, TextEdit),
    );
    fn fields() -> Vec<Field> {
        let contact = |more: Option<ContactAct>| {
            let open = Act::Contact(ContactAct::Open("lena".into()));
            [open].into_iter().chain(more.map(Act::Contact)).collect()
        };
        let issue = || vec![Act::Open("Z-58".into())];
        let page = || vec![Act::OpenPage("payments".into())];
        let new = || vec![Act::New(String::new())];
        const W: &str = "TypedWord";
        vec![
            ("comment", issue(), W, |s, e| s.comment = e),
            ("title of an issue", issue(), W, |s, e| s.title_edit = e),
            ("text of an issue", issue(), W, |s, e| s.desc_edit = e),
            ("answer", vec![Act::Go(Screen::Inbox)], W, |s, e| {
                let ask = s.db.inbox[0].id.clone();
                s.reply.insert(ask, e);
            }),
            ("name of a contact", contact(None), W, |s, e| {
                s.contacts.name = e
            }),
            ("company", contact(None), W, |s, e| s.contacts.company = e),
            ("email", contact(None), "typed@example.com", |s, e| {
                s.contacts.email = e;
            }),
            ("phone", contact(None), "+49 30 5550 199", |s, e| {
                s.contacts.phone = e;
            }),
            ("step", contact(None), W, |s, e| s.contacts.step = e),
            ("note", contact(None), W, |s, e| s.contacts.note = e),
            (
                "who was there",
                contact(Some(ContactAct::Meeting(true))),
                W,
                |s, e| {
                    s.contacts.with = e;
                },
            ),
            (
                "correction of a note",
                contact(Some(ContactAct::FixNote("mara Dec 9".into()))),
                W,
                |s, e| {
                    s.contacts.fix = Some("mara Dec 9".into());
                    s.contacts.words = e;
                },
            ),
            (
                "line of a new contact",
                vec![
                    Act::OpenProject("checkout".into()),
                    Act::Contact(ContactAct::Start),
                ],
                W,
                |s, e| s.contacts.add = e,
            ),
            ("title of a page", page(), W, |s, e| {
                s.wiki.title = e;
                s.wiki_titled(&mut Tx::default());
            }),
            ("part of a page", page(), W, |s, e| {
                let spot = Spot::from(s.wiki.ed.doc.blocks[0].id);
                *s.wiki.ed.field(spot).unwrap() = e;
                s.wiki_typed(spot, &mut Tx::default());
            }),
            ("title of a new issue", new(), W, |s, e| s.draft.title = e),
            ("text of a new issue", new(), W, |s, e| s.draft.desc = e),
            ("name of a new project", vec![Act::NewProject], W, |s, e| {
                s.draft.title = e;
            }),
            (
                "question",
                vec![Act::Status(vec!["Z-58".into()], St::Needs)],
                W,
                |s, e| {
                    s.question = e;
                },
            ),
        ]
    }
    /// Everything a click, a key or a link can do to a place somebody types in.
    fn ways() -> Vec<Act> {
        use ContactAct as C;
        vec![
            Act::Go(Screen::Inbox),
            Act::Go(Screen::Issues),
            Act::Go(Screen::Projects),
            Act::OpenVault,
            Act::OpenProject("checkout".into()),
            Act::OpenProject("import".into()),
            Act::OpenPage("payments".into()),
            Act::OpenPage("import".into()),
            Act::Wiki(Do::New(None)),
            Act::Wiki(Do::Archive("import".into())),
            Act::Wiki(Do::History),
            Act::Wiki(Do::More),
            Act::Item("a2".into()),
            Act::Open("Z-58".into()),
            Act::Open("Z-59".into()),
            Act::Close,
            Act::View("All".into()),
            Act::Answer("Z-58".into()),
            Act::ProjectTab(PTab::Roadmap),
            Act::Board(true),
            Act::Team,
            Act::Palette,
            Act::Shortcuts,
            Act::Connect,
            Act::New(String::new()),
            Act::NewProject,
            Act::Status(vec!["Z-59".into()], St::Needs),
            Act::Contact(C::Open("tom".into())),
            Act::Contact(C::Open("lena".into())),
            Act::Contact(C::Tab(false)),
            Act::Contact(C::Tab(true)),
            Act::Contact(C::Board(true)),
            Act::Contact(C::Start),
            Act::Contact(C::Close),
            Act::Contact(C::Meeting(false)),
            Act::Contact(C::FixNote("claude-mara Dec 22".into())),
            Act::Contact(C::RemoveNote("claude-mara Dec 22".into())),
            Act::Contact(C::Archive("tom".into())),
        ]
    }
    /// The word is in what goes to the disk, or it was saved.
    fn has(s: &State, word: &str) -> bool {
        s.drafts().to_string().contains(word) || format!("{:?}", s.db).contains(word)
    }

    /// Nothing a person typed is gone, wherever they go next: the window may close right after, and
    /// the next one has it.
    #[test]
    fn no_way_out_of_a_field_loses_what_is_in_it() {
        let mut lost = vec![];
        for (name, there, word, write) in fields() {
            for way in ways() {
                let mut s = State::mock();
                let mut tx = Tx::default();
                for act in there.clone() {
                    s.run(act, &mut tx);
                }
                write(&mut s, TextEdit::new(word));
                assert!(
                    s.unsent().is_some()
                        || s.open.is_some()
                        || s.contacts.open.is_some()
                        || s.wiki_unsaved(),
                    "{name}: nothing is open"
                );
                s.run(way.clone(), &mut tx);
                for keep in KEEPERS {
                    keep(&mut s);
                }
                let kept = has(&s, word);
                // The next start knows what was saved and what was on the disk.
                let mut next = State::mock();
                next.db = s.db.clone();
                next.bring_back(Some(s.drafts()));
                if !kept || !has(&next, word) {
                    lost.push(format!("{name}, {way:?}, before the quit: {kept}"));
                }
            }
        }
        assert!(lost.is_empty(), "{}:\n{}", lost.len(), lost.join("\n"));
    }
    /// Nothing works on the disk any more. Then only the window has a page, and it says so wherever
    /// somebody went since.
    #[test]
    fn a_page_without_a_disk_is_asked_about() {
        let mut tx = Tx::default();
        let mut s = State::mock();
        s.live = Some(sync::Handle::ended());
        s.run(Act::OpenPage("payments".into()), &mut tx);
        assert_eq!(s.unsent(), None);
        s.wiki.title = TextEdit::new("TypedWord");
        s.wiki_titled(&mut tx);
        s.run(Act::OpenPage("import".into()), &mut tx);
        assert!(s.keep_text().is_err());
        assert_eq!(s.unsent().unwrap().words(), "page is");
    }
    /// And it is where it was typed, once.
    #[test]
    fn a_contact_gives_back_what_was_typed_about_it() {
        let mut tx = Tx::default();
        let open = |id: &str| Act::Contact(ContactAct::Open(id.into()));
        let mut s = State::mock();
        s.run(open("lena"), &mut tx);
        s.run(Act::Contact(ContactAct::Meeting(true)), &mut tx);
        s.contacts.day = 2;
        s.contacts.with = TextEdit::new("Lena, Leo");
        s.contacts.note = TextEdit::new("About Lena");
        s.contacts.step = TextEdit::new("Call Lena");
        s.run(open("tom"), &mut tx);
        assert!(!typed(&s.contacts.note) && !s.contacts.meeting);
        s.contacts.note = TextEdit::new("About Tom");
        // Quit and start again.
        let mut next = State::mock();
        next.bring_back(Some(s.drafts()));
        for _ in 0..2 {
            next.run(open("lena"), &mut tx);
            let c = &next.contacts;
            let got = [&c.note, &c.step, &c.with].map(|e| e.text.as_str());
            assert_eq!(got, ["About Lena", "Call Lena", "Lena, Leo"]);
            assert_eq!((c.meeting, c.day), (true, 2));
            next.run(open("tom"), &mut tx);
            assert_eq!(next.contacts.note.text, "About Tom");
            assert!(!next.contacts.meeting);
        }
        next.run(Act::Contact(ContactAct::SaveNote), &mut tx);
        next.run(Act::Contact(ContactAct::Close), &mut tx);
        next.run(open("tom"), &mut tx);
        assert_eq!(next.contacts.note.text, "", "saved, and still offered");
        assert_eq!(next.drafts()["contacts"].as_array().unwrap().len(), 1);
    }
    /// Somebody else removes what a person types about.
    #[test]
    fn what_goes_away_under_a_text_does_not_take_it_along() {
        let mut tx = Tx::default();
        let mut s = State::mock();
        s.run(Act::Contact(ContactAct::Open("lena".into())), &mut tx);
        s.contacts.fix = Some("mara Dec 9".into());
        s.contacts.words = TextEdit::new("Corrected");
        let mut db = s.db.clone();
        let notes = &mut db.contact_mut("lena").unwrap().notes;
        notes.retain(|n| n.id != "mara Dec 9");
        s.replace_db(db.clone());
        assert_eq!(s.contacts.note.text, "Corrected");
        db.contacts.clear();
        s.replace_db(db);
        assert!(has(&s, "Corrected"));
    }
}
