//! The open wiki page: what keys and clicks do to it, when it is saved, and what happens when
//! somebody else saved it first. The rules for blocks are in [`crate::document`].
use super::caret::Place;
use super::*;
use crate::document::edit::{Caret, Editor, Pick, Source, Spot, fresh};
use crate::document::{self, Doc, Kind, inline};
use crate::sync::{Kept, PageCmd, Text, united};
use rune::{ClipboardContent, InputPress, Key, KeyEvent};

const GONE: &str = "This page is no longer there";
/// Seconds after the last letter until a page is saved.
const PAUSE: f64 = 0.8;
pub const TITLE: &str = "wiki-title";
const PROVE: &str = "An agent has to say what supports it";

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
    /// Show, copy, save elsewhere or drop own words whose page is gone, by the key of that page.
    Lost(String),
    CopyLost(String),
    /// Archive this page although somebody changed it, by its key.
    ArchiveAnyway(String),
    /// Leave it where it is.
    KeepPage(String),
    SaveLost(String),
    DropLost(String),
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

/// What was done to a page as a whole. Taking it back is a new edit of what is there by then, and only
/// of what this changed: whatever else somebody did to the page since stays.
#[derive(Clone, Debug, PartialEq)]
pub enum Did {
    Made(String),
    /// From one address to another. The pages below went along.
    Moved {
        page: String,
        from: String,
        to: String,
    },
    /// The page, and the keys of those that stood right below it.
    Archived(Box<Page>, Vec<String>),
    Restored {
        page: String,
        before: Text,
        after: Text,
    },
    /// Own words that were on the list of what is not saved.
    Dropped(Kept),
}

#[derive(Default)]
pub struct Wiki {
    /// The page in the editor, by its key: names and addresses may go to another page.
    pub page: String,
    /// Counts the pages opened.
    pub opened: u64,
    pub ed: Editor,
    pub title: TextEdit,
    /// What the server or its queue has of our text, or what a kept edit started from.
    base: Text,
    /// What the page of the others looked like when it was last merged into a disputed edit. `base` then
    /// only lacks what is disputed.
    seen: Option<Text>,
    /// Another title somebody gave the page while we did.
    pub their_title: Option<String>,
    unsaved: bool,
    /// What was typed after the worker had ended, by page. Only this window has it.
    pub(super) stranded: BTreeMap<String, Text>,
    /// Edits the server did not take, by page.
    pub kept: HashMap<String, Kept>,
    /// Kept edits nobody was told about yet, because the pages are not here yet.
    untold: Vec<String>,
    /// Pages that were to be archived when somebody else changed them, and what the person saw.
    changed: HashMap<String, Text>,
    /// The page whose kept edit is on screen because the page itself is gone.
    pub lost: Option<String>,
    /// Pages written in before, with their undo, for as long as the app runs.
    asleep: HashMap<String, Box<Wiki>>,
    /// For the clipboard, once this action is done.
    clip: Option<String>,
    /// Key of the kept edit that the next save stands for.
    pub(super) replaces: Option<String>,
    /// The kept edit a new page is made from.
    from: Option<Kept>,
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
    /// The field that lost the focus right after it was asked for, and gets it back.
    back: Option<String>,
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

/// The address in the name of a page. Two pages can have the same one, and then one of them has a mark
/// behind it on this machine, which no address contains.
fn address(id: &str) -> &str {
    id.split('~').next().unwrap_or(id)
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
        // After a restart the proof can be asked for while another page is open.
        if let Some(w) = self.editor_of(id).filter(|w| w.seen.is_none()) {
            w.base = k.mine;
        }
        Some(k.key)
    }
    /// The page has an edit that is not sent.
    pub(super) fn has_kept(&self, page: &str) -> bool {
        self.kept.contains_key(page)
    }
    /// Evidence that waits with the text of the page.
    pub(super) fn proof_for(&self, page: &str) -> Option<&[String; 2]> {
        self.kept.get(page)?.proof.as_ref()
    }
    /// What this window has of a page, on screen or put aside.
    fn editor_of(&mut self, page: &str) -> Option<&mut Self> {
        if self.page == page {
            return Some(self);
        }
        self.asleep.get_mut(page).map(|w| &mut **w)
    }
    fn text(&self) -> Text {
        let title = self.title.text.trim();
        Text {
            title: if title.is_empty() { "Untitled" } else { title }.into(),
            md: self.ed.doc.markdown(),
        }
    }
    /// The kept edit has words this editor is without. They stand in it from here on, or the next letter
    /// typed would take their place. True when something came in.
    fn take_up(&mut self, k: &Kept) -> bool {
        let now = self.text();
        let base = if self.seen.is_some() {
            &k.base
        } else {
            &self.base
        };
        let all = united(base, &now, k);
        if all == now {
            return false;
        }
        if all.md != now.md {
            self.ed.merge(&now.md, &all.md);
        }
        if all.title != now.title {
            caret::put(&mut self.title, &all.title);
        }
        // What was disputed is asked again as soon as the page of the others comes.
        (self.seen, self.their_title) = (None, None);
        true
    }
}

