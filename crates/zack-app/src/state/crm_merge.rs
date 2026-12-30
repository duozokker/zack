//! Two people or two firms that are the same become one, in a small dialog.
use super::crm::{Asker, CrmAct};
use super::*;
use crate::model::wire_id;
use crate::sync::No;
use rune::TextEdit;
use zack_proto::Rev;

/// What stands below the field while somebody looks for the other one.
const FOUND: usize = 6;
/// Legal forms, which two spellings of a company differ by.
const FORMS: [&str; 27] = [
    "ag",
    "bv",
    "co",
    "company",
    "corp",
    "corporation",
    "eg",
    "ev",
    "gbr",
    "gmbh",
    "inc",
    "kg",
    "kgaa",
    "limited",
    "llc",
    "llp",
    "ltd",
    "mbh",
    "ohg",
    "oy",
    "plc",
    "sa",
    "sarl",
    "se",
    "srl",
    "ug",
    "und",
];

#[derive(Clone, Debug)]
pub enum Do {
    /// "Merge with…" on somebody.
    With(RecordId),
    Other(RecordId),
    /// The other one stays.
    Swap,
    Merge,
    /// Makes two of them again, by what happened on the server.
    Undo(Id),
}
/// What went to the server. `gone` is the name of the one that goes, none for the way back.
struct Sent {
    key: String,
    input: Value,
    gone: Option<String>,
}

/// What this module remembers.
#[derive(Default)]
pub struct Local {
    /// The one that stays.
    pub keep: Option<RecordId>,
    /// The one that goes into it.
    pub gone: Option<RecordId>,
    pub find: TextEdit,
    pub failed: Option<String>,
    sent: Option<Sent>,
    /// The request that got no answer and may have worked. The same one goes again with its key.
    unheard: Option<Sent>,
}
impl Local {
    pub fn busy(&self) -> bool {
        self.sent.is_some()
    }
    /// What waits for an answer.
    pub fn asked(&self) -> Option<&Value> {
        self.sent.as_ref().map(|s| &s.input)
    }
}

/// The name of a company as two people would both write it: small letters, without its legal form.
pub fn plain_company(name: &str) -> String {
    let name = zack_proto::rules::fold(name).replace(['.', ','], "");
    let mut words: Vec<&str> = name.split_whitespace().filter(|w| *w != "&").collect();
    let form = |w: &&str| FORMS.contains(w);
    // A company called "SE" keeps its name.
    while words.len() > 1 && words.last().is_some_and(form) {
        words.pop();
    }
    words.join(" ")
}

/// What tells that two are the same: addresses, a domain, a name without its legal form.
fn marks(db: &Db, r: &RecordId) -> Vec<String> {
    let mut all = match r.kind {
        CrmKind::Contact => db.contact(&r.id).map(|c| {
            let mails = std::iter::once(&c.email).chain(&c.emails);
            mails.map(|m| m.trim().to_lowercase()).collect()
        }),
        CrmKind::Company => db.company(&r.id).map(|c| {
            let domains = c.domain.iter().chain(c.domains.iter().flatten());
            let plain = domains.map(|d| d.trim_start_matches("www.").to_lowercase());
            plain.chain([plain_company(&c.name)]).collect()
        }),
        _ => None,
    }
    .unwrap_or_else(Vec::new);
    all.retain(|m| !m.is_empty());
    all
}
/// Of the same kind as the first one: who fits what is typed. Without words, who looks like it.
pub fn choices(s: &State) -> Vec<RecordId> {
    let here = &s.crm.merge;
    let Some(first) = &here.keep else {
        return vec![];
    };
    let (db, kind) = (&s.db, first.kind);
    let all: Vec<(&str, String)> = match kind {
        CrmKind::Contact => (db.contacts.iter())
            .map(|c| (&*c.id, format!("{} {} {}", c.name, c.email, c.company)))
            .collect(),
        CrmKind::Company => (db.companies.iter())
            .map(|c| {
                (
                    &*c.id,
                    format!("{} {}", c.name, c.domain.as_deref().unwrap_or("")),
                )
            })
            .collect(),
        _ => vec![],
    };
    let q = search_text(here.find.text.trim());
    let same = marks(db, first);
    let fits = |id: &str, words: &str| match q.is_empty() {
        true => marks(db, &RecordId::new(kind, id))
            .iter()
            .any(|m| same.contains(m)),
        false => words.contains(&q),
    };
    let all = all.into_iter().map(|(id, words)| (search_text(&words), id));
    let mut all: Vec<_> = all
        .filter(|(w, id)| *id != first.id && fits(id, w))
        .collect();
    all.sort_by_key(|(words, _)| (!words.starts_with(&q), words.clone()));
    let all = all.into_iter().take(FOUND);
    all.map(|(_, id)| RecordId::new(kind, id)).collect()
}

/// What hangs on a record: people, deals, notes and tasks.
fn hangs(db: &Db, r: &RecordId) -> [usize; 4] {
    let id = &r.id;
    let (deals, people) = (db.deals_of(id).len(), db.people_of(id).len());
    [people, deals, db.notes_of(id).len(), db.tasks_of(id).len()]
}
/// What goes over to the one that stays, in words.
pub fn moving(db: &Db, gone: &RecordId) -> String {
    let [people, deals, notes, tasks] = hangs(db, gone);
    let all = [
        (people, tn!("crm_bring.moving_people", people)),
        (deals, tn!("crm_bring.moving_deals", deals)),
        (notes, tn!("crm_bring.moving_notes", notes)),
        (tasks, tn!("crm_bring.moving_tasks", tasks)),
    ];
    let all: Vec<String> = all.into_iter().filter(|x| x.0 > 0).map(|x| x.1).collect();
    all.join(", ")
}

