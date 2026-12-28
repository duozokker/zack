//! Wiki pages on their way to the server. An edit against a page that changed meanwhile is merged by
//! block. Where that is not possible it is kept, with both versions, until a person decides.
use super::{Fail, News, Pending, Res, Row, Seen, Worker, sql};
use crate::document::{self, Doc};
use crate::store::{Held, Queued, Work};
use serde_json::{Value, json};
use std::collections::HashMap;

/// What a save says about a page. Everything a save leaves alone comes from the replica.
const FIELDS: [&str; 6] = ["slug", "title", "markdown", "project", "purpose", "scope"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    pub title: String,
    pub md: String,
}
impl Text {
    fn of(v: &Value) -> Self {
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        Self {
            title: s("title"),
            md: s("markdown"),
        }
    }
}

/// An edit the server did not take. It stays on this machine, across restarts, until it is settled.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub key: String,
    pub page: String,
    /// The page the edit started from.
    pub base: Text,
    pub mine: Text,
    /// Why the server said no. `None` when somebody else changed the same place.
    pub why: Option<String>,
    /// The note and the source somebody typed as evidence for it. They stay with the edit whatever
    /// becomes of its text, and only a form that shows both sends them.
    pub proof: Option<[String; 2]>,
    /// It is on its way to the server as a page of its own.
    pub saving: bool,
}

/// Commands about pages that are not writes.
pub enum PageCmd {
    /// The person decided. The kept edit of this page is no longer needed, if it is still this one.
    Settle { page: String, key: String },
    /// The kept edit went on being edited.
    Keep(Kept),
    History {
        page: String,
        cursor: Option<String>,
    },
    /// Show the replica again.
    Refresh,
}

pub(super) fn is_save(p: &Pending) -> bool {
    p.op == "page.save"
}

/// Give the base of an edit every field the edit has, so an untouched one never looks changed.
pub(super) fn complete_base(p: &mut Pending, before: &Value, old: Option<&Row>) {
    if !p.input["base"].is_object() {
        return;
    }
    for f in FIELDS {
        if p.input["base"].get(f).is_none() {
            let v = match (before.get(f), old) {
                (Some(_), Some(r)) => r.data.get(f).cloned(),
                _ => p.input.get(f).cloned(),
            };
            if let Some(v) = v {
                p.input["base"][f] = v;
            }
        }
    }
}

/// The edit as the person made it, before it was merged with what others wrote. A choice is about
/// that, never about words somebody else put into it on the way.
fn original(input: &Value) -> Value {
    let mut out = input.clone();
    let Some(Value::Object(own)) = out.as_object_mut().and_then(|o| o.remove("own")) else {
        return out;
    };
    for f in FIELDS.iter().chain(&["base", "expected"]) {
        match own.get(*f) {
            Some(v) => out[*f] = v.clone(),
            None => _ = out.as_object_mut().and_then(|o| o.remove(*f)),
        }
    }
    out
}

/// What a save says about its page, and nothing about the way it took.
fn words(input: &Value) -> Value {
    let some = FIELDS
        .iter()
        .filter_map(|f| Some((f.to_string(), input.get(*f)?.clone())));
    Value::Object(some.collect())
}