impl State {
    /// Bring the editor in line with the page on screen and with what others saved.
    pub(super) fn wiki_sync(&mut self) {
        if let Some(p) = self.db.page(&self.page) {
            let w = &self.wiki;
            let known = w.seen.as_ref().unwrap_or(&w.base);
            let same = w.page == p.key();
            if !same || known.title != p.name || known.md != p.md {
                let now = Text {
                    title: p.name.clone(),
                    md: p.md.clone(),
                };
                if !same {
                    let key = p.key().to_string();
                    self.wake(key, &now);
                }
                let w = &self.wiki;
                if *w.seen.as_ref().unwrap_or(&w.base) != now {
                    self.wiki_merge(&now);
                }
            }
        }
        // Text that is written from here on is newer than everything done until now.
        self.wiki.ed.stamp = self.undo.len();
    }
    /// Put the open page aside with its undo and take another one, `now` as the others have it.
    fn wake(&mut self, key: String, now: &Text) {
        self.wiki_save();
        let mut old = std::mem::take(&mut self.wiki);
        let kept = std::mem::take(&mut old.kept);
        let mut asleep = std::mem::take(&mut old.asleep);
        let (opened, replaces, clip) = (old.opened + 1, old.replaces.take(), old.clip.take());
        let untold = std::mem::take(&mut old.untold);
        let stranded = std::mem::take(&mut old.stranded);
        let changed = std::mem::take(&mut old.changed);
        if !old.page.is_empty() && (old.ed.has_steps() || old.seen.is_some()) {
            old.ed.rest();
            let old = Wiki {
                page: old.page,
                ed: old.ed,
                title: old.title,
                base: old.base,
                seen: old.seen,
                their_title: old.their_title,
                source: old.source,
                ..Wiki::default()
            };
            asleep.insert(old.page.clone(), Box::new(old));
        }
        let new = asleep.remove(&key).map_or_else(
            || {
                let k = kept.get(&key);
                let (base, text) = k.map_or((now, now), |k| (&k.base, &k.mine));
                Wiki {
                    ed: Editor::numbered(&text.md, opened),
                    title: TextEdit::new(text.title.clone()),
                    base: base.clone(),
                    ..Wiki::default()
                }
            },
            |w| *w,
        );
        self.wiki = Wiki {
            page: key,
            opened,
            kept,
            asleep,
            replaces,
            clip,
            stranded,
            untold,
            changed,
            ..new
        };
    }
    /// The text of a page was replaced as a whole. Its history has one more version now.
    fn renew_history(&mut self) {
        if self.wiki.history.is_some() {
            self.wiki.history = Some(History::default());
            self.ask_history(None);
        }
    }
    /// A new version of the workspace is about to replace this one. A page may have another address
    /// in it, or be gone.
    pub(super) fn follow_page(&mut self, new: &Db) {
        let shown = self.db.page(&self.page).map(|p| p.key().to_string());
        if let Some(p) = shown.and_then(|k| new.page_by(&k)) {
            self.page.clone_from(&p.id);
        }
        if self.wiki.unsaved && new.page_by(&self.wiki.page).is_none() {
            // Somebody took the page away while we wrote in it. Another page at its address is not it.
            self.wiki.unsaved = false;
            self.keep_lost();
        }
    }
    /// What was written has no page any more. It stays on the list of what is not saved.
    fn keep_lost(&mut self) {
        let mine = self.wiki_text();
        let old = self.wiki.kept.get(&self.wiki.page);
        if mine == self.wiki.base && old.is_none() {
            return;
        }
        let k = Kept {
            key: old.map_or_else(|| uuid::Uuid::new_v4().to_string(), |k| k.key.clone()),
            page: self.wiki.page.clone(),
            base: self.wiki.base.clone(),
            mine,
            why: Some(GONE.into()),
            proof: old.and_then(|k| k.proof.clone()),
            saving: false,
        };
        self.keep(k.clone());
        self.wiki_kept(k);
    }
    /// Undoing something else leaves the text of pages alone. They have their own undo.
    pub(super) fn keep_pages(&mut self, mut pages: Vec<Arc<Page>>) {
        for p in &mut pages {
            if let Some(old) = self.db.page(&p.id).filter(|old| old.facts != p.facts) {
                Arc::make_mut(p).facts.clone_from(&old.facts);
            }
        }
        self.db.pages = pages;
    }
    fn keep(&mut self, k: Kept) {
        if let Some(live) = &mut self.live {
            live.page(PageCmd::Keep(k));
        }
    }
    /// Somebody threw the evidence away. The text of the page stays.
    pub(super) fn drop_proof(&mut self, page: &str) {
        if let Some(k) = self.wiki.kept.get_mut(page)
            && k.proof.take().is_some()
        {
            let k = k.clone();
            self.keep(k);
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
        self.wiki.kept.get(&self.wiki.page)
    }
    /// Everything on this machine that no page has yet and that waits for a decision. The one place
    /// where people find their own words again, whatever happened to the page.
    pub fn not_saved(&self) -> Vec<&Kept> {
        let mut list: Vec<&Kept> = self.wiki.kept.values().collect();
        list.sort_by(|a, b| (&a.mine.title, &a.page).cmp(&(&b.mine.title, &b.page)));
        list
    }
    /// The kept edit on screen whose page is gone.
    pub fn lost(&self) -> Option<&Kept> {
        let key = self.wiki.lost.as_ref()?;
        self.wiki
            .kept
            .get(key)
            .filter(|_| self.db.page_by(key).is_none())
    }
    /// Somebody else's version arrived.
    fn wiki_merge(&mut self, now: &Text) {
        // The page as I have it is my own save that came back. Not when it waits for a choice.
        let open = self.disputed() || self.kept().is_some();
        let own = !open && self.wiki.ed.doc.markdown() == now.md;
        let w = &mut self.wiki;
        let title = w.title.text.trim().to_string();
        let base = if own { &now.md } else { &w.base.md };
        w.ed.merge(base, &now.md);
        w.their_title = None;
        match document::field(&w.base.title, &title, &now.title) {
            Some(t) if t == title => {}
            Some(t) => caret::put(&mut w.title, &t),
            None => w.their_title = Some(now.title.clone()),
        }
        w.popup = None;
        self.rebase_page(now.clone());
        if self.disputed() || self.wiki_text() != *now || self.kept().is_some() {
            self.wiki_dirty();
        }
    }
    /// What we write is an edit of `now` from here on, except where both sides are still disputed.
    fn rebase_page(&mut self, now: Text) {
        let open = self.disputed();
        let w = &mut self.wiki;
        if !open {
            (w.base, w.seen) = (now, None);
            return;
        }
        w.base.md = w.ed.base();
        if w.their_title.is_none() {
            w.base.title.clone_from(&now.title);
        }
        w.seen = Some(now);
    }

    // ── Saving ─────────────────────────────────────────────────────────────

    fn wiki_text(&self) -> Text {
        self.wiki.text()
    }
    fn wiki_dirty(&mut self) {
        self.wiki.unsaved = true;
        self.pending.retain(|x| x.1 != Timer::SavePage);
        self.timers.retain(|x| x.1 != Timer::SavePage);
        self.after(PAUSE, Timer::SavePage);
    }
    /// Whether the page has letters the queue does not have yet.
    pub fn wiki_unsaved(&self) -> bool {
        self.wiki.unsaved || self.wiki.stranded.contains_key(&self.wiki.page)
    }
    /// Hand the open page over to the queue. Safe to call at any time. [`State::keep_text`] asks for
    /// it too, and then waits for the disk.
    pub fn wiki_save(&mut self) {
        if !std::mem::take(&mut self.wiki.unsaved) {
            return;
        }
        let text = self.wiki_text();
        let mut kept = self.kept().cloned();
        if text == self.wiki.base && kept.is_none() {
            return;
        }
        if self.gone() {
            let page = self.wiki.page.clone();
            self.wiki.stranded.insert(page, text.clone());
        }
        let Some(p) = self.db.page_by(&self.wiki.page).cloned() else {
            return self.keep_lost();
        };
        let new = || uuid::Uuid::new_v4().to_string();
        let proof = kept.as_ref().and_then(|k| k.proof.clone());
        let kept_now = |key, why| Kept {
            key,
            page: p.key().to_string(),
            base: self.wiki.base.clone(),
            mine: text.clone(),
            why,
            proof: proof.clone(),
            saving: false,
        };
        // Once nothing is disputed any more, an agent still has to say what supports it.
        let settled = |k: &Kept| k.why.is_none() && !self.disputed();
        let asks = kept
            .as_ref()
            .is_none_or(|k| settled(k) && text != self.wiki.base);
        if asks && self.needs_proof() {
            // Nobody is asked for evidence in the middle of a word. The edit waits on this disk.
            let key = kept.map_or_else(new, |k| k.key);
            kept = Some(kept_now(key, Some(PROVE.into())));
        }
        if self.disputed() || kept.as_ref().is_some_and(|k| k.why.is_some()) {
            // It waits for a decision. Remember the letters and send nothing.
            let (key, why) = kept.map_or_else(|| (new(), None), |k| (k.key, k.why));
            let k = kept_now(key, why);
            self.wiki.kept.insert(k.page.clone(), k.clone());
            return self.keep(k);
        }
        if let Some(k) = kept {
            self.wiki.kept.remove(&k.page);
            if text == self.wiki.base {
                self.settle_kept(&k);
                if k.proof.is_some() {
                    let text = format!("Your evidence for {} is discarded", k.mine.title);
                    self.page_step(Did::Dropped(k), text);
                }
                return;
            }
            // The disk lets go of it in the moment it has the new save.
            self.wiki.replaces = Some(k.key);
        }
        // A new page takes its address from its first title.
        let leaf = p.id.rsplit('/').next().unwrap_or(&p.id);
        let rename = (leaf.starts_with("untitled") && text.title != "Untitled").then(|| {
            let parent = p.id.rsplit_once('/').map(|x| x.0.to_string());
            self.free_slug(parent.as_deref(), &text.title)
        });
        let base = std::mem::replace(&mut self.wiki.base, text.clone());
        self.write_page(&p.id, Some(&base), &text, rename.as_deref());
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
        let mut input = json!({"title": text.title, "markdown": text.md, "slug": address(&to),
            "base": {"title": base.title, "markdown": base.md, "slug": address(page)}});
        if let Some(i) = self.db.page(page).and_then(|p| p.remote.as_ref())
            && i.rev == "0"
        {
            input["purpose"] = json!("knowledge");
            input["scope"] = json!("workspace");
        }
        if let Some(k) = self.wiki.from.take() {
            input["from"] = json!({"page": k.page, "key": k.key});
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
        for p in self.db.pages.iter_mut().map(Arc::make_mut) {
            for x in p.back.iter_mut().chain(&mut p.parent) {
                if x == from {
                    *x = to.into();
                }
            }
        }
        if let Some(p) = self.db.page_mut(from) {
            p.id = to.into();
        }
        if self.page == from {
            self.page = to.into();
        }
        if self.db.page(to).is_some_and(|p| p.remote.is_none()) {
            // In the demo the address is all a page has.
            for page in self
                .undo
                .iter_mut()
                .flat_map(|u| &mut u.3)
                .filter_map(|d| match d {
                    Did::Made(p) | Did::Moved { page: p, .. } | Did::Restored { page: p, .. } => {
                        Some(p)
                    }
                    _ => None,
                })
            {
                if page == from {
                    *page = to.into();
                }
            }
            if let Some(mut w) = self.wiki.asleep.remove(from) {
                w.page = to.into();
                self.wiki.asleep.insert(to.into(), w);
            }
            if self.wiki.page == from {
                self.wiki.page = to.into();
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
        let parent = parent.map(address);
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

    fn settle_kept(&mut self, k: &Kept) {
        if let Some(live) = &mut self.live {
            let (page, key) = (k.page.clone(), k.key.clone());
            live.page(PageCmd::Settle { page, key });
        }
    }
    /// The disk has nothing of this page any more that waits for a person.
    pub(super) fn wiki_done_with(&mut self, page: &str) {
        self.wiki.kept.remove(page);
        self.wiki.lost.take_if(|p| p == page);
    }
    /// The page was to be archived, but not like this. It is back, and somebody has to say.
    pub(super) fn wiki_changed_page(&mut self, page: String, seen: Text) {
        self.undo
            .retain(|step| !matches!(&*step.3, [Did::Archived(p, _)] if p.key() == page));
        let text = format!("{} is not archived. Somebody changed it", seen.title);
        self.wiki.changed.insert(page.clone(), seen);
        self.say(text, ToastAct::Lost(page));
    }
    /// What the person saw when they wanted to archive the open page, which is another one now.
    pub fn changed_page(&self) -> Option<&Text> {
        self.wiki.changed.get(self.db.page(&self.page)?.key())
    }
    pub(super) fn wiki_kept(&mut self, mut k: Kept) {
        // The key is another one as soon as the disk knows more than we do.
        let own = self.wiki.kept.get(&k.page).filter(|own| own.key == k.key);
        let own = own.map(|own| {
            (k.base, k.mine) = (own.base.clone(), own.mine.clone());
            k.proof.clone_from(&own.proof);
        });
        let slug = self.db.page_by(&k.page).map(|p| p.id.clone());
        if let Some(p) = slug.as_ref().and_then(|p| self.db.page_mut(p)) {
            // The server never had our text, and what it has comes with the next pull.
            (p.name, p.md) = (k.base.title.clone(), k.base.md.clone());
        }
        let (mut came, mut more) = (false, false);
        if let Some(w) = self.wiki.editor_of(&k.page) {
            came = own.is_none() && w.take_up(&k);
            more = came && w.text() != k.mine;
            if w.seen.is_none() {
                // Everything since that base is ours again. What comes next is merged against it.
                w.base = k.base.clone();
            }
        }
        if came && let Some(live) = &mut self.live {
            live.refresh();
        }
        if more && self.wiki.page == k.page {
            self.wiki_dirty();
        }
        let page = k.page.clone();
        if self.wiki.kept.insert(page.clone(), k).is_some() {
            return;
        }
        if self.db.pages.is_empty() {
            // After a start the edits come first. Whether the page is still there is not known yet.
            self.wiki.untold.push(page);
        } else {
            self.tell_kept(&page);
        }
    }
    /// The pages are here now.
    pub(super) fn wiki_told(&mut self) {
        for page in std::mem::take(&mut self.wiki.untold) {
            self.tell_kept(&page);
        }
    }
    fn tell_kept(&mut self, page: &str) {
        let Some(k) = self.wiki.kept.get(page) else {
            return;
        };
        let open = self.wiki.page == page;
        let slug = self.db.page_by(page).map(|p| p.id.clone());
        let title = k.mine.title.clone();
        let text = match (&k.why, &slug) {
            (Some(w), _) => format!("{title} is not saved. {w}"),
            (None, None) => format!("{title} is not saved. {GONE}"),
            (None, _) => format!("Someone else changed {title} too"),
        };
        if !(open && slug.is_some() && self.screen == Screen::Wiki) {
            let act = slug.map_or(ToastAct::Lost(page.into()), ToastAct::Page);
            self.say(text, act);
        }
    }

    // ── The page as a whole ────────────────────────────────────────────────

    fn page_step(&mut self, did: Did, text: String) {
        if !self.awaiting_proof.is_empty() {
            return;
        }
        self.undo.push((None, None, vec![], vec![did]));
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.guard = None;
        self.say(text, ToastAct::Undo);
    }
    /// Take back what was done to whole pages. Says what came of it.
    pub(super) fn undo_pages(&mut self, list: Vec<Did>) -> String {
        self.wiki_save();
        let mut said = "Undone".to_string();
        for did in list.into_iter().rev() {
            if let Err(why) = self.undo_page(did) {
                said = why;
            }
        }
        self.repair();
        said
    }
    fn undo_page(&mut self, did: Did) -> Result<(), String> {
        let find = |s: &Self, key: &str| {
            let p = s.db.page_by(key).cloned();
            p.ok_or_else(|| format!("Nothing to undo. {GONE}"))
        };
        match did {
            Did::Made(key) => {
                let p = find(self, &key)?;
                let below = self
                    .db
                    .pages
                    .iter()
                    .any(|q| q.parent.as_ref() == Some(&p.id));
                if below || p.name != "Untitled" || !p.md.trim().is_empty() {
                    return Err(format!("{} is in use now and stays", p.name));
                }
                self.drop_page(&p.id);
            }
            Did::Moved { page, from, to } => {
                let p = find(self, &page)?;
                if p.id != to {
                    return Err(format!("{} was moved again and stays", p.name));
                }
                if self.db.page(&from).is_some() {
                    return Err(format!(
                        "{} stays. Another page is at its old place",
                        p.name
                    ));
                }
                self.relocate(&to, &from);
            }
            Did::Archived(p, below) => {
                if self.db.page_by(p.key()).is_some() {
                    return Err(format!("{} is back already", p.name));
                }
                self.unarchive(*p, &below);
            }
            Did::Restored {
                page,
                before,
                after,
            } => {
                let p = find(self, &page)?;
                let (title, md) = (p.name == after.title, p.md == after.md);
                let text = Text {
                    title: if title { before.title } else { p.name.clone() },
                    md: if md { before.md } else { p.md.clone() },
                };
                if (&text.title, &text.md) != (&p.name, &p.md) {
                    self.write_page(&p.id, None, &text, None);
                    self.wiki_sync();
                    self.renew_history();
                }
                if !md {
                    return Err(format!(
                        "{} changed since. Its history has every version",
                        p.name
                    ));
                }
            }
            Did::Dropped(k) => {
                self.keep(k.clone());
                if self.db.page_by(&k.page).is_some() {
                    self.wiki_kept(k);
                } else {
                    self.wiki.lost = Some(k.page.clone());
                    self.wiki.kept.insert(k.page.clone(), k);
                }
            }
        }
        Ok(())
    }
    /// Bring an archived page back. Its text is whatever it was when it went away.
    fn unarchive(&mut self, mut p: Page, below: &[String]) {
        let old = p.id.clone();
        if self.db.page(&p.id).is_some() {
            let (parent, leaf) = match address(&p.id).rsplit_once('/') {
                Some((parent, leaf)) => (Some(parent), leaf),
                None => (None, address(&p.id)),
            };
            p.id = self.free_slug(parent, leaf);
        }
        p.parent.take_if(|x| self.db.page(x).is_none());
        let id = p.id.clone();
        let base = json!({"title": p.name, "markdown": p.md, "slug": address(&old)});
        let mut input = base.clone();
        (input["slug"], input["base"]) = (json!(address(&id)), base);
        input["archived"] = json!(false);
        let remote = p.remote.clone();
        self.db.pages.push(p.into());
        self.sort_pages();
        for q in &mut self.db.pages {
            if below.iter().any(|k| k == q.key()) && q.parent.is_none() {
                Arc::make_mut(q).parent = Some(id.clone());
            }
        }
        if let Some(live) = &mut self.live
            && let Some(r) = remote
        {
            (input["id"], input["expected"]) = (json!(r.id), json!(r.rev));
            live.send("page.save", r.rev, input);
        }
        self.page = id;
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
        for q in self.db.pages.iter_mut().map(Arc::make_mut) {
            q.back.retain(|b| b != page);
            q.parent.take_if(|x| x == page);
        }
        let slug = address(&p.id);
        let input = json!({"title": p.name, "markdown": p.md, "slug": slug, "archived": true,
            "base": {"title": p.name, "markdown": p.md, "slug": slug}});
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
        let (name, key) = (p.name.clone(), p.key().to_string());
        let leaf = address(page).rsplit('/').next().unwrap_or(page).to_string();
        let mut to = parent.map_or(leaf.clone(), |q| format!("{}/{leaf}", address(q)));
        if self.db.page(&to).is_some() {
            to = self.free_slug(parent, &leaf);
        }
        self.relocate(page, &to);
        // The demo has no key but the address.
        let page_key = self.db.page(&to).map_or(key, |p| p.key().to_string());
        let above = parent.and_then(|q| self.db.page(q)).map(|q| &q.name);
        let text = match above {
            Some(q) => format!("{name} is now below {q}"),
            None => format!("{name} is now at the top"),
        };
        let did = Did::Moved {
            page: page_key,
            from: page.into(),
            to,
        };
        self.page_step(did, text);
    }
    /// Give a page another address, and everything below it one to match.
    fn relocate(&mut self, page: &str, to: &str) {
        let below = format!("{page}/");
        let list: Vec<Arc<Page>> = self
            .db
            .pages
            .iter()
            .filter(|p| p.id == page || p.id.starts_with(&below))
            .cloned()
            .collect();
        for p in list {
            let new = format!("{to}{}", &p.id[page.len()..]);
            let text = Text {
                title: p.name.clone(),
                md: p.md.clone(),
            };
            self.write_page(&p.id, None, &text, Some(&new));
        }
        self.sort_pages();
    }
    fn new_page(&mut self, parent: Option<&str>, title: &str, md: String) -> String {
        let slug = self.free_slug(parent, if title.is_empty() { "untitled" } else { title });
        let title = if title.is_empty() { "Untitled" } else { title };
        let remote = self.live.is_some().then(|| Remote {
            id: uuid::Uuid::new_v4().to_string(),
            rev: "0".into(),
        });
        self.db.pages.push(Arc::new(Page {
            id: slug.clone(),
            name: title.into(),
            parent: parent.map(Into::into),
            editor: "you, now".into(),
            md: md.clone(),
            facts: vec![],
            back: vec![],
            remote,
        }));
        self.sort_pages();
        let text = Text {
            title: title.into(),
            md,
        };
        // Nothing of it stood anywhere before.
        let empty = text.title == "Untitled" && text.md.is_empty();
        let base = (!empty).then(Text::default);
        self.write_page(&slug, base.as_ref(), &text, None);
        slug
    }

    pub(super) fn wiki_do(&mut self, act: Do) {
        match act {
            Do::New(parent) => {
                self.wiki_save();
                let slug = self.new_page(parent.as_deref(), "", String::new());
                let key = self.db.page(&slug).map(|p| p.key().to_string());
                self.page_step(Did::Made(key.unwrap_or_default()), "Page created".into());
                // Not a whole action of its own: the page may just have asked for evidence.
                self.act(Act::OpenPage(slug));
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
                let title = p.name.clone();
                self.menu(About::Nothing, &title, &format!("page-{page}"), items);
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
                let below = self.db.pages.iter();
                let below = below.filter(|q| q.parent.as_ref() == Some(&page));
                let below = below.map(|q| q.key().to_string()).collect();
                let text = format!("{} archived", p.name);
                self.drop_page(&page);
                self.page_step(Did::Archived(Box::new(p), below), text);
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
                let did = Did::Restored {
                    page: p.key().to_string(),
                    before: Text {
                        title: p.name,
                        md: p.md,
                    },
                    after: text,
                };
                let day = v.at;
                self.page_step(did, format!("Version from {day} restored"));
                self.wiki_sync();
                self.renew_history();
            }
            Do::Lost(key) => {
                if let Some(p) = self.db.page_by(&key) {
                    return self.apply(Act::OpenPage(p.id.clone()));
                }
                self.apply(Act::Go(Screen::Wiki));
                self.wiki.lost = Some(key);
            }
            Do::CopyLost(key) => {
                let k = self.wiki.kept.get(&key);
                self.wiki.clip = k.map(|k| {
                    let (title, md) = (&k.mine.title, &k.mine.md);
                    if *title == k.base.title {
                        md.clone()
                    } else {
                        format!("# {title}\n\n{md}")
                    }
                });
                self.say("Your text is copied", ToastAct::None);
            }
            Do::SaveLost(key) => {
                let Some(k) = self.wiki.kept.get_mut(&key).filter(|k| !k.saving) else {
                    return;
                };
                // It is done with when the server has the new page, and not before.
                k.saving = self.live.is_some();
                let k = k.clone();
                self.wiki.from = Some(k.clone());
                let slug = self.new_page(None, &k.mine.title, k.mine.md);
                self.wiki.lost = None;
                if !k.saving {
                    self.wiki.kept.remove(&key);
                }
                self.act(Act::OpenPage(slug));
                self.say(
                    format!("{} is a new page now", k.mine.title),
                    ToastAct::None,
                );
            }
            Do::DropLost(key) => {
                let Some(k) = self.wiki.kept.remove(&key) else {
                    return;
                };
                self.wiki.lost = None;
                self.settle_kept(&k);
                let text = format!("Your text for {} is discarded", k.mine.title);
                self.page_step(Did::Dropped(k), text);
            }
            Do::ArchiveAnyway(key) => {
                self.wiki.changed.remove(&key);
                if let Some(p) = self.db.page_by(&key) {
                    self.wiki_do(Do::Archive(p.id.clone()));
                }
            }
            Do::KeepPage(key) => _ = self.wiki.changed.remove(&key),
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
                    let page = self.db.page_by(&self.wiki.page);
                    let rev = page.and_then(|p| p.remote.clone());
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
                    caret::put(&mut self.wiki.title, &t);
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
                self.menu(About::Nothing, "Language", &format!("lang-{id}"), items);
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
        // Both versions were seen, and the choice is what stands here now.
        if let Some(now) = self.wiki.seen.take() {
            self.rebase_page(now);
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
        self.menu(About::Nothing, "", &format!("handle-{id}"), items);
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
        if self.wiki.page != page {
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
        if let Some(md) = self.wiki.clip.take() {
            let html = document::paste::own_html(&md);
            tx.copy_rich(ClipboardContent::new(md).with_html(html));
        }
        if let Some(k) = self.wiki.want.take() {
            if let Some(s) = self.wiki.ed.focus.filter(|_| k != TITLE) {
                tx.scroll_into_view(row_key(s.block));
            }
            self.wiki.asked = Some((k.clone(), tx.clock() + 0.2));
            tx.focus_when_shown(k, false);
        }
        self.arm(tx);
    }
    /// The block the caret is in, or that the next letter takes the place of what is picked.
    pub(super) fn place_in_page(&self) -> Option<Place> {
        let ed = &self.wiki.ed;
        let block = ed.focus.map(Place::Block);
        let block = block.filter(|p| self.stands_in_page(p));
        block.or(ed.picked.map(|_| Place::Picked))
    }
    pub(super) fn stands_in_page(&self, place: &Place) -> bool {
        let ed = &self.wiki.ed;
        match place {
            Place::Block(s) => {
                let shown = ed.block(s.block).is_some_and(|b| !self.still(b));
                shown && ed.text(*s).is_some()
            }
            _ => ed.picked.is_some(),
        }
    }
    /// The block shows something else than its text.
    fn still(&self, b: &document::Block) -> bool {
        b.kind == Kind::Rule
            || b.is_mermaid() && !self.wiki.source.contains(&b.id)
            || inline::image(&b.text).is_some()
    }
    /// Take the caret out of the text.
    pub(super) fn leave(&mut self, tx: &mut Tx) {
        (self.wiki.want, self.wiki.asked, self.wiki.back) = (None, None, None);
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
        let back = self.wiki.back.take();
        if let Some((k, _)) = again.filter(|a| a.1 > tx.clock()) {
            self.wiki.back = Some(k.clone());
            if k == field_key(spot) {
                self.wiki.ed.pause();
                return tx.focus_when_shown(k, false);
            }
            tx.focus_when_shown(k, false);
        }
        if on {
            let here = field_key(spot);
            if back.is_some_and(|k| k != here) {
                // The person clicked into another field, and that one keeps the caret.
                tx.focus_when_shown(here, false);
            }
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
        if focused.is_none() && self.wiki.ed.picked.is_none() {
            return false;
        }
        // Only where blocks can stand does it matter what the clipboard looks like. A line of code or
        // a cell takes the words as they are.
        let blocks = focused.is_none_or(|s| {
            s.cell.is_none() && self.wiki.ed.block(s.block).is_some_and(|b| b.is_prose())
        });
        let (md, from) = match c.html().filter(|_| blocks) {
            Some(html) => match document::paste::own(html, c.text()) {
                Some(md) => (md, Source::Zack),
                None => (document::paste::markdown(html, c.text()), Source::Web),
            },
            None => (c.text().replace("\r\n", "\n"), Source::Text),
        };
        if md.is_empty() {
            return false;
        }
        // An address on top of words makes them a link.
        let verbatim = |s: Spot| {
            let b = self.wiki.ed.block(s.block);
            s.cell.is_none() && b.is_some_and(|b| b.kind.is_verbatim())
        };
        if let Some(s) = focused.filter(|s| !verbatim(*s))
            && let Some(f) = self.wiki.ed.fields.get_mut(&s)
            && f.anchor != f.focus
            && (md.starts_with("https://") || md.starts_with("http://"))
            && !md.contains(char::is_whitespace)
        {
            let link = format!("[{}]({md})", f.selected());
            f.insert(&link);
            self.wiki.ed.typed(s);
        } else {
            self.wiki.ed.paste_from(&md, from);
        }
        self.wiki.popup = None;
        self.wiki_changed();
        self.wiki_done(tx);
        true
    }
    fn wiki_copy(&mut self, cut: bool) {
        let md = if cut {
            self.wiki.ed.cut()
        } else {
            self.wiki.ed.copy()
        };
        self.wiki.clip = Some(md);
        if cut {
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
            .map(|p| &**p)
            .filter(|p| p.key() != self.wiki.page)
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
                .map(|i| &**i)
                // A link is a number, and a new issue gets its own from the server.
                .filter(|i| !i.draft && i.number() == i.id)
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
            Choice::Page(id) => format!("[[{}]]", address(id)),
            Choice::Issue(id) => format!("[[{id}]]"),
            Choice::Create(name) => format!("[[{}]]", self.new_page(None, name, String::new())),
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
                    self.go_to_block(0, false);
                }
                true
            }
            _ => false,
        }
    }
    /// Put the caret into block `n`, at its start or end. A block without text is picked instead.
    fn go_to_block(&mut self, n: usize, end: bool) {
        let Some(b) = self.wiki.ed.doc.blocks.get(n).cloned() else {
            return;
        };
        if self.still(&b) {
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
    /// Whether nothing else was done since the last change of this text that can be undone.
    fn text_is_newest(&self) -> bool {
        let at = self.wiki.ed.newest();
        at.is_some_and(|at| at >= self.undo.len()) || self.undo.is_empty()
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
                self.go_to_block(to, up);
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
                self.go_to_block(to, left);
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
            let redo = m.shift || e.is_command('y');
            if !redo && !self.text_is_newest() {
                self.apply(Act::Undo { sure: false });
                return true;
            }
            return self.wiki_undo(redo);
        }
        let Some((from, to)) = self.wiki.ed.picked else {
            if let Key::Text(t) = &e.key
                && !m.cmd
                && !m.ctrl
                && !m.alt
            {
                // The field this text went to a moment ago is not there yet.
                if let Some(s) = self.wiki.ed.focus
                    && self.wiki.asked.as_ref().is_some_and(|a| a.1 > tx.clock())
                {
                    if let Some(f) = self.wiki.ed.field(s) {
                        f.insert(t);
                    }
                    self.wiki.ed.typed(s);
                    self.wiki_changed();
                    return true;
                }
                // Whatever was done last goes first, a letter of this page or something else.
                if matches!(t.as_str(), "z" | "Z") {
                    return (m.shift || self.text_is_newest()) && self.wiki_undo(m.shift);
                }
            }
            return false;
        };
        let (Some(a), Some(z)) = (self.wiki.ed.index(from), self.wiki.ed.index(to)) else {
            return false;
        };
        let last = self.wiki.ed.doc.blocks.len() - 1;
        for (key, cut) in [('c', false), ('x', true)] {
            if e.is_command(key) {
                self.wiki_copy(cut);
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
            // Letters take the place of what is picked, as they do with picked words.
            Key::Text(t) if !m.cmd && !m.ctrl && !m.alt => {
                self.wiki.ed.replace(t);
                self.wiki_changed();
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "payments";
    fn opened(title: &str, md: &str) -> (State, Text) {
        let mut s = State::mock();
        let p = s.db.page_mut(PAGE).unwrap();
        (p.name, p.md) = (title.into(), md.into());
        s.apply(Act::OpenPage(PAGE.into()));
        let now = s.wiki_text();
        assert_eq!((&*now.title, &*now.md), (title, md));
        (s, now)
    }
    fn refused(s: &State, base: &Text, title: &str, md: &str) -> Kept {
        Kept {
            key: "refused".into(),
            page: s.wiki.page.clone(),
            base: base.clone(),
            mine: Text {
                title: title.into(),
                md: md.into(),
            },
            why: Some("Z-999 was not found".into()),
            proof: None,
            saving: false,
        }
    }
    fn write(s: &mut State, words: &str) {
        let id = s.wiki.ed.doc.blocks[0].id;
        let field = s.wiki.ed.field(id.into()).unwrap();
        field.set_caret(field.text.len());
        field.insert(words);
        s.wiki.ed.typed(id.into());
        assert!(s.wiki_text().md.contains(words));
        s.wiki_dirty();
    }

    /// While a proof is on its way the page stands there as the others have it. When the server refuses
    /// the proof the words come back into the editor, and the next letter goes behind them.
    #[test]
    fn a_letter_after_a_refused_proof_takes_nothing_away() {
        for (title, md) in [
            ("Invoices", "One\n\nTwo"),
            ("Pay", "One more\n\nTwo"),
            ("Pay", "One\n\nTwo\n\nThree"),
            ("Pay", "One"),
            // A line that was there already, once more.
            ("Pay", "One\n\nTwo\n\nTwo"),
        ] {
            let (mut s, base) = opened("Pay", "One\n\nTwo");
            let k = refused(&s, &base, title, md);
            s.wiki_kept(k.clone());
            assert_eq!(s.wiki_text(), k.mine);
            write(&mut s, "!");
            s.wiki_save();
            let mine = &s.kept().unwrap().mine;
            let first = md.lines().next().unwrap();
            let all = md.replacen(first, &format!("{first}!"), 1);
            assert_eq!((&*mine.title, &*mine.md), (title, &*all));
            assert_eq!(s.kept().unwrap().base, base);
        }
    }
    /// The same when somebody wrote on before the answer came.
    #[test]
    fn a_refused_proof_joins_what_was_written_meanwhile() {
        for md in ["One more\n\nTwo", "One\n\nTwo\n\nThree"] {
            let (mut s, base) = opened("Pay", "One\n\nTwo");
            write(&mut s, " typed");
            let k = refused(&s, &base, "Pay", md);
            s.wiki_kept(k);
            s.wiki_save();
            let mine = &s.kept().unwrap().mine.md;
            let new = if md.contains("more") { "more" } else { "Three" };
            assert!(mine.contains("typed") && mine.contains(new), "{mine}");
            assert_eq!(*mine, s.wiki_text().md);
        }
    }
    /// How often a line stands there counts.
    #[test]
    fn a_doubled_line_of_a_refused_edit_stays_two_lines() {
        let one = "Top\n\nMiddle\n\n- 1 box";
        let two = "Top\n\nMiddle\n\n- 1 box\n- 1 box";
        for (typed, all) in [
            (None, two.to_string()),
            (Some(" typed"), two.replacen("Top", "Top typed", 1)),
        ] {
            let (mut s, base) = opened("Pay", one);
            if let Some(words) = typed {
                write(&mut s, words);
            }
            let k = refused(&s, &base, "Pay", two);
            s.wiki_kept(k);
            assert_eq!(s.wiki_text().md, all);
            write(&mut s, "!");
            s.wiki_save();
            let first = all.lines().next().unwrap();
            let all = all.replacen(first, &format!("{first}!"), 1);
            assert_eq!(s.kept().unwrap().mine.md, all);
        }
    }
    /// A window that went on from its own words keeps them as they are, also with those of somebody else
    /// between them.
    #[test]
    fn a_refused_save_changes_nothing_in_an_editor_that_has_it() {
        for (from, now) in [
            ("Mine", "Mine"),
            ("Mine", "Mine and more"),
            ("Mine\n\nTheirs", "Mine\n\nTheirs\n\nMore"),
        ] {
            let (mut s, _) = opened("Pay", now);
            s.wiki.base.md = from.into();
            let base = Text {
                title: "Pay".into(),
                md: "One".into(),
            };
            let k = refused(&s, &base, "Pay", "Mine");
            s.wiki_kept(k);
            assert_eq!(s.wiki_text().md, now);
            assert_eq!(s.wiki.base, base);
        }
    }
    /// A proof that waited over a restart is sent while another page is open.
    #[test]
    fn a_proof_for_another_page_leaves_the_open_one_alone() {
        let (mut s, base) = opened("Pay", "One");
        for asleep in [false, true] {
            let page = "another".to_string();
            let mut k = refused(&s, &base, "Other", "Words");
            k.page.clone_from(&page);
            let input = json!({"id": page, "title": "Other", "markdown": "Words"});
            s.wiki.kept.insert(page.clone(), k.clone());
            if asleep {
                s.wiki.asleep.insert(page.clone(), Box::default());
            }
            assert_eq!(s.wiki.sent(&input), Some("refused".into()));
            assert_eq!(s.wiki.base, base);
            let other = s.wiki.asleep.get(&page).map(|w| w.base.clone());
            assert_eq!(other, asleep.then_some(k.mine));
        }
    }
}