/// The revision that the server has of a record. None while something of it still waits here.
fn rev(s: &State, r: &RecordId) -> Option<Rev> {
    let (rev, unsent) = match r.kind {
        CrmKind::Contact => {
            let c = s.db.contact(&r.id)?;
            (c.remote.as_ref().map_or("0", |r| &*r.rev), false)
        }
        CrmKind::Company => s.db.company(&r.id).map(|c| (&*c.rev, c.unsent))?,
        _ => return None,
    };
    let new = s.live.is_some() && (unsent || rev == "0");
    (!new).then(|| rev.parse().unwrap_or(Rev::ZERO))
}

pub(super) fn act(s: &mut State, act: Do) {
    let here = &mut s.crm.merge;
    match act {
        Do::With(first) => {
            (here.keep, here.gone, here.failed) = (Some(first), None, None);
            here.find = TextEdit::default();
            s.ov = Some(Overlay::Merge);
            s.crm.focus = Some("merge-find".into());
        }
        Do::Other(other) => {
            // The one with more about it stays, until somebody says otherwise.
            let much = |r: &RecordId| hangs(&s.db, r).into_iter().sum::<usize>();
            let more = here.keep.as_ref().is_some_and(|k| much(&other) > much(k));
            (here.gone, here.failed) = (Some(other), None);
            if more {
                std::mem::swap(&mut here.keep, &mut here.gone);
            }
        }
        Do::Swap => std::mem::swap(&mut here.keep, &mut here.gone),
        Do::Merge => merge(s),
        Do::Undo(event) => send(s, "event.undo", json!({ "event_id": event }), None),
    }
}
fn merge(s: &mut State) {
    let here = &s.crm.merge;
    let (Some(keep), Some(gone)) = (&here.keep, &here.gone) else {
        return;
    };
    let (Some(expected), Some(gone_expected)) = (rev(s, keep), rev(s, gone)) else {
        return s.warn(t!("crm_bring.not_saved_yet"), ToastAct::None);
    };
    let input = json!({"of": keep.kind, "keep": wire_id(&keep.id), "expected": expected,
        "gone": wire_id(&gone.id), "gone_expected": gone_expected});
    let name = s.db.record_name(gone).unwrap_or_default().to_owned();
    send(s, "crm.merge", input, Some(name));
}
fn send(s: &mut State, op: &'static str, input: Value, gone: Option<String>) {
    if s.demo {
        return s.warn(t!("crm_bring.sample"), ToastAct::None);
    }
    if s.crm.merge.busy() {
        return;
    }
    let again = s.crm.merge.unheard.take().filter(|x| x.input == input);
    let key = again.map_or_else(|| uuid::Uuid::new_v4().to_string(), |x| x.key);
    s.crm_ask_again(Asker::Merge, op, input.clone(), key.clone());
    let here = &mut s.crm.merge;
    here.failed = None;
    here.sent = Some(Sent { key, input, gone });
}
fn heard(s: &mut State, sent: Sent, said: Result<Value, No>) {
    let open = matches!(s.ov, Some(Overlay::Merge));
    let here = &mut s.crm.merge;
    let value = match said {
        Ok(value) => value,
        Err(no) => {
            here.unheard = no.code.is_empty().then_some(sent);
            match open {
                true => here.failed = Some(no.text),
                false => s.warn(no.text, ToastAct::None),
            }
            return;
        }
    };
    let Some(gone) = sent.gone else {
        return s.say(t!("crm_bring.both_back"), ToastAct::None);
    };
    let Some(kept) = here.keep.take() else { return };
    here.gone = None;
    if open {
        s.ov = None;
    }
    let name = s.db.record_name(&kept).unwrap_or_default().to_owned();
    // Its panel shows what came over. Whoever went on to something else stays there.
    if s.on_customers() {
        s.apply(Act::Crm(CrmAct::Open(kept)));
    }
    let event = value["event_id"].as_str().and_then(|e| e.parse().ok());
    let undo = event.map_or(ToastAct::None, ToastAct::Unmerge);
    s.say(t!("crm_bring.merged", gone = gone, kept = name), undo);
}
/// News or a change: one of the two may be gone.
pub(super) fn follow(s: &mut State) {
    let there = |r: &RecordId| s.db.record_name(r).is_some();
    let here = &s.crm.merge;
    let both = [&here.keep, &here.gone];
    // While it is on its way, one of them going is what was asked for.
    if here.busy() || both.into_iter().flatten().all(there) {
        return;
    }
    (s.crm.merge.keep, s.crm.merge.gone) = (None, None);
    if matches!(s.ov, Some(Overlay::Merge)) {
        s.ov = None;
    }
}
/// The server answered [`State::crm_ask`].
pub(super) fn answered(s: &mut State, key: &str, said: Result<Value, No>) {
    if s.crm.merge.sent.as_ref().is_some_and(|x| x.key == key) {
        s.merge_heard(said);
    }
}
/// The act that the window runs for this module.
pub(crate) fn does(act: Do) -> Act {
    Act::Crm(CrmAct::Merge(act))
}

impl State {
    /// Answers the merge or its undo that was asked. The server does it over [`State::crm_ask`]; a
    /// test and a picture do it with words of their own.
    pub fn merge_heard(&mut self, said: Result<Value, No>) {
        if let Some(sent) = self.crm.merge.sent.take() {
            heard(self, sent, said);
        }
    }
}