/// Whether a save has words of its own that may become one with others of the same page. A page that
/// only moves, goes away or comes back has none, and a proof is about the edit it came with.
fn writes(input: &Value) -> bool {
    plain(input) && input["base"].is_object() && Text::of(input) != Text::of(&input["base"])
}
fn plain(input: &Value) -> bool {
    input.get("archived").is_none() && input.get("evidence").is_none()
}
/// Whether every block that `edit` added stands in `all` too.
fn has(all: &Value, edit: &Value) -> bool {
    let [all, base, mine] = [all, &edit["base"], edit].map(|v| Text::of(v).md);
    holds(&all, &base, &mine) != Some(false)
}
/// Whether the blocks added between `base` and `mine` stand in `all`, each as often as in `mine`: a line
/// that was there and was doubled has to be there twice. `None` when nothing was added.
fn holds(all: &str, base: &str, mine: &str) -> Option<bool> {
    let [all, base, mut mine] = [all, base, mine].map(|md| Doc::parse(md).blocks);
    let new = document::added(&base, &mine);
    if new.is_empty() {
        return None;
    }
    mine.retain(|b| document::added(&new, std::slice::from_ref(b)).is_empty());
    Some(document::added(&all, &mine).is_empty())
}
/// What one person wrote at two times. Where that cannot be merged, the page has both, one behind the
/// other.
fn joined(base: &str, new: &str, old: &str) -> String {
    let (mut md, clashes) = document::merge(base, new, old);
    for c in clashes.iter().rev().filter(|c| !c.theirs.trim().is_empty()) {
        let words = c.theirs.trim_end();
        if c.at.is_empty() {
            md.insert_str(c.at.end, &format!("{words}\n\n"));
        } else {
            md.insert_str(c.at.end, &format!("\n\n{words}"));
        }
    }
    md
}
/// The open page and the kept edit of it as one. The editor can be without the words of that edit:
/// while a proof was on its way the page was shown as the others have it. `base` is what the editor
/// started from, `now` what stands in it.
pub(crate) fn united(base: &Text, now: &Text, k: &Kept) -> Text {
    let has = |all: &str, base: &str, mine: &str| holds(all, base, mine) == Some(true);
    let mine = &k.mine;
    let md = if base.md == mine.md {
        // The editor went on from there.
        now.md.clone()
    } else if now.md == base.md {
        // Nothing was typed. What others wrote comes back with their page.
        mine.md.clone()
    } else if has(&now.md, &k.base.md, &mine.md) {
        now.md.clone()
    } else if has(&mine.md, &base.md, &now.md) {
        mine.md.clone()
    } else {
        joined(&base.md, &now.md, &mine.md)
    };
    let title = if now.title != base.title || mine.title == k.base.title {
        &now.title
    } else {
        &mine.title
    };
    let title = title.clone();
    Text { title, md }
}
/// Two edits of a page as one: from what `old` started with to what `new` ended with.
fn both(old: &Value, new: &Value) -> Value {
    let (was, a, b) = (Text::of(&new["base"]), Text::of(old), Text::of(new));
    let mut out = old.clone();
    for f in FIELDS {
        if let Some(v) = new.get(f) {
            out[f] = v.clone();
        }
    }
    if b.title == was.title {
        out["title"] = json!(a.title);
    }
    if was.md != a.md && !has(new, old) {
        // The later one was written without the words of the first.
        out["markdown"] = json!(joined(&was.md, &b.md, &a.md));
    }
    // Whoever sends it sees the evidence next to the new text, and decides whether it still fits.
    let typed = [old, new].map(|v| Some(&v["evidence"]).filter(|e| e.is_object()));
    if let Some(e) = match typed {
        [Some(a), Some(b)] => Some(both_proofs(a, b)),
        [a, b] => a.or(b).cloned(),
    } {
        out["evidence"] = e;
    }
    out
}
/// An edit has one source. With another one, the older evidence goes behind the note of the newer.
fn both_proofs(old: &Value, new: &Value) -> Value {
    let [a, b] = [old, new].map(|e| {
        let [note, source] = proof_of(e);
        (note, source)
    });
    let mut out = new.clone();
    let more = if a.1 == b.1 {
        a.0
    } else {
        format!("{}: {}", a.1, a.0)
    };
    if !b.0.contains(&more) {
        out["note"] = json!(format!("{}\n\n{more}", b.0));
    }
    out
}
fn proof_of(evidence: &Value) -> [String; 2] {
    ["note", "source_ref"].map(|k| evidence[k].as_str().unwrap_or_default().to_string())
}

