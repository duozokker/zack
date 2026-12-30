//! The customer of an issue: a property like its project.
use super::props::{Choice, Do, Has, Mark};
use super::*;
use crate::model::{CrmKind, RecordId, about};

impl State {
    /// Whom the issue is about, if this window shows customers at all.
    pub fn customer_of(&self, i: &Issue) -> Option<RecordId> {
        self.has_crm().then(|| self.db.customer_of(i))?
    }
    /// The name of that customer.
    pub fn customer_name(&self, i: &Issue) -> Option<&str> {
        self.db.record_name(&self.customer_of(i)?)
    }
    /// What the name of a customer and a new one look like in the window that asks for one. An issue
    /// that everybody sees is not offered a private customer: the server refuses it.
    pub(super) fn customer_rows(
        &self,
        ids: &[String],
        list: &[&Issue],
        find: &str,
        most: usize,
    ) -> Vec<Choice> {
        if !self.has_crm() {
            return vec![];
        }
        let db = &self.db;
        let low = search_text(find);
        let private = list.iter().all(|i| i.private);
        let chosen: Vec<_> = list.iter().map(|i| db.chosen_for(i)).collect();
        let on = |r: &RecordId| chosen.iter().all(|c| c.as_ref() == Some(r));
        let firms = db.companies.iter().map(|c| {
            let r = RecordId::new(CrmKind::Company, &c.id);
            (r, &*c.name, String::new())
        });
        let people = db.contacts.iter().map(|c| {
            let firm = db.firm_of(c).map_or(&c.company, |f| &f.name);
            (
                RecordId::new(CrmKind::Contact, &c.id),
                &*c.name,
                firm.clone(),
            )
        });
        let mut all: Vec<_> = firms
            .chain(people)
            .filter(|(r, name, firm)| {
                let has = |words: &str| search_text(words).contains(&low);
                (has(name) || has(firm)) && (private || !db.is_private_customer(r))
            })
            .map(|(r, name, firm)| {
                let sort = search_text(name);
                // Whom it has stands first, then whose name begins like that, then their people.
                let rank = (!on(&r), !sort.starts_with(&low), !sort.contains(&low));
                (rank, sort, r, name, firm)
            })
            .collect();
        all.sort_by(|a, b| (a.0, &a.1, &a.2).cmp(&(b.0, &b.1, &b.2)));
        let exact = find.to_lowercase();
        let same = |name: &str| name.to_lowercase() == exact;
        let taken =
            db.companies.iter().any(|c| same(&c.name)) || db.contacts.iter().any(|c| same(&c.name));
        let mut out: Vec<Choice> = all
            .into_iter()
            .take(most)
            .map(|(rank, _, r, name, firm)| {
                let icon = match r.kind {
                    CrmKind::Company => &icons::COMPANY,
                    _ => &icons::USER,
                };
                let act = Do::Customer(ids.to_vec(), Some(r.clone()));
                Choice::new(r.id, Mark::Glyph(Glyph::Icon(icon)), name, act)
                    .note(firm)
                    .on(!rank.0)
            })
            .collect();
        if !find.is_empty() && !taken {
            let act = Do::NewCustomer(ids.to_vec(), find.into());
            let text = t!("customer.new", find = find);
            out.push(Choice::new(
                "new",
                Mark::Glyph(Glyph::Icon(&icons::PLUS)),
                text,
                act,
            ));
        }
        if find.is_empty() && chosen.iter().any(Option::is_some) {
            let act = Do::Customer(ids.to_vec(), None);
            out.push(Choice::new("", Mark::None, t!("customer.none"), act).line());
        }
        debug_assert!(out.iter().filter(|c| c.has == Has::All).count() < 2);
        out
    }
    pub(super) fn set_customer(&mut self, ids: Vec<String>, to: Option<RecordId>) {
        let db = &self.db;
        let name = to.as_ref().and_then(|r| db.record_name(r));
        let name = name.map(str::to_owned);
        // It went away while the window was open.
        if to.is_some() && name.is_none() {
            return;
        }
        let ids = self.those(ids, |i| db.chosen_for(i) != to);
        let all = to.map_or(vec![], |r| self.db.as_customer(&r));
        let what = self.what(&ids);
        let (told, note) = match &name {
            Some(name) => (
                t!("customer.set", what = what, name = name),
                t!("customer.set_it_to", name = name),
            ),
            None => (
                t!("customer.taken_from", what = what),
                t!("customer.took_it_away").into(),
            ),
        };
        let new = match all[..] {
            [] => Value::Null,
            _ => json!(about(&all)),
        };
        let patch = |_: &Issue| json!({ "about": new });
        self.edit(&ids, told, &note, patch, |i| i.about.clone_from(&all));
    }
    /// A new firm by its name, with a deal in the first stage, because that is where a customer
    /// stands. All of it and the change of the issues go back with one undo.
    pub(super) fn new_customer(&mut self, ids: Vec<String>, name: String) {
        let name = name.trim().to_string();
        if !self.fits(&name, t!("customer.a_customer")) {
            return;
        }
        let list = self.db.many(&ids);
        // Whoever may not see the issues must not learn of it here either.
        let scope = match list.iter().flatten().all(|i| i.private) {
            true => "private",
            false => "workspace",
        };
        let id = uuid::Uuid::new_v4().to_string();
        let mut new = vec![(
            CrmKind::Company,
            json!({"id": id, "name": name, "scope": scope}),
        )];
        let first = self.db.open_pipelines().next();
        if first.is_some_and(|p| !p.stages.is_empty()) {
            let deal = json!({"name": name, "companies": [id], "scope": scope});
            new.push((CrmKind::Deal, deal));
        }
        self.one_step(|s| {
            s.new_records(String::new(), new);
            s.set_customer(ids, Some(RecordId::new(CrmKind::Company, id)));
        });
    }
    /// The form for a new issue is for this customer. What only one person may see makes the issue
    /// private as well.
    pub(super) fn draft_for(&mut self, r: &RecordId) {
        if !self.has_crm() || r.kind == CrmKind::Task {
            return;
        }
        self.draft.about = self.db.as_customer(r);
        if self.draft_hides().is_some() {
            self.draft.private = true;
            self.draft.who.clone_from(&self.db.me);
        }
    }
    /// The private customer of the form for a new issue.
    pub(super) fn draft_hides(&self) -> Option<&RecordId> {
        let mut all = self.draft.about.iter();
        all.find(|r| self.db.is_private_customer(r))
    }
    /// The name on the form for a new issue.
    pub fn draft_customer(&self) -> Option<&str> {
        let i = Issue {
            about: self.draft.about.clone(),
            ..Issue::new("", "", Stored::Todo)
        };
        self.customer_name(&i)
    }
}
