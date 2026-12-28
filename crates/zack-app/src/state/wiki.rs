//! The open wiki page: what keys and clicks do to it, when it is saved, and what happens when
//! somebody else saved it first. The rules for blocks are in [`crate::document`].
use super::*;
use crate::document::edit::{Caret, Editor, Pick, Spot, fresh};
use crate::document::{self, Doc, Kind, inline};
use crate::sync::{Kept, PageCmd, Text};
use rune::{ClipboardContent, InputPress, Key, KeyEvent};

/// Seconds after the last letter until a page is saved.
const PAUSE: f64 = 0.8;
pub const TITLE: &str = "wiki-title";

/// Everything a person can do to a page besides typing.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// A page below another one, or at the top.
    New(Option<String>),
    Menu(String),
    Rename(String),
    Move(String, Option<String>),
    Archive(String),
    /// Close or open the list of versions.
    History,
    More,
    Version(Option<usize>),
    Restore(usize),
    /// Send an edit again that the server refused.
    Again,
    Settle(usize, Pick),
    SettleTitle(Pick),
    Tick(u64),
    /// Write in a block that shows something else than its text.
    Write(u64),
    Pick(u64),
    /// Show a diagram as its source, or draw it.
    Source(u64, bool),
    BlockMenu(u64),
    Turn(Kind),
    Language(u64),
    SetLanguage(u64, String),
    Duplicate,
    Delete,
    Row(Spot, bool),
    Column(Spot, bool),
    /// Choose from the menu at the caret.
    Pop(usize),
    /// Write below the last block.
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pop {
    /// `/` and what to insert.
    Block,
    /// `[[` and what to link.
    Link,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Popup {
    pub kind: Pop,
    pub spot: Spot,
    /// Where the typed `/` or `[[` starts.
    pub from: usize,
    pub sel: usize,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Block(Option<Kind>),
    Image,
    LinkPage,
    Page(String),
    Issue(String),
    Create(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    pub rev: String,
    pub title: String,
    pub md: String,
    pub who: String,
    pub at: String,
    /// What changed against the version before.
    pub what: String,
}
#[derive(Clone, Default)]
pub struct History {
    /// Newest first.
    pub list: Vec<Version>,
    pub cursor: Option<String>,
    /// The version on screen: its place in the list, its blocks and which of them it brought.
    pub shown: Option<(usize, Doc, HashSet<usize>)>,
    pub waiting: bool,
    pub problem: Option<String>,
}

/// A page as it was, to undo what was done to it as a whole.
#[derive(Clone, Debug, PartialEq)]
pub struct Before {
    /// Its slug now.
    now: String,
    /// `None` when there was no such page.
    then: Option<Page>,
    /// Pages that stood below it. Only for one that was archived.
    below: Vec<String>,
}

#[derive(Default)]
pub struct Wiki {
    /// Slug of the page in the editor.
    pub page: String,
    /// Counts the pages opened. The address of a page changes with its first title, this does not.
    pub opened: u64,
    pub ed: Editor,
    pub title: TextEdit,
    /// What the server or its queue has of our text, or what a kept edit started from.
    base: Text,
    /// What the page looked like when it was last merged into a disputed edit.
    seen: Option<Text>,
    /// Another title somebody gave the page while we did.
    pub their_title: Option<String>,
    unsaved: bool,
    /// Edits the server did not take, by page.
    pub kept: HashMap<String, Kept>,
    /// Key of the kept edit that the next save stands for.
    pub(super) replaces: Option<String>,
    pub popup: Option<Popup>,
    pub history: Option<History>,
    /// Diagrams shown as source.
    pub source: HashSet<u64>,
    /// Block a drag of the mouse started in.
    pub press: Option<u64>,
    /// Gap a dragged block would go to.
    pub gap: Option<usize>,
    /// Page a dragged page would go below. Empty for the top.
    pub nest: Option<String>,
    /// The field to focus once this action is done.
    pub(super) want: Option<String>,
    /// The field that was asked for last, and until when. A block that turns into another kind may
    /// build its field anew, and the caret has to survive that.
    asked: Option<(String, f64)>,
}

pub fn field_key(s: Spot) -> String {
    match s.cell {
        None => format!("text-{}", s.block),
        Some((r, c)) => format!("cell-{}-{r}-{c}", s.block),
    }
}
pub fn row_key(block: u64) -> String {
    format!("block-{block}")
}

/// A name for the address of a page: letters, digits and dashes.
pub fn slug(title: &str) -> String {
    let mut out = String::new();
    for c in title.to_lowercase().chars() {
        match c {
            'ä' => out.push_str("ae"),
            'ö' => out.push_str("oe"),
            'ü' => out.push_str("ue"),
            'ß' => out.push_str("ss"),
            c if c.is_ascii_alphanumeric() => out.push(c),
            _ if !out.is_empty() && !out.ends_with('-') => out.push('-'),
            _ => {}
        }
    }
    out.truncate(60);
    out.trim_matches('-').to_string()
}

/// "Renamed, 3 lines added, 1 removed".
fn changes(old: &Version, new: &Version) -> String {
    let mut lines: HashMap<&str, i64> = HashMap::new();
    for (md, by) in [(&new.md, 1), (&old.md, -1)] {
        for l in md.lines().filter(|l| !l.trim().is_empty()) {
            *lines.entry(l).or_default() += by;
        }
    }
    let added: i64 = lines.values().filter(|n| **n > 0).sum();
    let gone: i64 = -lines.values().filter(|n| **n < 0).sum::<i64>();
    let mut out = vec![];
    if old.title != new.title {
        out.push("Renamed".to_string());
    }
    let line = |n: i64| if n == 1 { "line" } else { "lines" };
    if added > 0 {
        out.push(format!("{added} {} added", line(added)));
    }
    if gone > 0 && added > 0 {
        out.push(format!("{gone} removed"));
    } else if gone > 0 {
        out.push(format!("{gone} {} removed", line(gone)));
    }
    if out.is_empty() {
        out.push(
            if old.md == new.md {
                "Moved"
            } else {
                "Moved lines"
            }
            .into(),
        );
    }
    out.join(", ")
}

impl Wiki {
    /// An edit that waited for evidence is on its way. Moving or archiving the page is not that edit.
    pub(super) fn sent(&mut self, input: &serde_json::Value) -> Option<String> {
        let id = input["id"].as_str()?;
        let k = self.kept.get(id)?;
        if input["title"] != k.mine.title || input["markdown"] != k.mine.md {
            return None;
        }
        let k = self.kept.remove(id)?;
        self.base = k.mine;
        Some(k.key)
    }
}

impl State {
    /// Bring the editor in line with the page on screen and with what others saved.
    pub(super) fn wiki_sync(&mut self) {
        let Some(p) = self.db.page(&self.page) else {
            return;
        };
        let known = self.wiki.seen.as_ref().unwrap_or(&self.wiki.base);
        let same = self.wiki.page == p.id;
        if same && known.title == p.name && known.md == p.md {
            return;
        }
        let now = Text {
            title: p.name.clone(),
            md: p.md.clone(),
        };
        if same {
            return self.wiki_merge(&now);
        }
        let kept = std::mem::take(&mut self.wiki.kept);
        let id = p.remote.as_ref().map(|r| &r.id);
        let mine = id.and_then(|id| kept.get(id)).cloned();
        self.wiki = Wiki {
            page: p.id.clone(),
            opened: self.wiki.opened + 1,
            kept,
            ..Wiki::default()
        };
        let (base, text) = mine.map_or((now.clone(), now.clone()), |k| (k.base, k.mine));
        self.wiki.ed = Editor::open(&text.md);
        self.wiki.title = TextEdit::new(text.title);
        let old = base != now;
        self.wiki.base = base;
        if old {
            self.wiki_merge(&now);
        }
    }
    /// Read the open page again, as if it had just been opened.
    fn reopen(&mut self) {
        let history = self.wiki.history.take();
        self.wiki.page.clear();
        self.wiki_sync();
        if history.is_some() {
            self.wiki.history = Some(History::default());
            self.ask_history(None);
        }
    }
    /// A new version of the workspace is about to replace this one. A page may have another address
    /// in it, or be gone.
    pub(super) fn follow_page(&mut self, new: &Db) {
        let id = |p: &Page| p.remote.as_ref().map(|r| r.id.clone());
        let Some(old) = self.db.page(&self.page).and_then(id) else {
            return;
        };
        if let Some(p) = new.pages.iter().find(|p| id(p).as_ref() == Some(&old)) {
            if self.wiki.page == self.page {
                self.wiki.page.clone_from(&p.id);
            }
            self.page.clone_from(&p.id);
        } else if new.page(&self.page).is_none() && self.wiki.unsaved && self.wiki.page == self.page
        {
            // Somebody took the page away while we wrote in it.
            self.wiki.unsaved = false;
            let k = Kept {
                key: uuid::Uuid::new_v4().to_string(),
                page: old,
                base: self.wiki.base.clone(),
                mine: self.wiki_text(),
                why: Some("This page is no longer there".into()),
            };
            self.keep(k.clone());
            self.wiki_kept(k);
        }
    }
    /// Undoing something else leaves the text of pages alone. They have their own undo.
    pub(super) fn keep_pages(&mut self, mut pages: Vec<Page>) {
        for p in &mut pages {
            if let Some(old) = self.db.page(&p.id) {
                p.facts.clone_from(&old.facts);
            }
        }
        self.db.pages = pages;
    }
    fn keep(&mut self, k: Kept) {
        if let Some(live) = &mut self.live {
            live.page(PageCmd::Keep(k));
        }
    }
    /// Changes of an agent go out with evidence.
    pub fn needs_proof(&self) -> bool {
        self.live.is_some() && self.db.person(&self.db.me).is_some_and(|p| !p.human)
    }
    pub fn disputed(&self) -> bool {
        !self.wiki.ed.disputes.is_empty() || self.wiki.their_title.is_some()
    }
    /// The edit of the open page that the server refused, if any.
    pub fn kept(&self) -> Option<&Kept> {
        let p = self.db.page(&self.wiki.page)?;
        self.wiki.kept.get(&p.remote.as_ref()?.id)
    }
    /// Somebody else's version arrived.
    fn wiki_merge(&mut self, now: &Text) {
        let w = &mut self.wiki;
        let title = w.title.text.trim().to_string();
        w.ed.merge(&w.base.md, &now.md);
        w.their_title = None;
        match document::field(&w.base.title, &title, &now.title) {
            Some(t) if t == title => {}
            Some(t) => w.title = TextEdit::new(t),
            None => w.their_title = Some(now.title.clone()),
        }
        w.popup = None;
        if self.disputed() {
            self.wiki.seen = Some(now.clone());
        } else {
            self.wiki.base = now.clone();
            self.wiki.seen = None;
        }
        if self.disputed() || self.wiki_text() != *now || self.kept().is_some() {
            self.wiki_dirty();
        }
    }

    // ── Saving ─────────────────────────────────────────────────────────────

    fn wiki_text(&self) -> Text {
        let title = self.wiki.title.text.trim();
        Text {
            title: if title.is_empty() { "Untitled" } else { title }.into(),
            md: self.wiki.ed.doc.markdown(),
        }
    }
    fn wiki_dirty(&mut self) {
        self.wiki.unsaved = true;
        self.pending.retain(|x| x.1 != Timer::SavePage);
        self.timers.retain(|x| x.1 != Timer::SavePage);
        self.after(PAUSE, Timer::SavePage);
    }
    /// Whether the page has letters the queue does not have yet.
    pub fn wiki_unsaved(&self) -> bool {
        self.wiki.unsaved
    }
    /// Hand the open page over to the queue. Safe to call at any time.
    pub fn wiki_save(&mut self) {
        if !std::mem::take(&mut self.wiki.unsaved) {
            return;
        }
        let text = self.wiki_text();
        let mut kept = self.kept().cloned();
        if text == self.wiki.base && kept.is_none() {
            return;
        }
        let page = self.db.page(&self.wiki.page).and_then(|p| p.remote.clone());
        if kept.is_none()
            && self.needs_proof()
            && let Some(r) = page
        {
            // Nobody is asked for evidence in the middle of a word. The edit waits on this disk.
            kept = Some(Kept {
                key: uuid::Uuid::new_v4().to_string(),
                page: r.id,
                base: self.wiki.base.clone(),
                mine: text.clone(),
                why: Some("An agent has to say what supports it".into()),
            });
        }
        if self.disputed() || kept.as_ref().is_some_and(|k| k.why.is_some()) {
            // It waits for a decision. Remember the letters and send nothing.
            let page = self
                .db
                .page(&self.wiki.page)
                .and_then(|p| p.remote.as_ref());
            let Some(page) = page.map(|r| r.id.clone()) else {
                return;
            };
            let (key, why) = kept.map_or_else(
                || (uuid::Uuid::new_v4().to_string(), None),
                |k| (k.key, k.why),
            );
            let k = Kept {
                key,
                page,
                base: self.wiki.base.clone(),
                mine: text,
                why,
            };
            self.wiki.kept.insert(k.page.clone(), k.clone());
            return self.keep(k);
        }
        if let Some(k) = kept {
            self.wiki.kept.remove(&k.page);
            if text == self.wiki.base {
                if let Some(live) = &mut self.live {
                    live.page(PageCmd::Settle(k.key));
                }
                return;
            }
            // The disk lets go of it in the moment it has the new save.
            self.wiki.replaces = Some(k.key);
        }
        let page = self.wiki.page.clone();
        let Some(p) = self.db.page(&page) else { return };
        // A new page takes its address from its first title.
        let new =
            p.id.rsplit('/')
                .next()
                .unwrap_or(&p.id)
                .starts_with("untitled");
        let rename = (new && text.title != "Untitled").then(|| {
            let parent = p.id.rsplit_once('/').map(|x| x.0.to_string());
            self.free_slug(parent.as_deref(), &text.title)
        });
        let base = std::mem::replace(&mut self.wiki.base, text.clone());
        self.write_page(&page, Some(&base), &text, rename.as_deref());
        if let Some(slug) = rename {
            self.wiki.page.clone_from(&slug);
            self.page = slug;
        }
    }
    /// The window closes: what was typed last has to reach the disk.
    pub fn quit(&mut self, _tx: &mut Tx) {
        self.wiki_save();
        if let Some(live) = &mut self.live {
            live.settle();
        }
    }
    /// Change a page here and on the server.
    fn write_page(&mut self, page: &str, base: Option<&Text>, text: &Text, slug: Option<&str>) {
        let Some(p) = self.db.page_mut(page) else {
            return;
        };
        let base = base.cloned().unwrap_or(Text {
            title: p.name.clone(),
            md: p.md.clone(),
        });
        let remote = p.remote.clone();
        (p.name, p.md) = (text.title.clone(), text.md.clone());
        p.editor = "you, now".into();
        let to = slug.unwrap_or(page).to_string();
        let mut input = json!({"title": text.title, "markdown": text.md, "slug": to,
            "base": {"title": base.title, "markdown": base.md, "slug": page}});
        if let Some(i) = self.db.page(page).and_then(|p| p.remote.as_ref())
            && i.rev == "0"
        {
            input["purpose"] = json!("knowledge");
            input["scope"] = json!("workspace");
        }
        if to != page {
            self.readdress(page, &to);
        }
        for l in wiki_links(&text.md) {
            let l = l.split('|').next().unwrap_or_default().trim().to_string();
            if let Some(q) = self.db.page_mut(&l)
                && l != to
                && !q.back.contains(&to)
            {
                q.back.push(to.clone());
            }
        }
        self.send("page.save", remote, input);
    }
    /// The page has another address now. Everything on screen that names it follows.
    fn readdress(&mut self, from: &str, to: &str) {
        for p in &mut self.db.pages {
            for x in p.back.iter_mut().chain(&mut p.parent) {
                if x == from {
                    *x = to.into();
                }
            }
        }
        if let Some(p) = self.db.page_mut(from) {
            p.id = to.into();
        }
        for b in self.undo.iter_mut().flat_map(|u| &mut u.3) {
            if b.now == from {
                b.now = to.into();
            }
        }
        let pages: Vec<String> = self.db.pages.iter().map(|p| p.id.clone()).collect();
        if let Some(p) = self.db.page_mut(to) {
            let parent = to.rsplit_once('/').map(|x| x.0.to_string());
            p.parent = parent.filter(|x| pages.contains(x));
        }
    }
    /// An address nobody uses yet.
    fn free_slug(&self, parent: Option<&str>, title: &str) -> String {
        // An address has 120 letters at most, and may still get a number.
        let room = 110_usize.saturating_sub(parent.map_or(0, str::len)).max(8);
        let mut name = slug(title);
        name.truncate(room);
        let name = name.trim_end_matches('-');
        let name = if name.is_empty() { "page" } else { name }.to_string();
        let full = parent.map_or(name.clone(), |p| format!("{p}/{name}"));
        let taken = |s: &str| self.db.page(s).is_some();
        if !taken(&full) {
            return full;
        }
        let mut n = 2;
        while taken(&format!("{full}-{n}")) {
            n += 1;
        }
        format!("{full}-{n}")
    }

    pub(super) fn wiki_kept(&mut self, k: Kept) {
        let page = self.db.pages.iter().find(|p| {
            let id = p.remote.as_ref().map(|r| &r.id);
            id == Some(&k.page)
        });
        let slug = page.map(|p| p.id.clone());
        if let Some(p) = slug.as_ref().and_then(|p| self.db.page_mut(p)) {
            // The server never had our text, and what it has comes with the next pull.
            (p.name, p.md) = (k.base.title.clone(), k.base.md.clone());
        }
        let new = !self.wiki.kept.contains_key(&k.page);
        let title = k.mine.title.clone();
        let why = k.why.clone();
        let base = k.base.clone();
        self.wiki.kept.insert(k.page.clone(), k);
        if slug.as_ref() == Some(&self.wiki.page) {
            // Everything since that base is ours again. What comes next is merged against it.
            if self.wiki.seen.is_none() {
                self.wiki.base = base;
            }
        }
        if new && !(slug.as_ref() == Some(&self.wiki.page) && self.screen == Screen::Wiki) {
            let text = match why {
                Some(w) => format!("{title} is not saved. {w}"),
                None => format!("Someone else changed {title} too"),
            };
            let act = slug.map_or(ToastAct::None, ToastAct::Page);
            self.say(text, act);
        }
    }

    // ── The page as a whole ────────────────────────────────────────────────

    fn page_step(&mut self, list: Vec<Before>, text: String) {
        if !self.awaiting_proof.is_empty() {
            return;
        }
        self.undo.push((None, None, vec![], list));
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.guard = false;
        self.say(text, ToastAct::Undo);
    }
    /// Take back what was done to whole pages.
    pub(super) fn undo_pages(&mut self, list: Vec<Before>) {
        self.wiki_save();
        for b in list.into_iter().rev() {
            match b.then {
                // It did not exist before.
                None => self.drop_page(&b.now),
                Some(p) if self.db.page(&b.now).is_none() => {
                    let text = Text {
                        title: p.name.clone(),
                        md: p.md.clone(),
                    };
                    let id = p.id.clone();
                    let remote = p.remote.clone();
                    self.db.pages.push(p);
                    self.sort_pages();
                    for q in &b.below {
                        if let Some(q) = self.db.page_mut(q) {
                            q.parent = Some(id.clone());
                        }
                    }
                    if let Some(live) = &mut self.live
                        && let Some(r) = remote
                    {
                        let input = json!({"id": r.id, "expected": r.rev, "title": text.title,
                            "markdown": text.md, "slug": id, "archived": false,
                            "base": {"title": text.title, "markdown": text.md, "slug": id}});
                        live.send("page.save", r.rev, input);
                    }
                    self.page = id;
                }
                Some(p) => {
                    let text = Text {
                        title: p.name.clone(),
                        md: p.md.clone(),
                    };
                    self.write_page(&b.now, None, &text, Some(&p.id));
                    if self.page == b.now {
                        self.page = p.id;
                    }
                }
            }
        }
        self.repair();
        self.reopen();
    }
    fn sort_pages(&mut self) {
        self.db.pages.sort_by(|a, b| a.id.cmp(&b.id));
    }
    /// Archive a page. What stands below it moves to the top of the tree.
    fn drop_page(&mut self, page: &str) {
        let Some(p) = self.db.page(page).cloned() else {
            return;
        };
        self.db.pages.retain(|q| q.id != page);
        for q in &mut self.db.pages {
            q.back.retain(|b| b != page);
            q.parent.take_if(|x| x == page);
        }
        let input = json!({"title": p.name, "markdown": p.md, "slug": p.id, "archived": true,
            "base": {"title": p.name, "markdown": p.md, "slug": p.id}});
        self.send("page.save", p.remote, input);
        if self.page == page {
            self.page = p
                .parent
                .filter(|x| self.db.page(x).is_some())
                .or_else(|| self.db.pages.first().map(|p| p.id.clone()))
                .unwrap_or_default();
        }
    }
    /// Move a page below another one. Its own pages come along.
    fn move_page(&mut self, page: &str, parent: Option<&str>) {
        let inside = |p: &str| p == page || p.starts_with(&format!("{page}/"));
        if parent.is_some_and(inside) {
            return;
        }
        let Some(p) = self.db.page(page) else { return };
        if p.parent.as_deref() == parent {
            return;
        }
        let name = p.name.clone();
        let leaf = page.rsplit('/').next().unwrap_or(page).to_string();
        let mut to = parent.map_or(leaf.clone(), |q| format!("{q}/{leaf}"));
        if self.db.page(&to).is_some() {
            to = self.free_slug(parent, &leaf);
        }
        let list: Vec<Page> = self
            .db
            .pages
            .iter()
            .filter(|p| inside(&p.id))
            .cloned()
            .collect();
        let mut steps = vec![];
        for p in list {
            let new = format!("{to}{}", &p.id[page.len()..]);
            let text = Text {
                title: p.name.clone(),
                md: p.md.clone(),
            };
            self.write_page(&p.id, None, &text, Some(&new));
            if self.page == p.id {
                self.page.clone_from(&new);
                self.wiki.page.clone_from(&new);
            }
            steps.push(Before {
                now: new,
                then: Some(p),
                below: vec![],
            });
        }
        self.sort_pages();
        let to = parent.and_then(|q| self.db.page(q)).map(|q| &q.name);
        let text = match to {
            Some(q) => format!("{name} is now below {q}"),
            None => format!("{name} is now at the top"),
        };
        self.page_step(steps, text);
    }
    fn new_page(&mut self, parent: Option<&str>, title: &str) -> String {
        let slug = self.free_slug(parent, if title.is_empty() { "untitled" } else { title });
        let title = if title.is_empty() { "Untitled" } else { title };
        let remote = self.live.is_some().then(|| Remote {
            id: uuid::Uuid::new_v4().to_string(),
            rev: "0".into(),
        });
        self.db.pages.push(Page {
            id: slug.clone(),
            name: title.into(),
            parent: parent.map(Into::into),
            editor: "you, now".into(),
            md: String::new(),
            facts: vec![],
            back: vec![],
            remote,
        });
        self.sort_pages();
        let text = Text {
            title: title.into(),
            md: String::new(),
        };
        self.write_page(&slug, None, &text, None);
        slug
    }

    pub(super) fn wiki_do(&mut self, act: Do) {
        match act {
            Do::New(parent) => {
                self.wiki_save();
                let slug = self.new_page(parent.as_deref(), "");
                let step = Before {
                    now: slug.clone(),
                    then: None,
                    below: vec![],
                };
                self.page_step(vec![step], "Page created".into());
                self.apply(Act::OpenPage(slug));
                self.wiki_sync();
                self.wiki.title = TextEdit::new(String::new());
                self.wiki.want = Some(TITLE.into());
            }
            Do::Menu(page) => {
                let Some(p) = self.db.page(&page) else { return };
                let item = |icon, text: &str, act| MenuItem {
                    glyph: Glyph::Icon(icon),
                    text: text.into(),
                    on: false,
                    act: Act::Wiki(act),
                };
                let mut items = vec![
                    item(&icons::PLUS, "New page inside", Do::New(Some(page.clone()))),
                    item(&icons::PAGE, "Rename", Do::Rename(page.clone())),
                ];
                if p.parent.is_some() {
                    let act = Do::Move(page.clone(), None);
                    items.push(item(&icons::PAGE, "Move to the top", act));
                }
                items.push(item(&icons::PAGE, "Archive", Do::Archive(page.clone())));
                self.ov = Some(Overlay::Menu(Menu {
                    title: p.name.clone(),
                    items,
                    sel: 0,
                    anchor: format!("page-{page}"),
                    back: None,
                }));
            }
            Do::Rename(page) => {
                self.apply(Act::OpenPage(page));
                self.wiki_sync();
                let len = self.wiki.title.text.len();
                self.wiki.title.set_selection(0, len);
                self.wiki.want = Some(TITLE.into());
            }
            Do::Move(page, parent) => {
                self.wiki_save();
                self.move_page(&page, parent.as_deref());
            }
            Do::Archive(page) => {
                self.wiki_save();
                let Some(p) = self.db.page(&page).cloned() else {
                    return;
                };
                let below = self
                    .db
                    .pages
                    .iter()
                    .filter(|q| q.parent.as_ref() == Some(&page));
                let step = Before {
                    now: page.clone(),
                    below: below.map(|q| q.id.clone()).collect(),
                    then: Some(p.clone()),
                };
                let text = format!("{} archived", p.name);
                self.drop_page(&page);
                self.page_step(vec![step], text);
                self.wiki_sync();
            }
            Do::History => {
                self.wiki_save();
                if self.wiki.history.take().is_none() {
                    self.wiki.history = Some(History::default());
                    self.ask_history(None);
                }
            }
            Do::More => {
                let cursor = self.wiki.history.as_ref().and_then(|h| h.cursor.clone());
                if cursor.is_some() {
                    self.ask_history(cursor);
                }
            }
            Do::Version(n) => {
                let Some(h) = &mut self.wiki.history else {
                    return;
                };
                h.shown = n.and_then(|n| {
                    let doc = Doc::parse(&h.list.get(n)?.md);
                    let old = h.list.get(n + 1).map(|v| Doc::parse(&v.md));
                    let mut left: HashMap<String, usize> = HashMap::new();
                    for b in old.iter().flat_map(|d| &d.blocks) {
                        *left.entry(b.source().trim().into()).or_default() += 1;
                    }
                    let mut new = HashSet::new();
                    for (n, b) in doc.blocks.iter().enumerate().filter(|_| old.is_some()) {
                        match left.get_mut(b.source().trim()) {
                            Some(n) if *n > 0 => *n -= 1,
                            _ => {
                                new.insert(n);
                            }
                        }
                    }
                    Some((n, doc, new))
                });
            }
            Do::Restore(n) => {
                let found = self.wiki.history.as_ref().and_then(|h| h.list.get(n));
                let Some(v) = found.cloned() else { return };
                self.wiki_save();
                let Some(p) = self.db.page(&self.page).cloned() else {
                    return;
                };
                let text = Text {
                    title: v.title,
                    md: v.md,
                };
                self.write_page(&p.id, None, &text, None);
                let step = Before {
                    now: p.id.clone(),
                    then: Some(p),
                    below: vec![],
                };
                let day = v.at;
                self.page_step(vec![step], format!("Version from {day} restored"));
                self.reopen();
            }
            Do::Again => {
                let Some(mut k) = self.kept().cloned() else {
                    return;
                };
                if self.needs_proof() {
                    if self.disputed() {
                        return;
                    }
                    self.wiki_save();
                    let k = self.kept().cloned().unwrap_or(k);
                    let text = |t: &Text| json!({"title": t.title, "markdown": t.md});
                    let rev = self.db.page(&self.wiki.page).and_then(|p| p.remote.clone());
                    let mut input = text(&k.mine);
                    input["base"] = text(&k.base);
                    return self.send("page.save", rev, input);
                }
                k.why = None;
                self.wiki.kept.insert(k.page.clone(), k);
                self.wiki.unsaved = true;
                self.wiki_save();
            }
            Do::Settle(n, pick) => {
                self.wiki.ed.settle(n, pick);
                self.wiki_settled();
            }
            Do::SettleTitle(pick) => {
                if let Some(t) = self.wiki.their_title.take()
                    && pick == Pick::Theirs
                {
                    self.wiki.title = TextEdit::new(t);
                }
                self.wiki_settled();
            }
            Do::Tick(id) => {
                self.wiki.ed.toggle(id);
                self.wiki_dirty();
            }
            Do::Write(id) => {
                self.wiki.ed.place(Caret::at(id, usize::MAX));
                self.wiki.want = Some(field_key(id.into()));
            }
            Do::Pick(id) => self.wiki.ed.pick(id, id),
            Do::Source(id, on) => {
                if on {
                    self.wiki.source.insert(id);
                } else {
                    self.wiki.source.remove(&id);
                }
            }
            Do::BlockMenu(id) => self.block_menu(id),
            Do::Turn(kind) => {
                let Some(r) = self.wiki.ed.range() else {
                    return;
                };
                let ids: Vec<u64> = self.wiki.ed.doc.blocks[r].iter().map(|b| b.id).collect();
                for id in ids {
                    if self.wiki.ed.block(id).is_some_and(|b| b.is_prose()) {
                        self.wiki.ed.turn(id, kind.clone());
                    }
                }
                self.wiki_changed();
            }
            Do::Language(id) => {
                const LANGUAGES: &[&str] = &[
                    "",
                    "bash",
                    "css",
                    "diff",
                    "go",
                    "html",
                    "javascript",
                    "json",
                    "kotlin",
                    "mermaid",
                    "python",
                    "rust",
                    "sql",
                    "swift",
                    "toml",
                    "typescript",
                    "yaml",
                ];
                let now = match self.wiki.ed.block(id).map(|b| &b.kind) {
                    Some(Kind::Code(l)) => l.clone(),
                    _ => return,
                };
                let item = |l: &str| MenuItem {
                    glyph: Glyph::None,
                    text: if l.is_empty() { "Plain text" } else { l }.into(),
                    on: l == now,
                    act: Act::Wiki(Do::SetLanguage(id, l.into())),
                };
                let mut items: Vec<MenuItem> = LANGUAGES.iter().map(|l| item(l)).collect();
                if !LANGUAGES.contains(&&*now) {
                    items.insert(1, item(&now));
                }
                self.ov = Some(Overlay::Menu(Menu {
                    title: "Language".into(),
                    sel: items.iter().position(|i| i.on).unwrap_or(0),
                    items,
                    anchor: format!("lang-{id}"),
                    back: None,
                }));
            }
            Do::SetLanguage(id, l) => {
                self.wiki.ed.set_language(id, &l);
                self.wiki_changed();
            }
            Do::Duplicate => {
                self.wiki.ed.duplicate();
                self.wiki_changed();
            }
            Do::Delete => {
                self.wiki.ed.remove();
                self.wiki_changed();
            }
            Do::Row(spot, add) => {
                self.wiki.ed.table_row(spot, add);
                self.wiki_changed();
            }
            Do::Column(spot, add) => {
                self.wiki.ed.table_column(spot, add);
                self.wiki_changed();
            }
            Do::Pop(n) => self.wiki_choose(n),
            Do::End => {
                let last = self.wiki.ed.doc.blocks.last().cloned();
                if let Some(b) = last {
                    if b.kind == Kind::Text {
                        self.wiki.ed.place(Caret::at(b.id, usize::MAX));
                    } else {
                        let top = self.wiki.ed.doc.blocks.iter().rfind(|x| x.depth == 0);
                        let id = top.map_or(b.id, |x| x.id);
                        self.wiki.ed.write_below(id);
                    }
                }
                self.wiki_changed();
            }
        }
    }
    fn wiki_settled(&mut self) {
        if !self.disputed()
            && let Some(now) = self.wiki.seen.take()
        {
            // Both versions were seen and the choice is what stands here now.
            self.wiki.base = now;
        }
        self.wiki_dirty();
    }
    fn block_menu(&mut self, id: u64) {
        let picked = self
            .wiki
            .ed
            .range()
            .filter(|_| self.wiki.ed.picked.is_some());
        let at = self.wiki.ed.index(id);
        if !picked.zip(at).is_some_and(|(r, n)| r.contains(&n)) {
            self.wiki.ed.pick(id, id);
        }
        let Some(b) = self.wiki.ed.block(id) else {
            return;
        };
        let mut items = vec![];
        if b.is_prose() {
            for (kind, name) in [
                (Kind::Text, "Text"),
                (Kind::Heading(1), "Heading 1"),
                (Kind::Heading(2), "Heading 2"),
                (Kind::Heading(3), "Heading 3"),
                (Kind::Bullet, "Bulleted list"),
                (Kind::Number, "Numbered list"),
                (Kind::Check(false), "To-do list"),
                (Kind::Quote, "Quote"),
                (Kind::Code(String::new()), "Code"),
            ] {
                items.push(MenuItem {
                    glyph: Glyph::None,
                    text: name.into(),
                    on: kind == b.kind,
                    act: Act::Wiki(Do::Turn(kind)),
                });
            }
        }
        for (text, act) in [("Duplicate", Do::Duplicate), ("Delete", Do::Delete)] {
            items.push(MenuItem {
                glyph: Glyph::None,
                text: text.into(),
                on: false,
                act: Act::Wiki(act),
            });
        }
        self.ov = Some(Overlay::Menu(Menu {
            title: String::new(),
            sel: items.iter().position(|i| i.on).unwrap_or(0),
            items,
            anchor: format!("handle-{id}"),
            back: None,
        }));
    }

    fn ask_history(&mut self, cursor: Option<String>) {
        let page = self.db.page(&self.page);
        let Some(page) = page.and_then(|p| p.remote.as_ref()).map(|r| r.id.clone()) else {
            return;
        };
        if let Some(h) = &mut self.wiki.history {
            (h.waiting, h.problem) = (true, None);
        }
        if let Some(live) = &mut self.live {
            live.page(PageCmd::History { page, cursor });
        }
    }
    pub(super) fn wiki_history(&mut self, page: &str, found: Result<Value, String>) {
        let open = self.db.page(&self.page).and_then(|p| p.remote.as_ref());
        if open.is_none_or(|r| r.id != page) {
            return;
        }
        let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let who = |id: &Value| {
            let p = self.db.who.iter().find(|w| {
                let r = w.remote.as_ref().map(|r| r.id.as_str());
                r == id.as_str()
            });
            p.map_or_else(|| "Someone".into(), |w| w.name.clone())
        };
        let list: Vec<Version> = found
            .as_ref()
            .ok()
            .and_then(|v| v["items"].as_array())
            .into_iter()
            .flatten()
            .map(|v| Version {
                rev: s(&v["rev"]),
                title: s(&v["title"]),
                md: s(&v["markdown"]),
                who: who(&v["author"]),
                at: sync::ago(v["at"].as_str().unwrap_or_default()),
                what: String::new(),
            })
            .collect();
        let Some(h) = &mut self.wiki.history else {
            return;
        };
        h.waiting = false;
        match found {
            Ok(v) => {
                let last = h.list.last().and_then(|v| v.rev.parse::<u64>().ok());
                h.list.extend(list.into_iter().filter(|v| {
                    let rev = v.rev.parse::<u64>().ok();
                    last.is_none() || rev < last
                }));
                h.cursor = v["cursor"].as_str().map(Into::into);
                for n in 0..h.list.len() {
                    let what = match h.list.get(n + 1) {
                        Some(old) => changes(old, &h.list[n]),
                        None if h.cursor.is_none() => "Page created".into(),
                        None => String::new(),
                    };
                    h.list[n].what = what;
                }
            }
            Err(e) => h.problem = Some(e),
        }
    }

    // ── The editor ─────────────────────────────────────────────────────────

    /// After every change: focus where the caret is, save in a moment.
    fn wiki_changed(&mut self) {
        self.wiki.want = self.wiki.ed.focus.map(field_key);
        self.wiki_dirty();
    }
    /// The end of every action. Focus the field that asked for it and arm the timers.
    pub(super) fn wiki_done(&mut self, tx: &mut Tx) {
        if let Some(k) = self.wiki.want.take() {
            if let Some(s) = self.wiki.ed.focus.filter(|_| k != TITLE) {
                tx.scroll_into_view(row_key(s.block));
            }
            self.wiki.asked = Some((k.clone(), tx.clock() + 0.2));
            tx.focus_when_shown(k, false);
        }
        self.arm(tx);
    }
    /// Take the caret out of the text.
    fn leave(&mut self, tx: &mut Tx) {
        (self.wiki.want, self.wiki.asked) = (None, None);
        tx.blur();
    }
    pub fn wiki_typed(&mut self, spot: Spot, tx: &mut Tx) {
        let turned = self.wiki.ed.typed(spot);
        self.wiki_popup(spot);
        self.wiki_dirty();
        if turned {
            self.wiki.popup = None;
            self.wiki_changed();
        }
        self.wiki_done(tx);
    }
    pub fn wiki_titled(&mut self, tx: &mut Tx) {
        self.wiki_dirty();
        self.arm(tx);
    }
    pub fn wiki_focused(&mut self, spot: Spot, on: bool, tx: &mut Tx) {
        let again = self.wiki.asked.take_if(|_| !on);
        if let Some((k, _)) = again.filter(|a| a.1 > tx.clock()) {
            if k == field_key(spot) {
                self.wiki.ed.pause();
                return tx.focus_when_shown(k, false);
            }
            tx.focus_when_shown(k, false);
        }
        if on {
            self.wiki.ed.focus = Some(spot);
            self.wiki.ed.picked = None;
        } else {
            self.wiki.ed.pause();
            if self.wiki.ed.focus == Some(spot) {
                self.wiki.ed.focus = None;
            }
            self.wiki.ed.fields.remove(&spot);
            if self.wiki.popup.as_ref().is_some_and(|p| p.spot == spot) {
                self.wiki.popup = None;
            }
        }
    }
    /// The caret moved without typing.
    pub fn wiki_moved(&mut self, spot: Spot) {
        let at = self.wiki.ed.fields.get(&spot).map(|f| f.focus);
        let away = |p: &Popup| p.spot != spot || at.is_none_or(|at| at <= p.from);
        if self.wiki.popup.as_ref().is_some_and(away) {
            self.wiki.popup = None;
        }
    }
    /// True when the press is a link and not a place for the caret.
    pub fn wiki_press(&mut self, spot: Spot, p: &InputPress, tx: &mut Tx) -> bool {
        self.wiki.asked = None;
        self.wiki.press = Some(spot.block);
        self.wiki.ed.picked = None;
        let Some(at) = p
            .glyph_offset()
            .filter(|_| p.clicks() == 1 && !p.mods().shift)
        else {
            return false;
        };
        let Some(text) = self.wiki.ed.text(spot) else {
            return false;
        };
        let code = self
            .wiki
            .ed
            .block(spot.block)
            .is_some_and(|b| !b.is_prose());
        if code && spot.cell.is_none() {
            return false;
        }
        let hit = inline::marks(&text).into_iter().find(|m| {
            use inline::Style::{Issue, Link, Page};
            m.all.contains(&at) && matches!(m.style, Link(_) | Page(_) | Issue(_))
        });
        // Whoever already writes in the link wants the caret.
        let caret = self
            .wiki
            .ed
            .caret()
            .filter(|c| c.spot == spot)
            .map(|c| c.focus);
        let Some(m) = hit.filter(|m| !caret.is_some_and(|c| m.all.start < c && c < m.all.end))
        else {
            return false;
        };
        self.pointer = true;
        match m.style {
            inline::Style::Page(p) if self.db.page(&p).is_some() => {
                self.run(Act::OpenPage(p), tx);
            }
            inline::Style::Issue(i) if self.db.issue(&i).is_some() => self.run(Act::Open(i), tx),
            inline::Style::Link(u) if u.starts_with("http") || u.starts_with("mailto:") => {
                self.run(Act::OpenUrl(u), tx);
            }
            _ => return false,
        }
        true
    }
    /// The mouse went on into another block with its button down.
    pub fn wiki_dragged(&mut self, block: u64, held: bool, tx: &mut Tx) {
        if !held {
            self.wiki.press = None;
        } else if let Some(from) = self.wiki.press
            && (from != block || self.wiki.ed.picked.is_some())
            && self.wiki.ed.picked != Some((from, block))
        {
            self.wiki.ed.pick(from, block);
            self.leave(tx);
        }
    }
    pub fn wiki_drop(&mut self, tx: &mut Tx) {
        if let Some(gap) = self.wiki.gap.take()
            && self.wiki.ed.move_to(gap)
        {
            self.wiki_dirty();
        }
        self.wiki_done(tx);
    }
    pub fn wiki_grab(&mut self, block: u64) {
        let picked = self.wiki.ed.picked.and_then(|_| self.wiki.ed.range());
        let at = self.wiki.ed.index(block);
        if !picked.zip(at).is_some_and(|(r, n)| r.contains(&n)) {
            self.wiki.ed.pick(block, block);
        }
    }

    // ── Clipboard ──────────────────────────────────────────────────────────

    pub fn wiki_paste(&mut self, c: &ClipboardContent, tx: &mut Tx) -> bool {
        let focused = self.wiki.ed.focus;
        let code = focused
            .and_then(|s| self.wiki.ed.block(s.block))
            .is_some_and(|b| b.kind.is_verbatim() && b.kind != Kind::Table);
        if focused.is_none() && self.wiki.ed.picked.is_none() {
            return false;
        }
        let md = match c.html().filter(|_| !code) {
            Some(html) => document::paste::markdown(html, c.text()),
            None => c.text().replace("\r\n", "\n"),
        };
        if md.is_empty() {
            return false;
        }
        // An address on top of words makes them a link.
        if let Some(s) = focused.filter(|_| !code)
            && let Some(f) = self.wiki.ed.fields.get_mut(&s)
            && f.anchor != f.focus
            && (md.starts_with("https://") || md.starts_with("http://"))
            && !md.contains(char::is_whitespace)
        {
            let link = format!("[{}]({md})", f.selected());
            f.insert(&link);
            self.wiki.ed.typed(s);
        } else {
            self.wiki.ed.paste(&md);
        }
        self.wiki.popup = None;
        self.wiki_changed();
        self.wiki_done(tx);
        true
    }
    fn wiki_copy(&mut self, cut: bool, tx: &mut Tx) {
        let md = self.wiki.ed.copy();
        let html = document::paste::html(&md);
        tx.copy_rich(ClipboardContent::new(md).with_html(html));
        if cut {
            self.wiki.ed.remove();
            self.wiki_changed();
        }
    }

    // ── The menu at the caret ──────────────────────────────────────────────

    fn wiki_popup(&mut self, spot: Spot) {
        let w = &mut self.wiki;
        let prose = w.ed.block(spot.block).is_some_and(|b| b.is_prose()) || spot.cell.is_some();
        let Some(f) = w.ed.fields.get(&spot).filter(|_| prose) else {
            w.popup = None;
            return;
        };
        let before = &f.text[..f.focus.min(f.text.len())];
        if let Some(p) = &mut w.popup {
            let mark = match p.kind {
                Pop::Block => "/",
                Pop::Link => "[[",
            };
            let rest = before.get(p.from..).and_then(|r| r.strip_prefix(mark));
            p.sel = 0;
            if rest.is_none_or(|r| r.contains(['\n', ']']) || r.starts_with(' ')) {
                w.popup = None;
            }
        }
        if w.popup.is_none() {
            let kind = if before.ends_with("[[") {
                Some((Pop::Link, 2))
            } else {
                let start = before.strip_suffix('/');
                start
                    .filter(|b| {
                        spot.cell.is_none() && (b.is_empty() || b.ends_with(char::is_whitespace))
                    })
                    .map(|_| (Pop::Block, 1))
            };
            if let Some((kind, len)) = kind {
                w.popup = Some(Popup {
                    kind,
                    spot,
                    from: before.len() - len,
                    sel: 0,
                });
            }
        }
        if self.wiki.popup.is_some() && self.wiki_choices().is_empty() {
            self.wiki.popup = None;
        }
    }
    fn popup_query(&self) -> Option<&str> {
        let p = self.wiki.popup.as_ref()?;
        let f = self.wiki.ed.fields.get(&p.spot)?;
        let len = if p.kind == Pop::Link { 2 } else { 1 };
        f.text.get(p.from + len..f.focus)
    }
    /// What the menu offers for what was typed so far: a name, a hint and the choice.
    pub fn wiki_choices(&self) -> Vec<(String, String, Choice)> {
        let (Some(p), Some(q)) = (&self.wiki.popup, self.popup_query()) else {
            return vec![];
        };
        let query = q.trim().to_lowercase();
        if p.kind == Pop::Block {
            let kind = |k| Choice::Block(Some(k));
            let all = [
                ("Text", "", "paragraph absatz", kind(Kind::Text)),
                (
                    "Heading 1",
                    "#",
                    "title h1 überschrift",
                    kind(Kind::Heading(1)),
                ),
                (
                    "Heading 2",
                    "##",
                    "title h2 überschrift",
                    kind(Kind::Heading(2)),
                ),
                (
                    "Heading 3",
                    "###",
                    "title h3 überschrift",
                    kind(Kind::Heading(3)),
                ),
                ("Bulleted list", "-", "ul punkte liste", kind(Kind::Bullet)),
                (
                    "Numbered list",
                    "1.",
                    "ol nummern liste",
                    kind(Kind::Number),
                ),
                (
                    "To-do list",
                    "[]",
                    "check task aufgabe",
                    kind(Kind::Check(false)),
                ),
                ("Quote", ">", "zitat", kind(Kind::Quote)),
                ("Code", "```", "", kind(Kind::Code(String::new()))),
                ("Table", "", "tabelle", kind(Kind::Table)),
                ("Divider", "---", "line linie trenner", kind(Kind::Rule)),
                (
                    "Diagram",
                    "",
                    "mermaid flow chart",
                    kind(Kind::Code("mermaid".into())),
                ),
                ("Image", "", "picture bild", Choice::Image),
                ("Link to a page", "[[", "issue seite", Choice::LinkPage),
            ];
            return all
                .into_iter()
                .filter(|(name, _, more, _)| {
                    let name = name.to_lowercase();
                    name.contains(&query) || more.split(' ').any(|w| w.starts_with(&query))
                })
                .map(|(n, h, _, c)| (n.into(), h.into(), c))
                .collect();
        }
        let mut out = vec![];
        let score = |name: &str| {
            let name = name.to_lowercase();
            match name.find(&query) {
                Some(0) => Some(0),
                Some(_) => Some(1),
                None => None,
            }
        };
        let mut pages: Vec<(u8, &Page)> = self
            .db
            .pages
            .iter()
            .filter(|p| p.id != self.wiki.page)
            .filter_map(|p| {
                Some((
                    score(&p.name)
                        .min(score(&p.id))
                        .or(score(&p.name))
                        .or(score(&p.id))?,
                    p,
                ))
            })
            .collect();
        pages.sort_by_key(|x| x.0);
        out.extend(pages.into_iter().take(6).map(|(_, p)| {
            let above = p.parent.as_ref().and_then(|q| self.db.page(q));
            let above = above.map(|q| q.name.clone()).unwrap_or_default();
            (p.name.clone(), above, Choice::Page(p.id.clone()))
        }));
        if !query.is_empty() {
            let mut issues: Vec<(u8, &Issue)> = self
                .db
                .issues
                .iter()
                .filter(|i| !i.draft)
                .filter_map(|i| {
                    let short = i.id.trim_start_matches("Z-") == query;
                    let s = if short {
                        Some(0)
                    } else {
                        score(&i.id).or(score(&i.title))
                    };
                    Some((s?, i))
                })
                .collect();
            issues.sort_by_key(|x| x.0);
            out.extend(
                issues
                    .into_iter()
                    .take(5)
                    .map(|(_, i)| (i.title.clone(), i.id.clone(), Choice::Issue(i.id.clone()))),
            );
            let exact = |x: &(String, String, Choice)| x.0.to_lowercase() == query;
            if !out.iter().any(exact) {
                let name = q.trim().to_string();
                out.push((
                    format!("New page “{name}”"),
                    String::new(),
                    Choice::Create(name),
                ));
            }
        }
        out
    }
    fn wiki_choose(&mut self, n: usize) {
        let choice = self.wiki_choices().into_iter().nth(n);
        let (Some((_, _, choice)), Some(p)) = (choice, self.wiki.popup.take()) else {
            return;
        };
        let spot = p.spot;
        let put = match &choice {
            Choice::Page(id) => format!("[[{id}]]"),
            Choice::Issue(id) => format!("[[{id}]]"),
            Choice::Create(name) => format!("[[{}]]", self.new_page(None, name)),
            Choice::Image => "![](https://)".into(),
            Choice::LinkPage => "[[".into(),
            Choice::Block(_) => String::new(),
        };
        self.wiki.ed.pause();
        let Some(f) = self.wiki.ed.field(spot) else {
            return;
        };
        let to = f.focus;
        let closed = p.kind == Pop::Link && f.text[to..].starts_with("]]");
        let to = if closed { to + 2 } else { to };
        f.text.replace_range(p.from..to, &put);
        let at = p.from + put.len() - usize::from(choice == Choice::Image);
        f.set_caret(at);
        self.wiki.ed.typed(spot);
        self.wiki.ed.pause();
        match choice {
            Choice::LinkPage => self.wiki_popup(spot),
            Choice::Block(Some(k)) => {
                let prose = !k.is_verbatim() && k != Kind::Rule;
                let empty = self
                    .wiki
                    .ed
                    .block(spot.block)
                    .is_some_and(|b| b.text.is_empty());
                if prose || empty && matches!(k, Kind::Code(_)) {
                    self.wiki.ed.turn(spot.block, k);
                } else {
                    self.wiki.ed.add(spot.block, fresh(k));
                }
            }
            _ => {}
        }
        self.wiki_changed();
    }

    // ── Keys ───────────────────────────────────────────────────────────────

    /// Keys on the wiki screen, before anything else sees them. True when the key is used up.
    pub fn wiki_key(&mut self, e: &KeyEvent, tx: &mut Tx) -> bool {
        let typing = tx.text_focused();
        let title = typing && tx.focused() == Some(TITLE);
        let spot = self.wiki.ed.focus.filter(|_| typing && !title);
        let used = if title {
            self.title_key(e)
        } else if let Some(spot) = spot {
            self.popup_key(e) || self.edit_key(spot, e, tx)
        } else if !typing && tx.focused().is_none() {
            self.pick_key(e, tx)
        } else {
            false
        };
        if used {
            tx.instant();
            self.wiki_done(tx);
        }
        used
    }
    fn title_key(&mut self, e: &KeyEvent) -> bool {
        match e.key {
            Key::Enter | Key::Down => {
                let first = self.wiki.ed.doc.blocks[0].clone();
                if e.key == Key::Enter && !(first.kind == Kind::Text && first.text.is_empty()) {
                    self.wiki.ed.place(Caret::at(first.id, 0));
                    self.wiki.ed.enter();
                    let top = self.wiki.ed.doc.blocks[0].id;
                    self.wiki.ed.turn(top, Kind::Text);
                    self.wiki.ed.place(Caret::at(top, 0));
                    self.wiki_changed();
                } else {
                    self.go_to(0, false);
                }
                true
            }
            _ => false,
        }
    }
    /// Put the caret into block `n`, at its start or end. A block without text is picked instead.
    fn go_to(&mut self, n: usize, end: bool) {
        let Some(b) = self.wiki.ed.doc.blocks.get(n).cloned() else {
            return;
        };
        let still = b.kind == Kind::Rule
            || b.is_mermaid() && !self.wiki.source.contains(&b.id)
            || inline::image(&b.text).is_some();
        if still {
            self.wiki.ed.pick(b.id, b.id);
            return;
        }
        let mut c = Caret::at(b.id, if end { usize::MAX } else { 0 });
        if b.kind == Kind::Table {
            let rows = b.cells();
            let last = (
                rows.len().max(1) - 1,
                rows.first().map_or(1, Vec::len).max(1) - 1,
            );
            c.spot.cell = Some(if end { last } else { (0, 0) });
        }
        self.wiki.ed.place(c);
        self.wiki.want = Some(field_key(c.spot));
    }
    fn popup_key(&mut self, e: &KeyEvent) -> bool {
        let n = self.wiki_choices().len();
        let Some(p) = self.wiki.popup.as_mut().filter(|_| n > 0) else {
            return false;
        };
        match e.key {
            Key::Down => p.sel = (p.sel + 1) % n,
            Key::Up => p.sel = (p.sel + n - 1) % n,
            Key::Enter | Key::Tab => {
                let sel = p.sel;
                self.wiki_choose(sel);
            }
            Key::Escape => self.wiki.popup = None,
            _ => return false,
        }
        true
    }
    fn wiki_undo(&mut self, redo: bool) -> bool {
        self.wiki.popup = None;
        let done = if redo {
            self.wiki.ed.redo()
        } else {
            self.wiki.ed.undo()
        };
        if done {
            self.wiki_changed();
        }
        done
    }
    /// Put marks around the selected words, or take them away.
    fn wrap(&mut self, spot: Spot, mark: &str) {
        let Some(f) = self.wiki.ed.field(spot) else {
            return;
        };
        let (a, b) = (f.anchor.min(f.focus), f.anchor.max(f.focus));
        let on = f.text[..a].ends_with(mark) && f.text[b..].starts_with(mark);
        let len = mark.len();
        if on {
            f.text.replace_range(b..b + len, "");
            f.text.replace_range(a - len..a, "");
            f.set_selection(a - len, b - len);
        } else {
            f.text.insert_str(b, mark);
            f.text.insert_str(a, mark);
            f.set_selection(a + len, b + len);
        }
        self.wiki.ed.pause();
        self.wiki.ed.typed(spot);
        self.wiki.ed.pause();
        self.wiki_changed();
    }
    fn edit_key(&mut self, spot: Spot, e: &KeyEvent, tx: &mut Tx) -> bool {
        let m = e.mods;
        let plain = !m.cmd && !m.ctrl && !m.alt;
        let Some(n) = self.wiki.ed.index(spot.block) else {
            return false;
        };
        let b = self.wiki.ed.doc.blocks[n].clone();
        let (at, sel, len) = self.wiki.ed.fields.get(&spot).map_or((0, false, 0), |f| {
            (f.focus, f.anchor != f.focus, f.text.len())
        });
        if e.is_command('z') || e.is_command('y') {
            // Never the field's own history: it knows nothing about blocks.
            self.wiki_undo(m.shift || e.is_command('y'));
            return true;
        }
        if b.is_prose() || spot.cell.is_some() {
            for (key, mark) in [('b', "**"), ('i', "*"), ('e', "`")] {
                if e.is_command(key) && !m.shift {
                    self.wrap(spot, mark);
                    return true;
                }
            }
        }
        if e.is_command('d') {
            self.wiki.ed.duplicate();
            self.wiki_dirty();
            self.leave(tx);
            return true;
        }
        if e.is_command('a')
            && self.wiki.ed.fields.get(&spot).is_none_or(|f| {
                f.text.is_empty() || (f.anchor.min(f.focus), f.anchor.max(f.focus)) == (0, len)
            })
        {
            self.pick_all();
            self.leave(tx);
            return true;
        }
        let key = field_key(spot);
        let edge = |top| tx.input_at_visual_edge(&key, top) == Some(true);
        match &e.key {
            Key::Enter if (m.cmd || m.ctrl) && matches!(b.kind, Kind::Check(_)) => {
                self.wiki.ed.toggle(b.id);
                self.wiki_changed();
            }
            Key::Enter if m.cmd || m.ctrl => {
                self.wiki.ed.write_below(b.id);
                self.wiki_changed();
            }
            Key::Enter if plain && m.shift => {
                // A break inside a paragraph has to be said in Markdown.
                if !(b.kind == Kind::Text || b.kind.is_item()) {
                    return b.kind != Kind::Quote && !b.kind.is_verbatim();
                }
                if let Some(f) = self.wiki.ed.field(spot) {
                    f.insert("\\\n");
                }
                self.wiki.ed.typed(spot);
                self.wiki_changed();
            }
            Key::Enter if plain => {
                if !self.wiki.ed.enter() {
                    return false;
                }
                self.wiki_changed();
            }
            Key::Backspace | Key::Delete if plain && !sel => {
                let used = if e.key == Key::Backspace {
                    self.wiki.ed.backspace()
                } else {
                    self.wiki.ed.delete()
                };
                if !used {
                    return false;
                }
                self.wiki_changed();
                if self.wiki.ed.focus.is_none() {
                    self.leave(tx);
                }
            }
            Key::Tab if plain => {
                if spot.cell.is_some() {
                    self.wiki.ed.cell_step(!m.shift);
                } else if b.kind.is_verbatim() {
                    if !m.shift
                        && let Some(f) = self.wiki.ed.field(spot)
                    {
                        f.insert("  ");
                        self.wiki.ed.typed(spot);
                    }
                } else if !self.wiki.ed.nest(!m.shift) {
                    return true;
                }
                self.wiki_changed();
            }
            Key::Up | Key::Down if m.shift && (m.cmd || m.ctrl) || m.alt && !m.shift => {
                let up = e.key == Key::Up;
                self.wiki.ed.pick(b.id, b.id);
                self.shift_picked(up);
                self.wiki.ed.place(Caret {
                    spot,
                    anchor: at,
                    focus: at,
                });
                self.wiki_changed();
            }
            Key::Up | Key::Down if plain && m.shift => {
                let up = e.key == Key::Up;
                if !edge(up) || up && at > 0 || !up && at < len {
                    return false;
                }
                let next = if up { n.checked_sub(1) } else { Some(n + 1) };
                let next = next.and_then(|n| self.wiki.ed.doc.blocks.get(n));
                let next = next.map_or(b.id, |x| x.id);
                self.wiki.ed.pick(b.id, next);
                self.leave(tx);
            }
            Key::Up | Key::Down if plain => {
                let up = e.key == Key::Up;
                if !edge(up) {
                    return false;
                }
                if let Some((r, c)) = spot.cell {
                    let rows = b.cells().len();
                    let to = if up { r.checked_sub(1) } else { Some(r + 1) };
                    if let Some(r) = to.filter(|r| *r < rows) {
                        let cell = Some((r, c));
                        let mut c = Caret::at(b.id, at);
                        c.spot.cell = cell;
                        self.wiki.ed.place(c);
                        self.wiki.want = Some(field_key(c.spot));
                        return true;
                    }
                }
                let x = tx.input_caret(&key).map(|r| r[0]);
                if up && n == 0 {
                    self.wiki.want = Some(TITLE.into());
                    return true;
                }
                let to = if up { n - 1 } else { n + 1 };
                if to >= self.wiki.ed.doc.blocks.len() {
                    if b.kind.is_verbatim() {
                        self.wiki.ed.write_below(b.id);
                        self.wiki_changed();
                    }
                    return b.kind.is_verbatim();
                }
                self.go_to(to, up);
                if self.wiki.ed.picked.is_some() {
                    self.leave(tx);
                } else if let (Some(x), Some(s)) =
                    (x, self.wiki.ed.focus.filter(|s| s.cell.is_none()))
                {
                    // Stay in the same column.
                    let find = move |s: &mut State, at: Option<usize>, _: &mut Tx| {
                        if let Some(at) = at
                            && let Some(f) =
                                s.wiki.ed.focus.and_then(|x| s.wiki.ed.fields.get_mut(&x))
                        {
                            f.set_caret(at);
                        }
                    };
                    tx.text_offset_on_edge_line(field_key(s), !up, x, find);
                }
            }
            Key::Left | Key::Right if plain && !m.shift && !sel => {
                let left = e.key == Key::Left;
                if spot.cell.is_some() || at != if left { 0 } else { len } {
                    return false;
                }
                let to = if left { n.checked_sub(1) } else { Some(n + 1) };
                let Some(to) = to.filter(|n| *n < self.wiki.ed.doc.blocks.len()) else {
                    return false;
                };
                self.go_to(to, left);
                if self.wiki.ed.picked.is_some() {
                    self.leave(tx);
                }
            }
            Key::Escape => {
                self.wiki.ed.pick(b.id, b.id);
                self.leave(tx);
            }
            _ => return false,
        }
        true
    }
    fn pick_all(&mut self) {
        let b = &self.wiki.ed.doc.blocks;
        let (a, z) = (b[0].id, b[b.len() - 1].id);
        self.wiki.ed.pick(a, z);
    }
    /// Move the picked blocks past their neighbour.
    fn shift_picked(&mut self, up: bool) {
        let Some(r) = self.wiki.ed.range() else {
            return;
        };
        let blocks = &self.wiki.ed.doc.blocks;
        let gap = if up {
            // In front of the block above, with everything nested in between.
            let depth = blocks[r.start].depth;
            blocks[..r.start].iter().rposition(|b| b.depth <= depth)
        } else {
            blocks[r.end..].first().map(|b| {
                let deep = |x: &&document::Block| x.depth > b.depth;
                r.end + 1 + blocks[r.end + 1..].iter().take_while(deep).count()
            })
        };
        if let Some(gap) = gap
            && self.wiki.ed.move_to(gap)
        {
            self.wiki_dirty();
        }
    }
    /// Keys while whole blocks are picked, or nothing at all.
    fn pick_key(&mut self, e: &KeyEvent, tx: &mut Tx) -> bool {
        let m = e.mods;
        if e.is_command('z') || e.is_command('y') {
            return self.wiki_undo(m.shift || e.is_command('y'));
        }
        let Some((from, to)) = self.wiki.ed.picked else {
            // The last edit of this page comes first, then whatever else was done.
            let z = matches!(&e.key, Key::Text(t) if t == "z" || t == "Z");
            return z
                && !m.cmd
                && !m.ctrl
                && !m.alt
                && self.wiki.ed.can_undo()
                && self.wiki_undo(m.shift);
        };
        let (Some(a), Some(z)) = (self.wiki.ed.index(from), self.wiki.ed.index(to)) else {
            return false;
        };
        let last = self.wiki.ed.doc.blocks.len() - 1;
        for (key, cut) in [('c', false), ('x', true)] {
            if e.is_command(key) {
                self.wiki_copy(cut, tx);
                return true;
            }
        }
        if e.is_command('v') {
            // Arrives as a paste.
            return false;
        }
        if e.is_command('a') {
            self.pick_all();
            return true;
        }
        if e.is_command('d') {
            self.wiki.ed.duplicate();
            self.wiki_dirty();
            return true;
        }
        match &e.key {
            Key::Escape => self.wiki.ed.picked = None,
            Key::Up | Key::Down if m.cmd || m.ctrl || m.alt => self.shift_picked(e.key == Key::Up),
            Key::Up | Key::Down => {
                let n = if e.key == Key::Up {
                    z.saturating_sub(1)
                } else {
                    (z + 1).min(last)
                };
                let id = self.wiki.ed.doc.blocks[n].id;
                let from = if m.shift { from } else { id };
                self.wiki.ed.pick(from, id);
                tx.scroll_into_view(row_key(id));
            }
            Key::Enter => {
                let b = self.wiki.ed.doc.blocks[a.min(z)].clone();
                if b.is_mermaid() {
                    self.wiki.source.insert(b.id);
                }
                if b.kind == Kind::Rule {
                    self.wiki.ed.write_below(b.id);
                    self.wiki_changed();
                } else {
                    let mut c = Caret::at(b.id, usize::MAX);
                    c.spot.cell = (b.kind == Kind::Table).then_some((0, 0));
                    self.wiki.ed.place(c);
                    self.wiki.want = Some(field_key(c.spot));
                }
            }
            Key::Backspace | Key::Delete => {
                self.wiki.ed.remove();
                self.wiki_changed();
            }
            Key::Tab => {
                if self.wiki.ed.nest(!m.shift) {
                    self.wiki.ed.pick(from, to);
                    self.wiki.ed.focus = None;
                    self.wiki_dirty();
                }
            }
            // Letters are not meant for the rest of the app while blocks are picked.
            Key::Text(_) if !m.cmd && !m.ctrl && !m.alt => {}
            _ => return false,
        }
        true
    }
}