impl Held {
    pub(crate) fn has_words(&self) -> bool {
        let input = &self.input;
        input.get("archived").is_none() && Text::of(input) != Text::of(&input["base"])
    }
}
impl Work {
    /// A page has one kept edit. A second one never takes the place of the first: the base stays the
    /// oldest, and the words are the newest.
    pub(crate) fn unite(&mut self) {
        while self.kept.len() > 1 {
            let new = self.kept.remove(1);
            self.join(&new.input);
            self.kept[0].remote = new.remote;
        }
    }
    /// Another edit of the page belongs to the kept one.
    fn join(&mut self, edit: &Value) {
        let Some(k) = self.kept.first_mut() else {
            return;
        };
        let after = Text::of(&edit["base"]) == Text::of(&k.input);
        let before = Text::of(&k.input["base"]) == Text::of(edit) || has(&k.input, edit);
        k.input = if before && !after {
            both(edit, &k.input)
        } else {
            both(&k.input, edit)
        };
        k.key = uuid::Uuid::new_v4().to_string();
    }
    /// What was written behind a kept edit belongs to it, whenever that was. Not what may have
    /// arrived. False when there is nothing like that.
    pub(crate) fn fold(&mut self) -> bool {
        let more = |q: &Queued| writes(&q.write.input) && !q.sent;
        if self.kept.is_empty() || !self.queue.iter().any(more) {
            return false;
        }
        let all = std::mem::take(&mut self.queue).into_iter();
        let (more, rest): (Vec<_>, Vec<_>) = all.partition(more);
        self.queue = rest;
        for q in more {
            self.join(&original(&q.write.input));
        }
        // Nothing is left to keep when it was typed back to what it was.
        self.kept.retain(|k| {
            Text::of(&k.input) != Text::of(&k.input["base"]) || k.input["evidence"].is_object()
        });
        true
    }
    /// The server refused a save. Its words wait for a person now, with everything written after it.
    /// False when it is no longer there.
    fn refuse(&mut self, key: &str, why: &Value) -> bool {
        let Some(at) = self.queue.iter().position(|q| q.write.key == key) else {
            return false;
        };
        let input = original(&self.queue.remove(at).write.input);
        if Text::of(&input) != Text::of(&input["base"]) {
            if self.kept.is_empty() {
                self.kept.push(Held {
                    key: key.into(),
                    input,
                    remote: why.clone(),
                });
            } else {
                self.join(&input);
                self.kept[0].remote = why.clone();
            }
        }
        self.fold();
        true
    }
    fn shown(&self) -> Option<Kept> {
        self.kept.first().and_then(shown)
    }
}
fn shown(k: &Held) -> Option<Kept> {
    let p = Pending {
        key: k.key.clone(),
        op: "page.save".into(),
        input: k.input.clone(),
        base_rev: String::new(),
    };
    kept(&p, &k.remote)
}

/// Put an edit on top of what the server has now. False when both changed the same place, and then
/// nothing about the edit changes.
fn rebase(p: &mut Pending, now: &Value) -> bool {
    let base = p.input["base"].clone();
    if !base.is_object() || !now["markdown"].is_string() {
        return false;
    }
    // To archive is no edit. It is about the page as the person saw it, and about no other.
    if p.input["archived"] == true && Text::of(now) != Text::of(&p.input) {
        return false;
    }
    let mut input = p.input.clone();
    if input.get("own").is_none() {
        let own = FIELDS.iter().chain(&["base", "expected"]);
        let own = own.filter_map(|f| Some((f.to_string(), p.input.get(*f)?.clone())));
        input["own"] = Value::Object(own.collect());
    }
    for f in FIELDS {
        let [b, m, t] = [&base, &p.input, now].map(|v| v.get(f).unwrap_or(&Value::Null));
        let merged = match (f, document::field(b, m, t)) {
            (_, Some(v)) => v,
            ("title", None) => return false,
            ("markdown", None) => {
                let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
                let (md, clashes) = document::merge(&s(b), &s(m), &s(t));
                if !clashes.is_empty() {
                    return false;
                }
                json!(md)
            }
            // Where a page stands is no text that could get lost.
            (_, None) => m.clone(),
        };
        match merged {
            Value::Null => input.as_object_mut().and_then(|o| o.remove(f)),
            v => input.as_object_mut().and_then(|o| o.insert(f.into(), v)),
        };
        input["base"][f] = t.clone();
    }
    let rev = now["rev"].as_str().unwrap_or("0");
    input["expected"] = json!(rev);
    p.base_rev = rev.into();
    p.input = input;
    true
}

pub(super) fn kept(p: &Pending, remote: &Value) -> Option<Kept> {
    let input = &original(&p.input);
    let base = input.get("base").filter(|b| is_save(p) && b.is_object())?;
    let why = match remote["code"].as_str() {
        Some("stale_revision") => None,
        Some("not_found") => Some("This page is no longer there".to_string()),
        Some("cursor_expired") => Some("The workspace went back to an earlier state".to_string()),
        _ => Some(
            remote["message"]
                .as_str()
                .unwrap_or("The server refused it")
                .into(),
        ),
    };
    let (base, mine) = (Text::of(base), Text::of(input));
    // A page that only moved or went away has no words to keep. It must not hide an edit that has.
    (base != mine).then_some(Kept {
        key: p.key.clone(),
        page: input["id"].as_str()?.into(),
        base,
        mine,
        why,
        proof: Some(&input["evidence"])
            .filter(|e| e.is_object())
            .map(proof_of),
        saving: false,
    })
}

