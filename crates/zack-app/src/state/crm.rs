//! The frame around everything about customers: its screens, what they share, and the one place where
//! the window hands something to the module of a screen. Every module has the same few functions, so
//! nobody has to touch this file to fill a screen.
use super::*;
use crate::store::replacement;
use crate::sync::{No, Seen};
use rune::KeyEvent;
use zack_proto::Time as At;

pub(crate) type Field<'a> = (&'static str, &'a str, bool);
pub(crate) type Hit<'a> = &'a dyn Fn(&str) -> bool;

#[derive(Clone, Debug)]
pub enum CrmAct {
    /// The caret goes to the line that adds somebody.
    Add,
    /// The customer that a record belongs to.
    Open(RecordId),
    /// Takes customers away. They can come back with undo.
    Archive(Vec<String>),
    Record(crm_record::Do),
    Lists(crm_lists::Do),
    Import(crm_import::Do),
    Merge(crm_merge::Do),
}
/// The module that asked the server for something and gets the answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asker {
    Record,
    Import,
    Merge,
}
/// What a team sets up for everybody.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetUp {
    Field,
    Pipeline,
}
impl SetUp {
    pub fn op(self) -> &'static str {
        match self {
            SetUp::Field => "crm.field",
            SetUp::Pipeline => "crm.pipeline",
        }
    }
}

/// What the screens about customers remember. Each module keeps its own part.
#[derive(Default)]
pub struct Crm {
    /// The field that gets the caret after this step, by its key.
    pub focus: Option<String>,
    asked: HashMap<String, Asker>,
    pub record: crm_record::Local,
    pub lists: crm_lists::Local,
    pub import: crm_import::Local,
    pub merge: crm_merge::Local,
}

impl Screen {
    /// The screens about customers. Without that part of Zack none of them is there.
    pub fn crm(self) -> bool {
        use Screen::*;
        matches!(self, Customers | CrmImport)
    }
}

