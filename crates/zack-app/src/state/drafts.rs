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

/// Seconds until what somebody types is on the disk.
const TYPING: f64 = 1.0;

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
            Some((one, [])) => t!("drafts.is", one = one),
            Some((last, rest)) => t!("drafts.and_are", join = rest.join(", "), last = last),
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
/// It waits until somebody opens it, also after a restart. One that was open comes back by itself.
pub(super) fn laid(mut d: Value) -> Value {
    d["shut"] = json!(true);
    d
}
/// What the search calls it.
pub(super) fn name(d: &Value) -> String {
    let of = |k: &str| {
        let words = d[k].as_str().unwrap_or_default();
        words.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let (kind, words) = match d["kind"].as_str() {
        Some("project") => (t!("drafts.new_project"), [of("title"), of("body")]),
        Some("question") => (t!("drafts.question"), [of("text"), String::new()]),
        // Two of them can wait for one issue, so it says what is new.
        Some("evidence") => {
            let input = &d["changes"][0]["input"];
            let new = [
                &input["patch"]["title"],
                &input["patch"]["body"],
                &input["title"],
            ];
            let new = new.into_iter().find_map(Value::as_str);
            let words: Vec<_> = new.into_iter().flat_map(str::split_whitespace).collect();
            let words = [words.join(" "), of("note")];
            let words: Vec<_> = words.into_iter().filter(|w| !w.is_empty()).collect();
            (t!("drafts.evidence"), [words.join(", "), String::new()])
        }
        Some("plan") => (t!("drafts.change"), [of("text"), of("days")]),
        Some("view") => (t!("linear-lists.view"), [of("text"), String::new()]),
        _ => (t!("drafts.new_issue"), [of("title"), of("body")]),
    };
    let [first, second] = words;
    let words = if first.is_empty() { second } else { first };
    match words.is_empty() {
        true => t!("drafts.continue_2", kind = kind),
        false => t!("drafts.continue", kind = kind, words = words),
    }
}

fn texts(v: &Value) -> Vec<String> {
    serde_json::from_value(v.clone()).unwrap_or_default()
}

/// What a save of a page does besides its text: another address, its end, where its words are from.
fn besides(input: &Value) -> [&Value; 3] {
    let moved = input["slug"] != input["base"]["slug"];
    let slug = if moved { &input["slug"] } else { &Value::Null };
    [slug, &input["archived"], &input["from"]]
}

impl State {
    /// Whom and what it names by their lasting IDs, so it finds them again whatever they are called by
    /// then.
    pub(super) fn dialog_of(&self, kind: &str, d: &Draft) -> Value {
        json!({"key": d.replaces, "kind": kind, "title": d.title.text, "body": d.desc.text,
            "project": self.db.lasting_project(&d.project), "prio": d.prio,
            "who": self.db.lasting_person(&d.who), "lead": self.db.lasting_person(&d.lead),
            "target": d.target, "tier": d.kind, "private": d.private, "proof": d.proof,
            "line": d.line, "due": d.due, "took": d.took, "labels": d.labels,
            "about": crate::model::about(&d.about),
            "more": d.more.value()})
    }
    fn draft_of(&self, d: &Value) -> Draft {
        let s = |k: &str| d[k].as_str().unwrap_or_default();
        let person = |k: &str| self.db.person(s(k)).map_or(s(k), |w| &w.id).to_string();
        let project = self.db.project(s("project"));
        Draft {
            title: text(d, "title"),
            desc: text(d, "body"),
            project: project.map_or(s("project"), |p| &p.id).into(),
            prio: d["prio"].as_u64().unwrap_or(2) as u8,
            who: person("who"),
            lead: person("lead"),
            target: s("target").into(),
            kind: d["tier"].as_str().unwrap_or("firma").into(),
            private: d["private"] == true,
            line: d["line"] == true,
            // Null is a form that says nothing about a day. That somebody wants none is only lost.
            due: serde_json::from_value(d["due"].clone())
                .ok()
                .flatten()
                .map(Some),
            took: s("took").into(),
            labels: texts(&d["labels"]),
            about: crate::model::read_about(&d["about"]),
            more: templates::More::read(&d["more"]),
            replaces: d["key"].as_str().map(String::from),
            proof: [0, 1].map(|n| d["proof"][n].as_str().unwrap_or_default().to_string()),
        }
    }
    /// The number and the title of what a closed dialog is about.
    pub(super) fn about(&self, d: &Value) -> (String, String) {
        let id = match d["kind"].as_str() {
            Some("question") => &d["issue"],
            Some("evidence") => &d["changes"][0]["input"]["id"],
            _ => &Value::Null,
        };
        let id = id.as_str().unwrap_or_default();
        if let Some(i) = self.db.issue(id) {
            return (i.number().into(), i.title.clone());
        }
        let here = |p: &&Arc<Page>| p.remote.as_ref().is_some_and(|r| r.id == id);
        let page = self.db.pages.iter().find(here);
        (
            String::new(),
            page.map(|p| p.name.clone()).unwrap_or_default(),
        )
    }

    /// All of it.
    pub(super) fn drafts(&self) -> Value {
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
        if self.holding()
            && let Some(open) = self.dialog()
            && !matches!(open, Overlay::Evidence)
        {
            dialogs.extend(self.written(open));
        }
        dialogs.extend(self.returning.iter().cloned());
        dialogs.extend(self.laid.iter().cloned());
        // The evidence somebody is writing belongs to every change it is for.
        let mut proofs = self.changes();
        // The store offers a refused change again whenever it opens, so its words go with it.
        dialogs.retain(|d| match d["changes"].as_array() {
            Some(changes) if d["changes"][0]["key"] != "" => {
                proofs.extend(changes.iter().cloned());
                false
            }
            _ => true,
        });
        proofs.extend(self.refused_proofs.iter().map(waiting));
        let mut fields: Vec<_> = self.edited_issue().into_iter().collect();
        fields.extend(crm_record::edited(self));
        fields.extend(self.unfinished.iter().cloned());
        json!({"comments": comments, "revisions": self.revision_drafts(), "refused": refused, "answers": typed_in(&self.reply), "begun": self.props.begun, "plans": self.begun_plans(),
            "dialogs": dialogs, "proofs": proofs, "fields": fields, "house": self.house.unsaved(),
            "crm": self.crm_drafts()})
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
                    Some("project") => t!("drafts.new_project"),
                    Some("question") => t!("drafts.question"),
                    Some("evidence" | "plan") => t!("drafts.change"),
                    Some("view") => t!("linear-lists.view"),
                    _ => t!("drafts.new_issue"),
                };
                all.add(kind, &[&d.to_string()]);
            }
            for p in list("proofs").into_iter().chain(list("fields")) {
                all.add(t!("drafts.change"), &[&p.to_string()]);
            }
            for p in list("refused") {
                all.add(t!("drafts.comment"), &[&p.to_string()]);
            }
            for (kind, of) in [
                (t!("drafts.comment"), "comments"),
                (t!("edit.correction"), "revisions"),
                (t!("drafts.answer"), "answers"),
                (t!("drafts.house_rule"), "house"),
                ("sub-issue", "begun"),
                (t!("drafts.change"), "plans"),
                (t!("drafts.change"), "crm"),
            ] {
                for (id, words) in kept[of].as_object().into_iter().flatten() {
                    all.add(kind, &[id, &words.to_string()]);
                }
            }
        }
        // They are only in this window. The recording is still there, but writing it down took long.
        for i in self.adding.written() {
            if let adding::Stage::Ready(p) | adding::Stage::Failed(_, Some(p)) = &i.stage {
                all.add(t!("voice.transcript"), &[&i.name, &p.md]);
            }
        }
        for (page, t) in &self.wiki.stranded {
            all.add(t!("drafts.page"), &[page, &t.title, &t.md]);
        }
        (!all.kinds.is_empty()).then_some(all)
    }
    /// Whether the store takes drafts. Before the first list nobody knows what it already holds.
    fn stored(&self) -> bool {
        self.drafts_known && self.live.as_ref().is_some_and(|l| !l.gone())
    }
    fn keep_drafts(&mut self) {
        if self.stored() {
            let now = self.drafts_now();
            self.hand_over(now);
        }
    }
    /// After every action: what was typed until then is on the disk, and what was sent or thrown away
    /// is not offered again.
    pub(crate) fn refresh_drafts(&mut self) {
        if self.stored() {
            let now = self.drafts_now();
            if now != self.drafts_last {
                self.hand_over(now);
            }
        }
    }
    /// While somebody types, no action comes. What they typed is on the disk after a moment all the
    /// same, or a crash would take it.
    pub(super) fn keep_typing(&mut self) {
        if self.stored()
            && self.writing()
            && !self.waits_for_drafts()
            && self.drafts_now() != self.drafts_last
        {
            self.after(TYPING, Timer::Drafts);
        }
    }
    pub(crate) fn waits_for_drafts(&self) -> bool {
        let mut all = self.pending.iter().chain(&self.timers);
        all.any(|x| x.1 == Timer::Drafts)
    }
    fn hand_over(&mut self, drafts: Option<Value>) {
        self.drafts_last.clone_from(&drafts);
        if let Some(live) = &mut self.live {
            live.drafts(drafts);
        }
    }
    /// `None` if nobody typed anything.
    fn drafts_now(&self) -> Option<Value> {
        Some(self.drafts()).filter(crate::store::holds_text)
    }
    /// Puts every typed word on this disk and waits until it is there. Never waits for the network.
    /// Whoever clears the screen asks this first, and clears nothing if it fails.
    pub(crate) fn keep_text(&mut self) -> Result<(), String> {
        for keep in KEEPERS {
            keep(self);
        }
        self.on_disk()
    }
    /// Until what the store has been given is on the disk.
    fn on_disk(&mut self) -> Result<(), String> {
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
        self.drafts_last = Some(d.clone());
        self.restore_revisions(&d["revisions"]);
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
        for (id, words) in d["begun"].as_object().into_iter().flatten() {
            let begun = self.props.begun.entry(id.clone());
            begun.or_insert_with(|| words.as_str().unwrap_or_default().into());
        }
        for (slot, words) in d["plans"].as_object().into_iter().flatten() {
            let begun = self.plan.begun.entry(slot.clone());
            begun.or_insert_with(|| words.as_str().unwrap_or_default().into());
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
            // The store may have brought a refused one already, without what was typed since.
            let key = d["key"].as_str();
            if key.is_some() && key == self.draft.replaces.as_deref() {
                self.draft = self.draft_of(&d);
            } else if let Some(x) = self
                .laid
                .iter_mut()
                .find(|x| key.is_some() && x["key"].as_str() == key)
            {
                *x = laid(d);
            } else if d["shut"] == true {
                self.laid.push(d);
            } else {
                self.returning.push_back(d);
            }
        }
        self.unfinished = list("fields");
        self.house.bring_back(&d["house"]);
        self.crm_bring_back(&d["crm"]);
        // Before 1.1 a project had an editor of its own for them.
        for half in list("contacts") {
            crm_record::from_before(self, &half);
        }
        self.offer_comment();
    }
    /// The last window ended while somebody typed in a field that saves itself once it is left. It is
    /// left now. True if something was saved.
    pub(super) fn finish_fields(&mut self) -> bool {
        if self.unfinished.is_empty() {
            return false;
        }
        let contacts = !self.off(zack_proto::parts::Part::Contacts);
        // Until 1.1 only contacts had such fields.
        let record = |v: &Value| match v["contact"].as_str() {
            Some(id) => Some(RecordId::new(CrmKind::Contact, id)),
            None => Some(RecordId::new(
                serde_json::from_value(v["record"]["kind"].clone()).ok()?,
                v["record"]["id"].as_str()?,
            )),
        };
        let here = |v: &Value| {
            let named = |r| self.db.record_name(&r).is_some();
            self.db
                .issue(v["issue"].as_str().unwrap_or_default())
                .is_some()
                || contacts && record(v).is_some_and(named)
        };
        let all = std::mem::take(&mut self.unfinished).into_iter();
        let (ready, later) = all.partition::<Vec<_>, _>(here);
        self.unfinished = later;
        if ready.is_empty() {
            return false;
        }
        for mut v in ready {
            // Another window saved it meanwhile.
            if let (Some(i), Some(patch)) = (
                v["issue"].as_str().and_then(|id| self.db.issue(id)),
                v["patch"].as_object_mut(),
            ) {
                patch.retain(|k, new| *new != **if k == "title" { &i.title } else { &i.desc });
                if patch.is_empty() {
                    continue;
                }
            }
            let seen = v["seen"]
                .is_object()
                .then(|| sync::Seen::waited(&v["seen"]));
            let Some(on) = record(&v) else {
                self.save_issue(&v, seen);
                continue;
            };
            let new = if v["contact"].is_string() {
                // Fields of the editor before 1.1, by their place in it. A company was a text there.
                let keys = ["name", "", "email", "phone", "role", "website"];
                let new = keys
                    .iter()
                    .zip(v["fields"].as_array().into_iter().flatten());
                let new = new.filter(|(key, new)| !key.is_empty() && !new.is_null());
                let none = |v: &Value| if v == "" { Value::Null } else { v.clone() };
                let new = new.map(|(key, new)| ((*key).to_owned(), none(new)));
                new.collect()
            } else {
                v["patch"].take()
            };
            crm_record::finish(self, &on, new, seen);
        }
        // Also where nothing was left to save, nothing of it waits for another start.
        self.refresh_drafts();
        true
    }
    /// One dialog at a time comes back, once nothing else is open.
    pub(super) fn offer_dialog(&mut self) {
        if self.ov.is_some() {
            return;
        }
        let Some(d) = self.returning.pop_front() else {
            return;
        };
        self.resume(d);
    }

    // ── Dialogs ────────────────────────────────────────────────────────────

    /// The changes that wait for evidence, with what is typed of it.
    fn changes(&self) -> Vec<Value> {
        let proof = json!({"note": self.evidence.text, "source_ref": self.source_ref.text});
        let each = self.awaiting_proof.iter().enumerate();
        each.map(|(n, (op, base, input, seen))| {
            let mut input = input.clone();
            input["evidence"] = proof.clone();
            // What it takes the place of, as in `Act::SubmitEvidence`.
            let key = self.refused_proof.as_deref().filter(|_| n == 0);
            json!({"key": key.unwrap_or_default(), "op": op, "input": input, "base": base,
                "seen": seen.as_ref().map(sync::Seen::written)})
        })
        .collect()
    }
    /// The form that was filled in for what waits for evidence.
    fn form(&self) -> Option<Overlay> {
        self.awaiting_proof
            .iter()
            .find_map(|(op, base, ..)| match (op.as_str(), base.as_str()) {
                ("issue.create", _) => Some(Overlay::NewIssue),
                ("project.save", "0") => Some(Overlay::NewProject),
                _ => None,
            })
    }
    /// The form of a new issue that was not taken.
    pub(super) fn issue_draft(&self, f: &Value) -> Draft {
        let s = |k: &str| f[k].as_str().unwrap_or_default();
        let prio = PRIORITY_WIRE.iter().position(|v| s("priority") == *v);
        // One that is gone keeps its place, so the dialog can say so.
        let project = self.db.project(s("project"));
        Draft {
            title: text(f, "title"),
            desc: text(f, "body"),
            private: s("scope") == "private",
            due: s("due_on").parse().ok().map(Some),
            labels: texts(&f["labels"]),
            about: crate::model::read_about(&f["about"]),
            more: templates::More::default(),
            prio: prio.unwrap_or(0) as u8,
            who: self
                .db
                .person(s("assignee"))
                .map_or(s("assignee"), |w| &w.id)
                .into(),
            project: project.map_or(s("project"), |p| &p.id).into(),
            ..draft()
        }
    }
    /// The form of a new project that was not taken.
    pub(super) fn project_draft(&self, input: &Value) -> Draft {
        let mut d = draft();
        (d.title, d.desc) = (text(input, "name"), text(input, "goal"));
        // Somebody who is gone keeps their place, so the dialog can say so.
        let lead = input["lead_id"].as_str().unwrap_or_default();
        d.lead = self.db.person(lead).map_or(lead, |w| &w.id).into();
        d.kind = input["tier"].as_str().unwrap_or("firma").into();
        let day = input["target_date"].as_str().unwrap_or_default();
        if let Ok(day) = day.parse::<chrono::NaiveDate>() {
            d.target = day.format("%b %d %Y").to_string();
        }
        d
    }
    /// A dialog the way the disk has it. `None` if nobody typed in it.
    fn written(&self, open: &Overlay) -> Option<Value> {
        let issue = |kind, d: &Draft| {
            (typed(&d.title) || typed(&d.desc) || d.replaces.is_some())
                .then(|| self.dialog_of(kind, d))
        };
        match open {
            Overlay::NewIssue => issue("issue", &self.draft),
            Overlay::NewProject => issue("project", &self.draft),
            Overlay::Question { issue } => typed(&self.question)
                .then(|| json!({"kind": "question", "issue": issue, "text": self.question.text})),
            Overlay::Evidence => {
                // A new title or text was typed as well. Only a new page has no place for its text yet.
                let text = |(_, base, i, _): &(String, String, Value, Option<sync::Seen>)| {
                    let page = i["markdown"].as_str().is_some_and(|m| !m.is_empty());
                    let words = [&i["patch"]["title"], &i["patch"]["body"]];
                    words.iter().any(|v| v.is_string()) || base == "0" && page
                };
                (typed(&self.evidence)
                    || typed(&self.source_ref)
                    || self.awaiting_proof.iter().any(text))
                .then(|| {
                    json!({"kind": "evidence", "note": self.evidence.text,
                        "source_ref": self.source_ref.text, "changes": self.changes()})
                })
            }
            Overlay::Plan(x) => self.plan.touched(x).then(|| self.plan_written(x)),
            Overlay::Feedback => self.feedback_written(),
            Overlay::ViewForm => {
                let form = &self.lists.form;
                form.touched().then(|| form.written())
            }
            _ => None,
        }
    }
    /// Closes a dialog. That is not discarding: what was typed waits, here and on the disk, until the
    /// same dialog opens again. What was behind it is on screen then. False if the disk does not take
    /// the text: the dialog stays, and that is said.
    pub(super) fn lay_by(&mut self, open: Overlay) -> bool {
        self.ov = None;
        if matches!(open, Overlay::Evidence)
            && let Some(form) = self.form()
        {
            self.awaiting_proof.clear();
            self.draft.proof = [&self.evidence, &self.source_ref].map(|e| e.text.clone());
            self.draft.replaces = self.refused_proof.take();
            self.brought = true;
            self.ov = Some(form);
            return true;
        }
        if let Some(d) = self.written(&open) {
            self.laid.push(laid(d));
            // It waits closed now. The disk would have it a second time as one that is still open.
            let open_proof = std::mem::take(&mut self.awaiting_proof);
            if self.stored() {
                self.keep_drafts();
                if let Err(why) = self.on_disk() {
                    self.laid.pop();
                    self.awaiting_proof = open_proof;
                    self.warn(
                        t!("drafts.the_dialog_stays_open", why = why),
                        ToastAct::None,
                    );
                    self.ov = Some(open);
                    return false;
                }
            }
            let said = match &open {
                Overlay::NewIssue => t!("drafts.draft_kept_open_new_issue"),
                Overlay::NewProject => t!("drafts.draft_kept_open_new_project"),
                Overlay::Evidence => t!("drafts.not_sent_search_for_the"),
                _ => t!("drafts.draft_kept"),
            };
            self.say(said, ToastAct::Continue);
        }
        self.wipe(&open);
        true
    }
    fn wipe(&mut self, open: &Overlay) {
        self.brought = false;
        match open {
            Overlay::NewIssue | Overlay::NewProject => self.draft = draft(),
            Overlay::Question { .. } => self.question.clear(),
            Overlay::Feedback => self.feedback = Default::default(),
            Overlay::Evidence => {
                self.awaiting_proof.clear();
                self.refused_proof = None;
                self.evidence.clear();
                self.source_ref.clear();
                if let Some(live) = &mut self.live {
                    // Pages already look as if it had been sent. Show the replica again.
                    live.refresh();
                }
            }
            _ => {}
        }
    }
    /// Something else opens, so every dialog with text in it closes. A choice between two versions
    /// stays. False if the disk does not take the text, so nothing else opens.
    pub(crate) fn lay_all(&mut self) -> bool {
        while self.holding() && !self.deciding() {
            match self.ov.take() {
                Some(Overlay::Menu(m)) => self.ov = m.back.map(|b| *b),
                Some(o) => {
                    if !self.lay_by(o) {
                        return false;
                    }
                }
                None => {}
            }
        }
        true
    }
    /// The latest one that fits.
    pub(super) fn take_laid(&mut self, fits: impl Fn(&Value) -> bool) -> Option<Value> {
        let at = self.laid.iter().rposition(fits)?;
        Some(self.laid.remove(at))
    }
    /// Evidence typed before for the same object. The change it is for comes along with this one. If
    /// they cannot be one, both wait, each with its own evidence.
    pub(super) fn take_proof(&mut self, op: &str, input: &mut Value) -> [String; 2] {
        let carried = self.laid.iter().enumerate().rev().find_map(|(n, d)| {
            let old = &d["changes"][0];
            let one = d["changes"].as_array().is_some_and(|c| c.len() == 1);
            if !one || old["op"] != op || old["input"]["id"] != input["id"] {
                return None;
            }
            if op == "page.save" {
                // The page itself keeps what is written in it. Another place or its end is another change.
                return (besides(&old["input"]) == besides(input)).then(|| (n, input.clone()));
            }
            // Done is not canceled.
            let rest = |v: &Value| {
                let fields = v.as_object().into_iter().flatten();
                let fields =
                    fields.filter(|(k, _)| !["expected", "evidence", "patch"].contains(&&***k));
                fields
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect::<Value>()
            };
            if rest(&old["input"]) != rest(input) {
                return None;
            }
            // Fields are sent one by one, so another field is a change of its own.
            let mut fields = old["input"]["patch"].as_object().into_iter().flatten();
            fields
                .all(|(k, v)| input["patch"].get(k) == Some(v))
                .then(|| (n, input.clone()))
        });
        let Some((n, both)) = carried else {
            return self.refused_note(op, input).unwrap_or_default();
        };
        *input = both;
        let d = self.laid.remove(n);
        let key = d["changes"][0]["key"].as_str().unwrap_or_default();
        self.refused_proof = (!key.is_empty()).then(|| key.into());
        ["note", "source_ref"].map(|k| d[k].as_str().unwrap_or_default().into())
    }
    /// What was typed as evidence for the text of this page and is not sent. It waits with the text.
    fn refused_note(&self, op: &str, input: &Value) -> Option<[String; 2]> {
        let text = op == "page.save" && besides(input) == [&Value::Null; 3];
        let page = input["id"].as_str().filter(|_| text)?;
        self.wiki.proof_for(page).cloned()
    }
    /// The page whose unsaved text this evidence is for. The page knows its newest words.
    fn text_of_page(&self, d: &Value) -> Option<String> {
        let [one] = &d["changes"].as_array()?[..] else {
            return None;
        };
        let input = &one["input"];
        if one["op"] != "page.save" || besides(input) != [&Value::Null; 3] {
            return None;
        }
        let id = input["id"].as_str().filter(|id| self.wiki.has_kept(id))?;
        self.db.page_by(id).map(|p| p.id.clone())
    }
    /// Opens the one with this place in the list.
    pub(super) fn take_up(&mut self, n: usize) {
        let d = self.laid.remove(n);
        let Some(page) = self.text_of_page(&d) else {
            return self.reopen(d);
        };
        // If somebody else changed the same words, the page asks about them first.
        self.laid.push(d);
        self.toast = None;
        self.act(Act::OpenPage(page));
        self.wiki_sync();
        self.act(Act::Wiki(wiki::Do::Again));
    }
    /// Somebody opens it. A notice that said how is answered.
    pub(super) fn reopen(&mut self, d: Value) {
        let answered = [ToastAct::None, ToastAct::Continue];
        if (self.toast.as_ref()).is_some_and(|t| answered.contains(&t.act)) {
            self.toast = None;
        }
        self.resume(d);
    }
    /// Opens it again with every word, the caret behind the last one.
    pub(super) fn resume(&mut self, d: Value) {
        if d["kind"] == "plan" {
            if let Some(form) = self.plan_resumed(&d) {
                self.brought = true;
                self.ov = Some(form);
            }
            return;
        }
        self.brought = true;
        self.ov = Some(match d["kind"].as_str() {
            Some("question") => {
                self.question = text(&d, "text");
                let issue = d["issue"].as_str().unwrap_or_default().into();
                Overlay::Question { issue }
            }
            Some("feedback") => {
                self.feedback_resumed(&d, text(&d, "text"));
                Overlay::Feedback
            }
            Some("evidence") => {
                (self.evidence, self.source_ref) = (text(&d, "note"), text(&d, "source_ref"));
                let changes = d["changes"].as_array().into_iter().flatten();
                let changes = changes.map(|c| (write_of(c), sync::Seen::waited(&c["seen"])));
                let changes: Vec<_> = changes.collect();
                let key = changes.first().map(|(p, _)| p.key.clone());
                self.refused_proof = key.filter(|k| !k.is_empty());
                let changes = changes.into_iter();
                self.awaiting_proof = changes
                    .map(|(p, seen)| (p.op, p.base_rev, p.input, Some(seen)))
                    .collect();
                Overlay::Evidence
            }
            Some("view") => {
                self.lists.form = self.view_form(&d);
                Overlay::ViewForm
            }
            Some("project") => {
                self.draft = self.draft_of(&d);
                Overlay::NewProject
            }
            _ => {
                self.draft = self.draft_of(&d);
                Overlay::NewIssue
            }
        });
    }
    /// The one way to throw typed text away. Undo brings it back.
    pub(super) fn discard(&mut self) {
        self.ov = match self.ov.take() {
            // Evidence for a new issue or project goes with it.
            Some(Overlay::Evidence) if self.form().is_some() => {
                self.lay_by(Overlay::Evidence);
                self.ov.take()
            }
            o => o,
        };
        let Some(open) = self.ov.take() else { return };
        let Some(d) = self.written(&open) else {
            return self.wipe(&open);
        };
        self.wipe(&open);
        for one in d["changes"].as_array().into_iter().flatten() {
            if one["op"] == "page.save" && besides(&one["input"]) == [&Value::Null; 3] {
                self.drop_proof(one["input"]["id"].as_str().unwrap_or_default());
            }
        }
        self.keep_refused(&d, true);
        self.say(t!("state.draft_discarded"), ToastAct::Undo);
        self.kept = Some(Kept::Draft(d));
    }
    /// The store offers what was refused until somebody decided about it.
    pub(super) fn keep_refused(&mut self, d: &Value, kept: bool) {
        let changes = d["changes"].as_array().into_iter().flatten();
        for one in std::iter::once(d).chain(changes) {
            if let Some(key) = one["key"].as_str().filter(|k| !k.is_empty())
                && let Some(live) = &mut self.live
            {
                live.keep(key.into(), kept);
            }
        }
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
                    self.warn(format!("{why} {e}"), ToastAct::None);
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
    use crate::state::crm::CrmAct;
    use crate::state::crm_record::{Adding, Do as Rec, Write};
    use crate::state::wiki::Do;

    fn person(id: &str) -> Act {
        Act::Crm(CrmAct::Open(contact(id)))
    }
    fn contact(id: &str) -> RecordId {
        RecordId::new(CrmKind::Contact, id)
    }
    fn on_page(act: Rec) -> Act {
        Act::Crm(CrmAct::Record(act))
    }

    /// Every place to type in that is about the workspace: its name, how to get there, the word, and
    /// typing it. Left out: the search and the address of a server, which are nobody's work.
    type Field = (
        &'static str,
        Vec<Act>,
        &'static str,
        fn(&mut State, TextEdit),
    );
    fn fields() -> Vec<Field> {
        let field = |name: &str| {
            vec![
                person("lena"),
                on_page(Rec::Edit(contact("lena"), name.into())),
            ]
        };
        let on = |act| vec![person("lena"), on_page(act)];
        let issue = || vec![Act::Open("Z-58".into())];
        let page = || vec![Act::OpenPage("payments".into())];
        let new = || vec![Act::New(String::new())];
        let rules = || vec![Act::OpenPage(zack_proto::HOUSE.into())];
        const W: &str = "TypedWord";
        vec![
            ("comment", issue(), W, |s, e| s.comment = e),
            ("title of an issue", issue(), W, |s, e| s.title_edit = e),
            ("text of an issue", issue(), W, |s, e| s.desc_edit = e),
            ("answer", vec![Act::Go(Screen::Inbox)], W, |s, e| {
                let ask = s.db.inbox[0].id.clone();
                s.reply.insert(ask, e);
            }),
            ("name of a customer", vec![person("lena")], W, |s, e| {
                s.title_edit = e;
            }),
            ("email", field("email"), "typed@example.com", |s, e| {
                s.crm.record.text = e;
            }),
            ("phone", field("phone"), "+49 30 5550 199", |s, e| {
                s.crm.record.text = e;
            }),
            ("website", field("website"), "shop.example", |s, e| {
                s.crm.record.text = e;
            }),
            ("step", on(Rec::New(Adding::Step)), W, |s, e| {
                s.crm.record.line = e;
            }),
            ("person", on(Rec::New(Adding::Person)), W, |s, e| {
                s.crm.record.line = e;
            }),
            ("note", vec![person("lena")], W, |s, e| s.comment = e),
            ("what comes next", on(Rec::Write(Write::Call)), W, |s, e| {
                s.crm.record.then = e;
            }),
            (
                "correction of a note",
                vec![person("lena"), on_page(Rec::Fix("mara Dec 9".into()))],
                W,
                |s, e| s.crm.record.words = e,
            ),
            (
                "feedback",
                vec![Act::Feedback(super::super::feedback::Do::Open)],
                W,
                |s, e| s.feedback.text = e,
            ),
            ("rules of the team", rules(), W, |s, e| {
                s.house.team.text = e
            }),
            ("rules of your own", rules(), W, |s, e| s.house.own.text = e),
            (
                "line of a new contact",
                vec![
                    Act::OpenProject("checkout".into()),
                    Act::Contact(ContactAct::Start),
                ],
                W,
                |s, e| s.crm.lists.add = e,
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
                "new milestone",
                vec![Act::Plan(plan::Do::NewMilestone("checkout".into()))],
                W,
                |s, e| s.plan.text = e,
            ),
            (
                "name of a view",
                vec![Act::Go(Screen::Issues), lists::Do::Form(None).into()],
                W,
                |s, e| s.lists.form.name = e,
            ),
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
            Act::Wiki(Do::New(None, false)),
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
            Act::Feedback(super::super::feedback::Do::Open),
            Act::Connect,
            Act::New(String::new()),
            Act::NewProject,
            Act::Status(vec!["Z-59".into()], St::Needs),
            person("tom"),
            person("lena"),
            Act::Contact(C::Tab(false)),
            Act::Contact(C::Tab(true)),
            Act::Contact(C::Start),
            Act::Go(Screen::Customers),
            on_page(Rec::Write(Write::Call)),
            on_page(Rec::Edit(contact("lena"), "role".into())),
            on_page(Rec::Fix("claude-mara Dec 22".into())),
            on_page(Rec::Forget("claude-mara Dec 22".into())),
            Act::Crm(CrmAct::Archive(vec!["tom".into()])),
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
                        || s.record().is_some()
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
    #[test]
    fn a_comment_correction_without_a_disk_is_asked_about() {
        let mut s = State::mock();
        s.live = Some(sync::Handle::ended());
        s.restore_revisions(&json!({"id":{"rev":"2","body":"Correction"}}));
        let warning = s.unsent().unwrap();
        assert_eq!(warning.words(), "comment correction is");
        s.revisions.get_mut("id").unwrap().text = TextEdit::new("Another correction");
        assert_ne!(s.unsent(), Some(warning));
        s.revisions.clear();
        assert_eq!(s.unsent(), None);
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
        let mut s = State::mock();
        s.run(person("lena"), &mut tx);
        s.run(on_page(Rec::Write(Write::Meeting)), &mut tx);
        s.comment = TextEdit::new("About Lena");
        s.crm.record.then = TextEdit::new("Call Lena");
        s.run(person("tom"), &mut tx);
        assert!(!typed(&s.comment));
        s.run(on_page(Rec::Write(Write::Note)), &mut tx);
        s.comment = TextEdit::new("About Tom");
        // Quit and start again. A window before 1.1 kept the same with other names.
        let before = json!({"contacts": [
            {"contact": "lena", "step": "Call Lena", "note": "About Lena", "with": "Lena, Leo",
                "meeting": true, "day": 2, "fix": null},
            {"contact": "tom", "step": "", "note": "About Tom", "with": "", "meeting": false,
                "day": 0, "fix": null}]});
        for kept in [s.drafts(), before] {
            let mut next = State::mock();
            next.bring_back(Some(kept));
            for _ in 0..2 {
                next.run(person("lena"), &mut tx);
                let x = &next.crm.record;
                let got = [&next.comment, &x.then].map(|e| e.text.as_str());
                assert_eq!(got, ["About Lena", "Call Lena"]);
                assert_eq!(x.write, Write::Meeting);
                next.run(person("tom"), &mut tx);
                assert_eq!(next.comment.text, "About Tom");
                assert_eq!(next.crm.record.write, Write::Note);
            }
            next.run(Act::Comment, &mut tx);
            next.run(person("lena"), &mut tx);
            next.run(person("tom"), &mut tx);
            assert_eq!(next.comment.text, "", "saved, and still offered");
            assert_eq!(next.drafts()["crm"]["record"].as_object().unwrap().len(), 1);
        }
    }
    /// Somebody else removes what a person types about.
    #[test]
    fn what_goes_away_under_a_text_does_not_take_it_along() {
        let mut tx = Tx::default();
        let mut s = State::mock();
        s.run(person("lena"), &mut tx);
        s.run(on_page(Rec::Fix("mara Dec 9".into())), &mut tx);
        s.crm.record.words = TextEdit::new("Corrected");
        let mut db = s.db.clone();
        db.notes.retain(|n| n.id != "mara Dec 9");
        s.replace_db(db.clone());
        assert_eq!(s.comment.text, "Corrected");
        db.contacts.clear();
        s.replace_db(db);
        assert!(has(&s, "Corrected"));
    }
}