/// A save that asks for an address the page did not have.
fn renames(input: &Value) -> bool {
    input["slug"].is_string()
        && (input["expected"] == "0" || input["slug"] != input["base"]["slug"])
}

/// The revision a save makes out of `rev`.
fn next(rev: &str) -> String {
    (rev.parse::<u64>().unwrap_or(0) + 1).to_string()
}

/// The page out of a reply. `None` when it only became a proposal.
fn page_of(reply: &Value) -> Option<&Value> {
    let d = &reply["data"];
    (d["type"] == "page").then(|| &d["value"])
}

/// `p` with what somebody wrote into the same page after it. The window wrote on without what may
/// have been merged in here meanwhile.
fn grown(p: &Pending, more: &Value) -> Pending {
    let mut out = p.clone();
    out.input = original(&p.input);
    out.base_rev = out.input["expected"].as_str().unwrap_or("0").into();
    for f in FIELDS {
        if let Some(v) = more.get(f) {
            out.input[f] = v.clone();
        }
    }
    out
}

/// The request a save goes out with.
pub(super) struct Attempt {
    pub key: String,
    pub restores: Option<String>,
    /// No earlier request can have arrived.
    pub first: bool,
    /// This request set the mark on the disk that it may have arrived. Another window can have set one
    /// for the same request, and that one is not ours to take away.
    pub marked: bool,
}

impl Worker {
    /// Put a save into the queue on this disk. A page typed into for an hour without a connection is
    /// one edit: what no request has carried yet still grows. `replaces` is the kept edit somebody
    /// decided about with this one.
    pub(super) fn queue_page(
        &mut self,
        p: &Pending,
        replaces: Option<&str>,
        seen: &Seen,
    ) -> rusqlite::Result<()> {
        let unsent = &self.unsent;
        // Another window may have sent it meanwhile.
        let free = |q: &Queued| unsent.contains(&q.write.key) && !q.sent;
        let new = self.store.work(p.subject(), |w| {
            let mut p = p.clone();
            w.other.retain(|k| replaces != Some(&*k.key));
            if replaces.is_some_and(|key| w.kept.iter().any(|k| k.key == key)) {
                // They had everything before them that is still here.
                w.kept.clear();
                w.queue.retain(|q| {
                    !(free(q) && writes(&q.write.input) && has(&p.input, &q.write.input))
                });
            } else if let Some(q) = w.queue.last_mut().filter(|q| free(q)) {
                let to = &mut q.write;
                if plain(&p.input) && plain(&to.input) {
                    *to = grown(to, &p.input);
                    return false;
                }
                if p.input["archived"] == false && to.input["archived"] == true {
                    // It never went away, but it may come back somewhere else.
                    let moved = p.input["slug"] != to.input["slug"];
                    w.queue.pop();
                    p.input.as_object_mut().and_then(|o| o.remove("archived"));
                    if !moved {
                        return false;
                    }
                }
            }
            w.queue.push(Queued {
                attempt: p.key.clone(),
                write: p,
                sent: false,
                restores: seen.restores.clone(),
                seen: seen.row.as_deref().cloned(),
            });
            true
        })?;
        if new {
            self.unsent.insert(p.key.clone());
        }
        if replaces.is_some() {
            self.tell_work(p.subject())?;
        }
        Ok(())
    }
    /// `p` did not leave after all. What was typed while it was tried is part of it again.
    pub(super) fn join_next(&mut self, p: &Pending) {
        let unsent = &self.unsent;
        let free = |q: &Queued| unsent.contains(&q.write.key) && !q.sent && plain(&q.write.input);
        let done = self.store.work(p.subject(), |w| {
            let at = w.queue.iter().position(|q| q.write.key == p.key);
            if let Some([first, next, ..]) = at.and_then(|n| w.queue.get_mut(n..))
                && free(first)
                && free(next)
            {
                first.write = grown(&first.write, &next.write.input);
                let gone = next.write.key.clone();
                w.queue.retain(|q| q.write.key != gone);
            }
        });
        if let Err(e) = done {
            tracing::warn!("local queue: {e}");
        }
    }