fn save_op(kind: CrmKind) -> &'static str {
    match kind {
        CrmKind::Contact => "contact.save",
        CrmKind::Company => "company.save",
        CrmKind::Deal => "deal.save",
        CrmKind::Task => "issue.update",
    }
}
fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl State {
    // ── Where somebody is ──────────────────────────────────────────────────

    /// The team uses this part, and the server knows it.
    pub fn has_crm(&self) -> bool {
        self.db.crm && !self.off(Part::Contacts)
    }
    /// The screen about customers that is shown. The contacts of a project are the same list.
    pub fn crm_screen(&self) -> Screen {
        match self.on_contacts() && self.has_crm() {
            true => Screen::Customers,
            false => self.screen,
        }
    }
    /// The project whose contacts are on screen.
    pub fn crm_project(&self) -> Option<&str> {
        let on = self.on_contacts() && self.has_crm();
        self.proj.as_deref().filter(|_| on)
    }
    pub fn on_crm(&self) -> bool {
        self.crm_screen().crm() && !self.team && !self.wall
    }
    /// The rows on screen are customers and not issues.
    pub fn on_customers(&self) -> bool {
        self.has_crm() && self.on_crm() && self.crm_screen() == Screen::Customers
    }
    /// The record of the open customer whose ID its row has.
    pub fn record(&self) -> Option<RecordId> {
        let id = self.open.as_ref().filter(|_| self.has_crm())?;
        let customer = self.db.issue(id).is_none();
        let customer = customer.then(|| self.db.customer_at(id)).flatten()?;
        Some(customer.main())
    }
    /// A screen opened, by whatever way.
    pub(super) fn crm_went(&mut self) {
        crm_record::opened(self);
        match self.crm_screen() {
            Screen::Customers => crm_lists::follow(self),
            Screen::CrmImport => crm_import::opened(self),
            _ => {}
        }
    }
    /// Why these screens cannot open. `None` when they can.
    pub(super) fn crm_shut(&self) -> Option<&'static str> {
        if self.off(Part::Contacts) {
            Some(t!("company.contacts_are_off"))
        } else {
            (!self.db.crm).then(|| t!("company.server_is_older"))
        }
    }

    pub(super) fn crm(&mut self, act: CrmAct) {
        match act {
            CrmAct::Add => {
                if self.crm_screen() != Screen::Customers {
                    self.apply(Act::Go(Screen::Customers));
                }
                // The part can be off, or the server does not know it.
                if self.crm_screen() == Screen::Customers {
                    self.crm.lists.adding = true;
                    self.crm.focus = Some("crm-line".into());
                }
            }
            CrmAct::Open(r) => {
                let Some(row) = self.db.row_of(&r) else {
                    return self.warn(t!("crm_app.it_is_gone"), ToastAct::None);
                };
                self.apply(Act::Open(row.id.clone()));
                if self.on_customers() {
                    self.bring_into_view(row.id);
                }
                if r.kind == CrmKind::Contact {
                    self.crm.record.who = Some(r.id);
                }
            }
            CrmAct::Archive(ids) => self.archive_customers(&ids),
            CrmAct::Record(act) => crm_record::act(self, act),
            CrmAct::Lists(act) => crm_lists::act(self, act),
            CrmAct::Import(act) => crm_import::act(self, act),
            CrmAct::Merge(act) => crm_merge::act(self, act),
        }
    }

    /// Takes customers away: the deals, the company, and the people who belong to nobody else. A
    /// company with another deal stays, and only this deal goes.
    fn archive_customers(&mut self, ids: &[String]) {
        let mut away: Vec<RecordId> = vec![];
        for c in ids.iter().filter_map(|id| self.db.customer_at(id)) {
            let named = c.named().map_or(String::new(), |r| r.id);
            let mut deals = self.db.deals_of(&named).into_iter();
            if c.deal.is_some() && deals.any(|d| !ids.contains(&d.id)) {
                away.push(c.main());
                continue;
            }
            let here = |c: &Contact, id: &str| c.companies.iter().all(|f| f == id);
            let mut all = c.records();
            all.retain(|r| {
                let person = self.db.contact(&r.id);
                r.kind != CrmKind::Contact
                    || person.is_some_and(|p| here(p, &named) || r.id == named)
            });
            away.extend(all);
        }
        away.sort();
        away.dedup();
        let msg = match ids {
            [one] => t!(
                "contacts.removed",
                name = contacts::brief(&self.customer_named(one))
            ),
            all => tn!("crm_app.records_removed", all.len()),
        };
        let gone = |r| (r, json!({"archived": true}));
        self.save_records(msg, away.into_iter().map(gone).collect());
        self.repair();
    }

    // ── What the window asks the modules ───────────────────────────────────

    /// A key on a screen about customers. True: it is used up. While somebody types in a field, only
    /// `typing` keys get here, before the field has them.
    pub(crate) fn crm_key(&mut self, e: &KeyEvent, typing: bool, tx: &mut Tx) -> bool {
        // What is open beside a list or on its page comes before the list.
        if self.record().is_some() && crm_record::key(self, e, typing, tx) {
            return true;
        }
        match self.crm_screen() {
            Screen::Customers => crm_lists::key(self, e, typing, tx),
            _ => false,
        }
    }
    /// The text fields on screen, for the caret: a name, what it belongs to, and whether it is there.
    pub(super) fn crm_fields(&self) -> Vec<Field<'_>> {
        let mut all = crm_record::fields(self);
        if !self.on_crm() {
            return all;
        }
        all.extend(match self.crm_screen() {
            Screen::Customers => crm_lists::fields(self),
            _ => vec![],
        });
        all
    }
    /// Somebody leaves what they typed in: a field that is edited in place saves now.
    pub(super) fn crm_commit(&mut self) {
        if self.crm_shut().is_some() {
            self.unfinished.extend(crm_record::edited(self));
            return crm_record::shut(self);
        }
        crm_record::commit(self);
    }
    /// A record with the names of the protocol. `None`: it is gone.
    pub fn record_data(&self, r: &RecordId) -> Option<Value> {
        let id = &r.id;
        Some(match r.kind {
            CrmKind::Contact => json!(self.db.contact(id)?.wire(&self.db)),
            CrmKind::Company => json!(self.db.company(id)?.is),
            CrmKind::Deal => json!(self.db.deal(id)?.is),
            CrmKind::Task => return None,
        })
    }
    /// What a field of a record says now, for a menu that is about it.
    pub(super) fn record_field(&self, r: &RecordId, field: &str) -> Option<String> {
        let all = self.record_data(r)?;
        Some(crm_field::value(&all, field).to_string())
    }
    /// After a change here or news from the server: nobody stays on something that is gone, and every
    /// module looks at what it shows.
    pub(super) fn crm_follow(&mut self) {
        if self.screen.crm() && self.crm_shut().is_some() {
            // The words in a field wait with the drafts until the part is there again.
            return self.apply(Act::Go(Screen::Inbox));
        }
        crm_record::follow(self);
        crm_import::follow(self);
        crm_merge::follow(self);
    }
    /// Text that is typed and not saved, by the module that has it. It outlives the window.
    pub(super) fn crm_drafts(&self) -> Value {
        let mut all = json!({
            "record": crm_record::draft(self),
            "lists": crm_lists::draft(self),
        });
        if let Some(all) = all.as_object_mut() {
            all.retain(|_, v| !v.is_null());
        }
        all
    }
    pub(super) fn crm_bring_back(&mut self, all: &Value) {
        let some = |v: &Value| (!v.is_null()).then(|| v.clone());
        if let Some(v) = some(&all["record"]) {
            crm_record::bring_back(self, v);
        }
        if let Some(v) = some(&all["lists"]) {
            crm_lists::bring_back(self, v);
        }
    }
    /// People, companies and deals that match, the ones called `q` first.
    pub(super) fn crm_results(&self, q: &str, hit: Hit) -> [Vec<PalItem>; 3] {
        if self.off(Part::Contacts) {
            return Default::default();
        }
        let best = |kind, icon, mut all: Vec<(&str, String)>| -> Vec<PalItem> {
            all.sort_by_cached_key(|x| !search_text(&x.1).starts_with(q));
            let item = |(id, text): (&str, String)| PalItem {
                glyph: Glyph::Icon(icon),
                text,
                number: String::new(),
                draft: false,
                keys: "",
                act: Act::Crm(CrmAct::Open(RecordId::new(kind, id))),
            };
            all.into_iter().take(6).map(item).collect()
        };
        let people = self.db.contacts.iter().filter(|c| {
            let all = [&c.name, &c.company, &c.email, &c.role, &c.website];
            hit(&all.map(|x| &**x).join(" "))
        });
        let people = people.map(|c| match &*c.company {
            "" => (&*c.id, c.name.clone()),
            firm => (&*c.id, format!("{}, {firm}", c.name)),
        });
        let firms = self.db.companies.iter();
        let firms = firms.filter(|c| hit(&c.name) || c.domain.as_ref().is_some_and(|d| hit(d)));
        let firms = firms.map(|c| (&*c.id, c.name.clone()));
        let deals = self.db.deals.iter().filter(|d| hit(&d.name));
        let deals = deals.map(|d| (&*d.id, d.name.clone()));
        [
            best(CrmKind::Contact, &icons::USER, people.collect()),
            best(CrmKind::Company, &icons::COMPANY, firms.collect()),
            best(CrmKind::Deal, &icons::DEAL, deals.collect()),
        ]
    }

    // ── Asking the server ──────────────────────────────────────────────────

    /// Asks the server something that no replica has. The answer comes to `answered` of the module,
    /// with the key that this returns. The sample has no server: there is nothing to wait for.
    pub fn crm_ask(&mut self, who: Asker, op: &'static str, input: Value) -> Option<String> {
        self.crm_ask_again(who, op, input, new_id())
    }
    /// The same with a key of before. A write that got no answer may have worked, and the same key
    /// never does it twice.
    pub fn crm_ask_again(
        &mut self,
        who: Asker,
        op: &'static str,
        input: Value,
        key: String,
    ) -> Option<String> {
        self.live.as_ref()?.ask(key.clone(), op, input);
        self.crm.asked.insert(key.clone(), who);
        Some(key)
    }
    pub(super) fn crm_answered(&mut self, key: &str, said: Result<Value, No>) {
        match self.crm.asked.remove(key) {
            Some(Asker::Record) => crm_record::answered(self, key, said),
            Some(Asker::Import) => crm_import::answered(self, key, said),
            Some(Asker::Merge) => crm_merge::answered(self, key, said),
            // Nobody waits for it any more.
            None => {}
        }
    }

    // ── Writing ────────────────────────────────────────────────────────────

    /// What the server knows of a record.
    fn record_known(&self, r: &RecordId) -> Remote {
        let rec = |id: &str, rev: &str| Remote {
            id: id.into(),
            rev: rev.into(),
        };
        let known = match r.kind {
            CrmKind::Contact => self.db.contact(&r.id).and_then(|c| c.remote.clone()),
            CrmKind::Company => self.db.company(&r.id).map(|c| rec(&c.id, &c.rev)),
            CrmKind::Deal => self.db.deal(&r.id).map(|d| rec(&d.id, &d.rev)),
            CrmKind::Task => None,
        };
        known.unwrap_or_else(|| rec(&r.id, "0"))
    }
    /// What an editor shows when somebody starts to type in it. Given to [`State::save_record`], a
    /// change of somebody else meanwhile is asked about and never written over.
    pub fn record_seen(&self, r: &RecordId) -> Option<Seen> {
        let id = &self.record_known(r).id;
        self.live.as_ref().map(|h| h.seen(save_op(r.kind), id))
    }
    /// Changes one record. `patch` holds only the fields that change, as the protocol names them.
    pub fn save_record(
        &mut self,
        msg: impl Into<String>,
        r: &RecordId,
        patch: Value,
        seen: Option<Seen>,
    ) {
        self.save_all(msg, vec![(r.clone(), patch, seen)]);
    }
    /// Changes several records, as one step to undo.
    pub fn save_records(&mut self, msg: impl Into<String>, all: Vec<(RecordId, Value)>) {
        let all = all.into_iter().map(|(r, patch)| (r, patch, None));
        self.save_all(msg, all.collect());
    }
    pub(super) fn save_all(
        &mut self,
        msg: impl Into<String>,
        all: Vec<(RecordId, Value, Option<Seen>)>,
    ) {
        let mut all = all;
        all.retain(|(r, patch, seen)| {
            let some = patch.as_object().is_some_and(|p| !p.is_empty());
            // Somebody typed on one that is gone by now: the server refuses it, and that is a question.
            some && (seen.is_some() || self.db.record_name(r).is_some())
        });
        if all.is_empty() {
            return;
        }
        let now = self.now();
        // What the server knows of them is asked first: one that is archived is gone after the change.
        let known = |(r, _, seen): &(RecordId, Value, Option<Seen>)| {
            let gone = self.db.record_name(r).is_none();
            let rev = seen.as_ref().and_then(Seen::rev).filter(|_| gone);
            let known = self.record_known(r);
            rev.map(|rev| Remote {
                id: r.id.clone(),
                rev,
            })
            .unwrap_or(known)
        };
        let known: Vec<Remote> = all.iter().map(known).collect();
        let away = all.iter().zip(&known).filter(|x| x.0.1["archived"] == true);
        let away = away.filter_map(|((r, ..), known)| {
            Some(Away::new(r.kind, &r.id, &known.rev, &self.record_data(r)?))
        });
        let away: Vec<_> = away.collect();
        self.change(msg, |db| {
            for (r, patch, _) in &all {
                patch_record(db, r, patch, now);
            }
            db.customers_away.extend(away);
        });
        for ((r, patch, seen), known) in all.into_iter().zip(known) {
            let known = Some(known).filter(|k| !k.id.is_empty());
            self.send_seen(save_op(r.kind), known, patch, seen);
        }
    }
    /// Archived records are in use again.
    pub(super) fn bring_records_back(&mut self, msg: String, all: Vec<Away>) {
        let now = self.now();
        self.change(msg, |db| {
            for x in &all {
                db.customers_away.retain(|y| y.at != x.at);
                add_record(db, &x.at, &x.data, &x.rev, now);
            }
        });
        for x in all {
            let known = Remote {
                id: x.at.id,
                rev: x.rev,
            };
            self.send(save_op(x.at.kind), Some(known), json!({"archived": false}));
        }
    }
    /// Makes records from the fields of the protocol, as one step to undo. A new contact and a new
    /// company belong to nobody unless `owner` says so. A deal starts in the first stage. One that
    /// another one of them points at brings its `id`.
    pub fn new_records(
        &mut self,
        msg: impl Into<String>,
        all: Vec<(CrmKind, Value)>,
    ) -> Vec<RecordId> {
        let now = self.now();
        let mut made = vec![];
        for (kind, mut data) in all {
            if kind == CrmKind::Deal {
                let first = self.crm_line();
                if data["pipeline"].is_null() {
                    data["pipeline"] = json!(first.map(|p| p.is.id));
                }
                let of = first.filter(|p| data["pipeline"] == json!(p.is.id));
                if data["stage"].is_null()
                    && let Some(stage) = of.and_then(|p| p.stages.first())
                {
                    data["stage"] = json!(stage.id);
                }
                if data["currency"].is_null() {
                    data["currency"] = json!(self.db.currency());
                }
            }
            data["archived"] = json!(false);
            if data["scope"].is_null() {
                data["scope"] = json!("workspace");
            }
            if let Some(data) = data.as_object_mut() {
                data.retain(|_, v| !v.is_null());
            }
            let id = data["id"].as_str().map_or_else(new_id, str::to_owned);
            if let Some(data) = data.as_object_mut() {
                data.remove("id");
            }
            made.push((RecordId::new(kind, id), data));
        }
        self.change(msg, |db| {
            for (r, data) in &made {
                add_record(db, r, data, "0", now);
            }
        });
        for (r, data) in &made {
            let (id, rev) = (r.id.clone(), "0".into());
            self.send(save_op(r.kind), Some(Remote { id, rev }), data.clone());
        }
        made.into_iter().map(|m| m.0).collect()
    }
    /// Writes down what happened just now: a note, a call or a meeting.
    pub fn new_activity(&mut self, msg: impl Into<String>, mut note: Note) {
        note.id = new_id();
        note.who.clone_from(&self.db.me);
        note.at = self.now();
        let about = about(&note.about);
        let text = |s: &str| (!s.is_empty()).then(|| s.to_owned());
        let mut input = json!({"id": note.id, "expected": "0", "archived": false, "kind": note.kind,
            "contact": about.contacts().first(), "about": about, "title": text(&note.title),
            "text": text(&note.text), "outcome": text(&note.outcome), "direction": note.direction});
        if let Some(input) = input.as_object_mut() {
            input.retain(|_, v| !v.is_null());
        }
        let (now, note) = (self.now(), Arc::new(note));
        self.change(msg, |db| {
            for r in &note.about {
                touch(db, r, &note, now);
            }
            db.notes.push(note);
        });
        self.send("note.save", None, input);
    }
    /// Changes something that was written down.
    pub fn save_activity(
        &mut self,
        msg: impl Into<String>,
        id: &str,
        patch: Value,
        seen: Option<Seen>,
    ) {
        let Some(old) = self.db.notes.by_id(id).cloned() else {
            return;
        };
        let gone = patch["archived"] == true;
        self.change(msg, |db| {
            if gone {
                return db.notes.retain(|n| n.id != id);
            }
            if let Some(n) = db.notes.row(|n| n.id == id) {
                *n = Arc::new(n.patched(&patch));
            }
        });
        let known = Remote {
            id: old.id.clone(),
            rev: old.rev.clone(),
        };
        self.send_seen("note.save", Some(known), patch, seen);
    }
    /// A new task is an issue that needs no project. `task` says what it is, what it is about, who
    /// does it and when.
    pub fn new_task(&mut self, msg: impl Into<String>, task: Issue) -> String {
        self.seq += 1;
        let (id, known) = self.new_issue_id();
        let remote = known.as_ref().map(|r| r.id.clone());
        let day = task.due.as_ref().map(|d| self.db.timeline.date(d.day));
        let mut input = json!({"title": task.title, "about": about(&task.about),
            "task": task.task.unwrap_or(TaskKind::Todo), "assignee": self.person_id(&task.who),
            "scope": if task.private { "private" } else { "workspace" },
            "project": self.project_id(&task.project), "due_on": day,
            "due_time": (!task.due_time.is_empty()).then_some(&task.due_time),
            "body": (!task.desc.is_empty()).then_some(&task.desc)});
        if task.about.is_empty() {
            input["about"] = Value::Null;
        }
        if let Some(input) = input.as_object_mut() {
            input.retain(|_, v| !v.is_null());
        }
        let issue = Issue {
            id: id.clone(),
            remote: known,
            up: "now".into(),
            creator: self.db.me.clone(),
            task: task.task.or(Some(TaskKind::Todo)),
            ..task
        };
        self.change(msg, |db| db.issues.insert(0, issue.into()));
        let input = json!({"id": remote, "mode": "commit", "fields": input});
        self.send("issue.create", None, input);
        id
    }
    /// Changes what the team set up, or makes a new part of it when `id` is new.
    pub fn save_setup(&mut self, msg: impl Into<String>, what: SetUp, id: &str, patch: Value) {
        let (kind, now) = (replacement(what.op()).unwrap_or_default(), self.now());
        let me = self.me_id();
        fn put<T>(
            all: &mut crate::table::Table<Rec<T>>,
            (kind, id): (&str, &str),
            patch: &Value,
            me: Option<Id>,
            now: At,
        ) -> String
        where
            T: Clone + serde::Serialize + serde::de::DeserializeOwned,
        {
            if let Some(row) = all.row(|r| r.id == id) {
                let rev = row.rev.clone();
                if let Some(new) = row.patched(patch) {
                    *row = new;
                }
                return rev;
            }
            all.extend(crate::model::read([kind, id, "0"], patch, me, now));
            "0".into()
        }
        let mut rev = String::new();
        // The server moves the deals of a stage that goes.
        let mut said = patch.clone();
        let moved = said.as_object_mut().and_then(|p| p.remove("moved"));
        let moved: std::collections::BTreeMap<Id, Id> = moved
            .and_then(|m| serde_json::from_value(m).ok())
            .unwrap_or_default();
        self.change(msg, |db| {
            for d in db.deals.iter_mut().filter(|d| moved.contains_key(&d.stage)) {
                Arc::make_mut(d).is.stage = moved[&d.stage];
            }
            let on = (kind, id);
            rev = match what {
                SetUp::Field => put(&mut db.fields, on, &said, me, now),
                SetUp::Pipeline => put(&mut db.pipelines, on, &said, me, now),
            };
        });
        let id = id.into();
        self.send(what.op(), Some(Remote { id, rev }), patch);
    }
    /// The own ID as the protocol has it.
    pub fn me_id(&self) -> Option<Id> {
        let me = &self.db.me;
        (!me.is_empty()).then(|| wire_id(&self.db.lasting_person(me)))
    }
}

