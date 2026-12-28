//! Wiki pages on their way to the server. An edit against a page that changed meanwhile is merged by
//! block. Where that is not possible it is kept, with both versions, until a person decides.
use super::{Fail, News, Pending, Res, Row, Worker, sql};
use crate::document;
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
}

/// Commands about pages that are not writes.
pub enum PageCmd {
    /// The person decided. The kept edit is no longer needed.
    Settle(String),
    /// The kept edit went on being edited.
    Keep(Kept),
    History {
        page: String,
        cursor: Option<String>,
    },
    /// Answer once every command before this one is in the store.
    Stored(std::sync::mpsc::Sender<()>),
}

pub(super) fn is_save(p: &Pending) -> bool {
    p.op == "page.save"
}

/// Give the base of an edit every field the edit has, so an untouched one never looks changed.
pub(super) fn complete_base(p: &mut Pending, before: &Value, rows: &[Row]) {
    if !p.input["base"].is_object() {
        return;
    }
    let old = rows.iter().find(|r| p.input["id"] == r.id.as_str());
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

/// Put an edit on top of what the server has now. False when both changed the same place, and then
/// nothing about the edit changes.
fn rebase(p: &mut Pending, now: &Value) -> bool {
    let base = p.input["base"].clone();
    if !base.is_object() || !now["markdown"].is_string() {
        return false;
    }
    let mut input = p.input.clone();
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
    let input = &p.input;
    let base = input.get("base").filter(|b| is_save(p) && b.is_object())?;
    let why = match remote["code"].as_str() {
        Some("stale_revision") => None,
        Some("not_found") => Some("This page is no longer there".to_string()),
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
    })
}

/// A save that asks for an address the page did not have.
fn renames(input: &Value) -> bool {
    input["slug"].is_string()
        && (input["expected"] == "0" || input["slug"] != input["base"]["slug"])
}

/// The page out of a reply. `None` when it only became a proposal.
fn page_of(reply: &Value) -> Option<&Value> {
    let d = &reply["data"];
    (d["type"] == "page").then(|| &d["value"])
}

impl Worker {
    /// Join an edit with the last one of the same page, if that one has not left yet. A page typed
    /// into for an hour without a connection is one edit.
    pub(super) fn join(&mut self, p: &Pending) -> bool {
        let last = self.store.pending().ok().and_then(|l| {
            l.into_iter()
                .rfind(|q| is_save(q) && q.input["id"] == p.input["id"])
        });
        let Some(mut q) = last.filter(|q| is_save(p) && self.unsent.contains(&q.key)) else {
            return false;
        };
        for f in FIELDS.iter().chain(&["archived"]) {
            if let Some(v) = p.input.get(*f) {
                q.input[*f] = v.clone();
            }
        }
        self.store.swap(&q, false).is_ok()
    }

    /// Send a page. `known` has the pages as the server returned them during this round.
    pub(super) async fn save_page(
        &mut self,
        p: &mut Pending,
        mut attempt: String,
        known: &mut HashMap<String, Value>,
    ) -> Res<Value> {
        let id = p.input["id"].as_str().unwrap_or_default().to_string();
        let stale = || Fail::No(json!({"code": "stale_revision"}));
        let mut now = known.get(&id).cloned();
        // The same words again when we do not know whether they arrived.
        let sure = !self.uncertain.contains(&p.key);
        if now.is_none() && sure && p.input["archived"] == false {
            now = self.away.get(&id).cloned();
        }
        let mut named = false;
        for _ in 0..5 {
            if let Some(now) = now.take() {
                if !rebase(p, &now) {
                    return Err(stale());
                }
                let new = self.store.swap(p, true).map_err(sql)?;
                attempt = new.unwrap_or(attempt);
            }
            let mut sent = p.clone();
            sent.input.as_object_mut().and_then(|o| o.remove("base"));
            match self.call(&sent, &attempt).await {
                Err(Fail::No(e))
                    if e["code"] == "stale_revision" && p.input["base"].is_object() =>
                {
                    let body = json!({"ref": format!("page:{id}")}).to_string();
                    let found = self.login.post(&self.http, "page.get", None, body.into());
                    now = Some(found.await?["data"].take());
                }
                // Some page nobody shows any more can still hold the address we made up.
                Err(Fail::No(e)) if e["code"] == "invalid_input" && !named && renames(&p.input) => {
                    named = true;
                    let tag = &uuid::Uuid::new_v4().simple().to_string()[..4];
                    let slug = p.input["slug"].as_str().unwrap_or_default();
                    p.input["slug"] = json!(format!("{slug}-{tag}"));
                    let new = self.store.swap(p, true).map_err(sql)?;
                    attempt = new.unwrap_or(attempt);
                }
                reply => {
                    if let Some(page) = reply.as_ref().ok().and_then(page_of) {
                        if p.input["archived"] == true {
                            self.away.insert(id.clone(), page.clone());
                        }
                        known.insert(id, page.clone());
                    }
                    return reply;
                }
            }
        }
        // Somebody saves faster than we can follow. Next round.
        Err(Fail::Later("the page keeps changing".into()))
    }