    /// Send a page. `known` has the pages as the server returned them during this round.
    pub(super) async fn save_page(
        &mut self,
        p: &mut Pending,
        attempt: &mut Attempt,
        known: &mut HashMap<String, Value>,
    ) -> Res<Value> {
        let id = p.input["id"].as_str().unwrap_or_default().to_string();
        let stale = || Fail::No(json!({"code": "stale_revision"}));
        // A save from an old queue does not say what it started from. It goes out as it is.
        let mut now = known
            .get(&id)
            .filter(|_| p.input["base"].is_object())
            .cloned();
        // The same words again when we do not know whether they arrived.
        if now.is_none() && attempt.first && p.input["base"].is_object() {
            now = match self.away.get(&id) {
                Some(page) if p.input["archived"] == false => Some(page.clone()),
                // The window wrote this before it heard of its own last save.
                _ => self.store.page(&id).map_err(sql)?.filter(|page| {
                    let rev = |v: &str| v.parse::<u64>().unwrap_or(0);
                    rev(page["rev"].as_str().unwrap_or("0")) > rev(&p.base_rev)
                }),
            };
        }
        let mut named = false;
        for _ in 0..5 {
            if let Some(now) = now.take() {
                let mut new = p.clone();
                if !rebase(&mut new, &now) {
                    return Err(stale());
                }
                self.changed(p, new, attempt)?;
            }
            // A command taken during the last request can have locked the window.
            if !self.proven {
                return Err(Fail::Later("locked".into()));
            }
            let mut sent = p.clone();
            sent.input = p.request();
            match self
                .call(&sent, &attempt.key, attempt.restores.as_deref())
                .await
            {
                Err(Fail::No(e))
                    if e["code"] == "stale_revision" && p.input["base"].is_object() =>
                {
                    let body = json!({"ref": format!("page:{id}")}).to_string();
                    match self.read("page.get", body).await {
                        // Somebody put it away in this moment, so ask again.
                        Err(Fail::No(gone))
                            if gone["code"] == "not_found" && p.input["archived"] == true => {}
                        // It is in the archive, and we never heard of the save that put it there: its
                        // reply was lost, or came to a window that is gone. The server brings back
                        // what it has, so nothing can be written over.
                        Err(Fail::No(gone))
                            if gone["code"] == "not_found"
                                && p.input["archived"] == false
                                && e["current_rev"].is_string() =>
                        {
                            let mut new = p.clone();
                            new.base_rev = e["current_rev"].as_str().unwrap_or("0").into();
                            new.input["expected"] = json!(new.base_rev);
                            self.changed(p, new, attempt)?;
                        }
                        found => now = Some(found?["data"].take()),
                    }
                }
                // Put away already, by us when the reply was lost, or by somebody else. That is what
                // was wanted. Whoever brings it back starts from there, and the server checks that.
                Err(Fail::No(e))
                    if e["code"] == "not_found"
                        && p.input["archived"] == true
                        && kept(p, &e).is_none() =>
                {
                    let mut page = p.input.clone();
                    page["rev"] = json!(next(&p.base_rev));
                    self.away.insert(id, page.clone());
                    return Ok(json!({"data": {"type": "page", "value": page}}));
                }
                // The source of the proof can be what is missing. Then the page itself is still there.
                Err(Fail::No(mut e))
                    if e["code"] == "not_found" && p.input["evidence"].is_object() =>
                {
                    let body = json!({"ref": format!("page:{id}")}).to_string();
                    let there = p.base_rev == "0"
                        || match self.read("page.get", body).await {
                            Ok(_) => true,
                            Err(Fail::No(gone)) if gone["code"] == "not_found" => false,
                            Err(other) => return Err(other),
                        };
                    if there {
                        let source = p.input["evidence"]["source_ref"].as_str();
                        let source = source.unwrap_or("The source");
                        e["code"] = json!("source_not_found");
                        e["message"] = json!(format!("{source} was not found"));
                    }
                    return Err(Fail::No(e));
                }
                // Some page nobody shows any more can still hold the address we made up.
                Err(Fail::No(e)) if e["code"] == "invalid_input" && !named && renames(&p.input) => {
                    named = true;
                    let tag = &uuid::Uuid::new_v4().simple().to_string()[..4];
                    let slug = p.input["slug"].as_str().unwrap_or_default();
                    let mut new = p.clone();
                    new.input["slug"] = json!(format!("{slug}-{tag}"));
                    self.changed(p, new, attempt)?;
                }
                reply => {
                    if let Some(page) = reply.as_ref().ok().and_then(page_of) {
                        if p.input["archived"] == true {
                            self.away.insert(id.clone(), page.clone());
                        }
                        known.insert(id.clone(), page.clone());
                    }
                    return reply;
                }
            }
        }
        // Somebody saves faster than we can follow. Next round.
        Err(Fail::Later("the page keeps changing".into()))
    }
    /// What goes out next instead of `p` is on the disk first. When it was taken back or written on
    /// meanwhile, the queue decides what becomes of it.
    fn changed(&mut self, p: &mut Pending, new: Pending, attempt: &mut Attempt) -> Res<()> {
        let key = self.store.work(p.subject(), |w| {
            let q = w.queue.iter_mut().find(|q| q.write == *p)?;
            q.write = new.clone();
            q.attempt = uuid::Uuid::new_v4().to_string();
            Some(q.attempt.clone())
        });
        let key = key.map_err(sql)?;
        attempt.key = key.ok_or_else(|| Fail::No(json!({"code": "stale_revision"})))?;
        *p = new;
        // Other bytes under another key, so nothing of it can have arrived.
        attempt.marked = false;
        let first = self.mark(p, &attempt.key)?;
        attempt.first = first.ok_or_else(|| Fail::Later("the queue changed".into()))?;
        attempt.marked = true;
        Ok(())
    }
    async fn read(&mut self, op: &str, body: String) -> Res<Value> {
        let (login, http) = (self.login.clone(), self.http.clone());
        self.receiving(login.post(&http, op, None, None, body.into()))
            .await
    }