/// The same change that the server makes, so nothing jumps when its answer comes.
fn patch_record(db: &mut Db, r: &RecordId, patch: &Value, now: At) {
    let away = patch["archived"] == true;
    let id = &r.id;
    match r.kind {
        CrmKind::Contact if away => db.contacts.retain(|c| c.id != *id),
        CrmKind::Company if away => db.companies.retain(|c| c.id != *id),
        CrmKind::Deal if away => db.deals.retain(|d| d.id != *id),
        CrmKind::Contact => {
            let new = db.contact(id).map(|c| c.patched(db, patch));
            if let Some(new) = new
                && let Some(c) = db.contact_mut(id)
            {
                *c = new;
            }
        }
        CrmKind::Company => {
            let new = db.company(id).and_then(|c| c.patched(patch));
            if let Some(new) = new
                && let Some(c) = db.companies.row(|c| c.id == *id)
            {
                *c = Arc::new(new);
            }
        }
        CrmKind::Deal => {
            let Some(new) = db.deal(id).and_then(|d| d.patched(patch)) else {
                return;
            };
            let same = db.deal(id).is_some_and(|d| d.stage == new.stage);
            let mut data = json!(new.is);
            if !same {
                let ends = db.deal_stage(&new).map(|s| json!(s.kind));
                let ends = ends.as_ref().and_then(Value::as_str);
                crate::model::moved(&mut data, ends, patch, now, db.days);
            }
            let Some(new) = new.patched(&data) else {
                return;
            };
            if let Some(d) = db.deals.row(|d| d.id == *id) {
                *d = Arc::new(new);
            }
        }
        CrmKind::Task => {}
    }
}
fn add_record(db: &mut Db, r: &RecordId, data: &Value, rev: &str, now: At) {
    let me = (!db.me.is_empty()).then(|| wire_id(&db.lasting_person(&db.me)));
    match r.kind {
        CrmKind::Contact => {
            let mut c = Contact::new(&r.id, "").patched(db, data);
            c.creator.clone_from(&db.me);
            c.created = Some(now);
            if rev != "0" {
                let (id, rev) = (r.id.clone(), rev.into());
                c.remote = Some(Remote { id, rev });
            }
            db.contacts.push(c.into());
        }
        CrmKind::Company => {
            let new = crate::model::read(["company", &r.id, rev], data, me, now);
            db.companies.extend(new.map(Arc::new));
        }
        CrmKind::Deal => {
            let new = crate::model::read(["deal", &r.id, rev], data, me, now);
            db.deals.extend(new.map(Arc::new));
        }
        CrmKind::Task => {}
    }
}
/// Something happened with a record, so its last day moves.
fn touch(db: &mut Db, r: &RecordId, note: &Note, now: At) {
    let spoke = note.kind != NoteKind::Note;
    let set = |last: &mut Option<At>, contacted: &mut Option<At>| {
        *last = Some(now);
        if spoke {
            *contacted = Some(now);
        }
    };
    match r.kind {
        CrmKind::Contact => {
            if let Some(c) = db.contact_mut(&r.id) {
                set(&mut c.last, &mut c.contacted);
            }
        }
        CrmKind::Company => {
            if let Some(c) = db.companies.row(|c| c.id == r.id) {
                let c = &mut Arc::make_mut(c).is;
                set(&mut c.last, &mut c.contacted);
            }
        }
        CrmKind::Deal => {
            if let Some(d) = db.deals.row(|d| d.id == r.id) {
                let d = &mut Arc::make_mut(d).is;
                set(&mut d.last, &mut d.contacted);
            }
        }
        CrmKind::Task => {}
    }
}