    /// The next pull may take a while. Until then the page stays as the reply has it.
    pub(super) fn remember(&mut self, p: &Pending, reply: &Value) {
        let Some(page) = page_of(reply) else { return };
        let text = |k: &str| page[k].as_str().unwrap_or_default().to_string();
        let row = (p.input["archived"] != true).then(|| Row {
            kind: "page".into(),
            id: text("id"),
            rev: text("rev"),
            data: page.clone(),
        });
        self.fresh.insert(text("id"), row);
    }
    /// The replica with our own latest saves.
    pub(super) fn rows(&self) -> rusqlite::Result<Vec<Row>> {
        let mut rows = self.store.rows()?;
        let number = |r: &Row| r.rev.parse::<u64>().unwrap_or(0);
        for (id, new) in &self.fresh {
            let at = rows.iter().position(|r| r.kind == "page" && r.id == *id);
            match (at, new) {
                // A repeated request answers with what it did the first time.
                (Some(n), Some(new)) if number(&rows[n]) >= number(new) => {}
                (Some(n), Some(new)) => rows[n] = new.clone(),
                (Some(n), None) => {
                    rows.remove(n);
                }
                (None, Some(new)) => rows.push(new.clone()),
                (None, None) => {}
            }
        }
        Ok(rows)
    }

    /// The server did not take this edit of a page. False when it is not one we could show again.
    pub(super) fn keep(&mut self, p: &Pending, e: &Value) -> Res<bool> {
        let Some(k) = kept(p, e) else {
            return Ok(false);
        };
        self.store.conflict(p, e).map_err(sql)?;
        self.tell(News::Kept(k));
        Ok(true)
    }
    /// A later edit of a page that already has a kept one belongs to it.
    pub(super) fn keep_more(&mut self, p: &Pending) -> Res<bool> {
        let all = self.store.conflicts().map_err(sql)?;
        let first = all.into_iter().find(|(_, local, _)| {
            local["op"] == "page.save"
                && local["input"]["id"] == p.input["id"]
                && local["input"]["base"].is_object()
        });
        let Some((key, local, remote)) = first else {
            return Ok(false);
        };
        let mut input = local["input"].clone();
        for f in FIELDS {
            if let Some(v) = p.input.get(f) {
                input[f] = v.clone();
            }
        }
        let q = Pending {
            key,
            input,
            ..p.clone()
        };
        self.store.settle(&p.key, None, None).map_err(sql)?;
        if !self.keep(&q, &remote)? {
            // Typed back to what it was.
            self.store.forget(&q.key).map_err(sql)?;
        }
        Ok(true)
    }
    /// Tell the window about edits that are still waiting for a decision.
    pub(super) fn tell_kept(&self) {
        for (key, local, remote) in self.store.conflicts().unwrap_or_default() {
            let p = Pending {
                key,
                op: local["op"].as_str().unwrap_or_default().into(),
                input: local["input"].clone(),
                base_rev: String::new(),
            };
            if let Some(k) = kept(&p, &remote) {
                self.tell(News::Kept(k));
            }
        }
    }

    pub(super) fn asked(&mut self, ask: PageCmd) {
        match ask {
            PageCmd::Stored(done) => {
                let _ = done.send(());
            }
            PageCmd::Settle(key) => {
                if let Err(e) = self.store.forget(&key) {
                    tracing::warn!("kept edit: {e}");
                }
            }
            PageCmd::Keep(k) => {
                let found = self.store.conflicts().unwrap_or_default();
                let old = found.into_iter().find(|c| c.0 == k.key);
                let (mut input, remote) = match old {
                    Some((_, mut local, remote)) => (local["input"].take(), remote),
                    // The window noticed before the server did.
                    None => {
                        let why = match &k.why {
                            None => json!({"code": "stale_revision"}),
                            Some(why) => json!({ "message": why }),
                        };
                        (json!({"id": k.page, "base": {}}), why)
                    }
                };
                input["title"] = json!(k.mine.title);
                input["markdown"] = json!(k.mine.md);
                for (f, v) in [("title", k.base.title), ("markdown", k.base.md)] {
                    input["base"][f] = json!(v);
                }
                let p = Pending {
                    key: k.key,
                    op: "page.save".into(),
                    input,
                    base_rev: String::new(),
                };
                if let Err(e) = self.store.conflict(&p, &remote) {
                    self.tell(News::Say(format!("Not saved: {e}")));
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
                let body = body.to_string().into();
                self.login
                    .post(&self.http, "page.history", None, body)
                    .await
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

/// A page nobody but this machine knows yet, as a row of the replica.
pub(super) fn row(p: &Pending, id: &str) -> Row {
    let mut data = p.input.clone();
    if let Some(o) = data.as_object_mut() {
        for k in ["base", "expected", "archived"] {
            o.remove(k);
        }
    }
    data["updated_at"] = json!(chrono::Utc::now().to_rfc3339());
    Row {
        kind: "page".into(),
        id: id.into(),
        rev: "0".into(),
        data,
    }
}