    /// The server took this save. True when somebody took it back meanwhile.
    pub(super) fn settle_page(&mut self, p: &Pending, reply: &Value) -> Res<bool> {
        let page = page_of(reply);
        let text = |k: &str| page.map_or("", |p| p[k].as_str().unwrap_or_default());
        let row = page.map(|data| Row {
            kind: "page".into(),
            id: text("id").into(),
            rev: text("rev").into(),
            data: data.clone(),
        });
        // Only this window hears the revision of the archive. Who takes it back needs it, also after a
        // restart. Nothing behind this save has left yet.
        let put_away = page.filter(|_| p.input["archived"] == true);
        let rev = super::own_revision(p, reply);
        let follow = |w: &mut Work| {
            for q in &mut w.queue {
                if let Some(page) = put_away.filter(|_| q.write.input["archived"] == false) {
                    rebase(&mut q.write, page);
                }
                // From an old queue, and written on top of this one. It follows its revision like
                // every other write. A save that says what it started from is merged instead.
                let old = !p.is_merged() && !q.write.is_merged() && !q.sent;
                if let Some(rev) = rev.as_ref().filter(|_| old && q.write.key != p.key)
                    && q.write.base_rev == p.base_rev
                {
                    q.write.base_rev.clone_from(rev);
                    q.write.input["expected"] = json!(rev);
                }
            }
        };
        let event = reply["event_id"].as_str();
        let was = words(&original(&p.input));
        let inverse = self
            .store
            .settle_page(p, event, &was, row.as_ref(), follow)
            .map_err(sql)?;
        if let Some(page) = p.input["from"]["page"].as_str() {
            self.tell_work(page).map_err(sql)?;
        }
        Ok(inverse)
    }

    /// The server did not take this save. True when that is settled: its words wait for a person now,
    /// or somebody is asked whether to archive the page as it is.
    pub(super) fn keep(&mut self, p: &Pending, e: &Value) -> Res<bool> {
        let id = p.subject();
        if p.input["archived"] == true && e["code"] == "stale_revision" {
            let seen = Text::of(&original(&p.input));
            let undone = self.store.work(id, |w| {
                w.queue.retain(|q| q.write.key != p.key);
                // Taken back meanwhile. Then nothing is left of either, but for another address.
                let back = |q: &&mut Queued| q.write.input["archived"] == false;
                let back = w.queue.iter_mut().find(back);
                let back = back.and_then(|q| q.write.input.as_object_mut());
                back.and_then(|o| o.remove("archived")).is_some()
            });
            if !undone.map_err(sql)? && self.shown {
                self.tell(News::Archive {
                    page: id.into(),
                    seen,
                });
            }
            return Ok(true);
        }
        if kept(p, e).is_none() {
            return Ok(false);
        }
        let from = &p.input["from"];
        if let (Some(page), Some(key)) = (from["page"].as_str(), from["key"].as_str()) {
            // It was to be a new page. The words are where they came from again, first of all.
            let new = self.store.work(id, |w| {
                let mut all = w.clone();
                all.refuse(&p.key, e).then(|| all.kept.pop()).flatten()
            });
            let new = new.map_err(sql)?;
            let back = self.store.work(page, |w| {
                let old = w.kept.iter_mut().find(|k| k.key == key);
                let (Some(old), Some(new)) = (old, &new) else {
                    return false;
                };
                for f in ["title", "markdown", "evidence"] {
                    if let Some(v) = new.input.get(f) {
                        old.input[f] = v.clone();
                    }
                }
                old.key = uuid::Uuid::new_v4().to_string();
                old.remote = e.clone();
                true
            });
            if back.map_err(sql)? {
                self.store
                    .work(id, |w| {
                        w.queue
                            .retain(|q| q.write.key != p.key && !writes(&q.write.input));
                    })
                    .map_err(sql)?;
                self.tell_work(page).map_err(sql)?;
                return Ok(true);
            }
        }
        // Another window may have written on, so this is about what is on the disk.
        self.store.work(id, |w| w.refuse(&p.key, e)).map_err(sql)?;
        self.tell_work(id).map_err(sql)?;
        Ok(true)
    }
    /// Whether a page has a kept edit that took in what was written after it, whenever that was.
    pub(super) fn fold(&mut self, page: &str) -> Res<bool> {
        let more = self.store.work(page, Work::fold);
        let more = more.map_err(sql)?;
        if more {
            self.tell_work(page).map_err(sql)?;
        }
        Ok(more)
    }
    /// Tell the window what of a page waits for a decision now.
    fn tell_work(&mut self, page: &str) -> rusqlite::Result<()> {
        // A window that is closed hears all of it when it opens again.
        if !self.shown {
            return Ok(());
        }
        // An answer goes out with the restore counter of the replica. Before the restored rows are here
        // that is still the one the server refused, and it would refuse the answer as well.
        let refused = |w: &mut Work| w.kept.first()?.remote.get("restores").cloned();
        if self.store.work(page, refused)? == Some(json!(self.store.restore_counter()?)) {
            self.held.insert(page.into());
            return Ok(());
        }
        self.held.remove(page);
        self.tell_now(page)
    }
    /// The restored rows are on screen, so whatever waited for them can be answered now.
    pub(super) fn tell_held(&mut self) {
        for page in std::mem::take(&mut self.held) {
            if let Err(e) = self.tell_now(&page) {
                tracing::warn!("kept edit: {e}");
            }
        }
    }
    /// Another window can have heard of a refusal that this one waits for, or settled what this one
    /// still asks about. Both are only on the disk.
    pub(super) fn tell_elsewhere(&mut self) {
        let (Ok(all), Ok(queue)) = (self.store.conflicts(), self.store.pending()) else {
            return;
        };
        let ids = all.iter().filter_map(|c| c.1["input"]["id"].as_str());
        let ids = ids.map(String::from).chain(self.told.keys().cloned());
        for page in ids.collect::<std::collections::BTreeSet<_>>() {
            let now = self.store.work(&page, |w| w.shown());
            let now = now.map(|k| {
                k.map(|k| {
                    let saving = queue.iter().any(|p| p.input["from"]["key"] == k.key);
                    (k.key, saving)
                })
            });
            if now.is_ok_and(|now| now.as_ref() != self.told.get(&page))
                && let Err(e) = self.tell_work(&page)
            {
                tracing::warn!("kept edit: {e}");
            }
        }
    }
    fn tell_now(&mut self, page: &str) -> rusqlite::Result<()> {
        let mut now = self.store.work(page, |w| w.shown())?;
        if let Some(k) = &mut now {
            let queue = self.store.pending()?;
            k.saving = queue.iter().any(|p| p.input["from"]["key"] == k.key);
        }
        match &now {
            Some(k) => _ = self.told.insert(page.into(), (k.key.clone(), k.saving)),
            None => _ = self.told.remove(page),
        }
        self.tell(now.map_or_else(|| News::Settled(page.into()), News::Kept));
        Ok(())
    }
    /// The same for every page, when the window opens.
    pub(super) fn tell_kept(&mut self) {
        let all = self.store.conflicts().unwrap_or_default();
        let ids = all.iter().filter_map(|c| c.1["input"]["id"].as_str());
        for id in ids.collect::<std::collections::BTreeSet<_>>() {
            if let Err(e) = self.tell_work(id) {
                tracing::warn!("kept edit: {e}");
            }
        }
    }

    /// Put an edit that waits for a person on this disk, as the window has it by now.
    pub(super) fn store_kept(&mut self, k: &Kept) -> rusqlite::Result<()> {
        let text = |t: &Text| json!({"title": t.title, "markdown": t.md});
        let news = self.store.work(&k.page, |w| {
            let mut input = text(&k.mine);
            (input["id"], input["base"]) = (json!(k.page), text(&k.base));
            let proof = k.proof.as_ref();
            let proof = proof.map(|[note, source]| json!({"note": note, "source_ref": source}));
            if let Some(e) = &proof {
                input["evidence"] = e.clone();
            }
            match w.kept.first_mut() {
                Some(old) if old.key == k.key => {
                    // Somebody threw it away, or took that back.
                    match proof {
                        Some(e) => old.input["evidence"] = e,
                        None => _ = old.input.as_object_mut().and_then(|o| o.remove("evidence")),
                    }
                    for (to, t) in [(None, &k.mine), (Some("base"), &k.base)] {
                        let to = match to {
                            Some(base) => &mut old.input[base],
                            None => &mut old.input,
                        };
                        (to["title"], to["markdown"]) = (json!(t.title), json!(t.md));
                    }
                    false
                }
                // It took in more than this window knew.
                Some(_) => {
                    w.join(&input);
                    true
                }
                // The window noticed before the server did.
                None => {
                    let remote = match &k.why {
                        None => json!({"code": "stale_revision"}),
                        Some(why) => json!({ "message": why }),
                    };
                    w.kept.push(Held {
                        key: k.key.clone(),
                        input,
                        remote,
                    });
                    true
                }
            }
        })?;
        if news {
            self.tell_work(&k.page)?;
        }
        Ok(())
    }

    pub(super) fn asked(&mut self, ask: PageCmd) {
        match ask {
            PageCmd::Refresh => {}
            PageCmd::Settle { page, key } => {
                self.unkept.retain(|k| k.key != key);
                let gone = |w: &mut Work| w.kept.retain(|k| k.key != key);
                let done = self.store.work(&page, gone);
                if let Err(e) = done.and_then(|()| self.tell_work(&page)) {
                    tracing::warn!("kept edit: {e}");
                    // It still waits, so the window shows it again.
                    let _ = self.tell_work(&page);
                    self.refused(super::UNSAVED);
                }
            }
            PageCmd::Keep(k) => {
                self.unkept.retain(|old| old.key != k.key);
                self.unkept.push(k);
                if !self.store_rest() {
                    self.tell(News::Say(super::UNSAVED.into()));
                }
            }
            PageCmd::History { page, cursor } => self.asks.push((page, cursor)),
        }
    }

    /// Fetch the versions somebody asked for. `reached` is false when there is no connection.
    pub(super) async fn answer(&mut self, reached: bool) {
        while let Some((page, cursor)) = self.asks.first().cloned() {
            let mut body = json!({"page": page, "limit": 30});
            if let Some(c) = &cursor {
                body["cursor"] = json!(c);
            }
            let sent = if reached {
                self.read("page.history", body.to_string()).await
            } else {
                Err(Fail::Later(String::new()))
            };
            let found = match sent {
                Ok(mut v) => Ok(v["data"].take()),
                Err(Fail::No(e)) => Err(e["message"].as_str().unwrap_or("No answer").to_string()),
                Err(_) => Err("History needs a connection".to_string()),
            };
            self.asks.remove(0);
            self.tell(News::History { page, found });
        }
    }
}

/// A page nobody but this machine knows yet, as the replica would have it.
pub(super) fn row(p: &Pending) -> Value {
    let mut data = p.input.clone();
    if let Some(o) = data.as_object_mut() {
        for k in ["base", "own", "from", "expected", "archived"] {
            o.remove(k);
        }
    }
    data["updated_at"] = json!(chrono::Utc::now().to_rfc3339());
    data
}
