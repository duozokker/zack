//! Keys: the team's key store, as the web's page shows it (`KeysPage`, `KeySheet`,
//! `AddKeys`, `Reveal`). One group per collection, a row per key; a key opens its sheet
//! (value, who may use it, live grants, earlier values, move and delete), a collection its own
//! (purpose, access, always ask); adding takes a name and a masked value or a pasted
//! `.env` block whose values are never drawn.
//!
//! A value appears only where a person asks for it: Show fetches it once (recorded on
//! the server) into a secure field that hides again after 30 seconds, when the window loses
//! focus, the sheet closes or the screen changes; Copy sends it straight to a clipboard
//! copy that clears itself. Typed values live in secure fields (no undo, copy or accessibility
//! text, wiped on drop) and move into a [`Secret`] for the one write that sends them.
use super::*;
use crate::i18n::messages;
use crate::{
    Submitted,
    api::{
        Edit, InboxItem, Loaded, Outcome, Page, Result,
        keys::{self, Bundle, Grant, KeysData, KeysEdit, KeysPage, Overview, Subject, Version, Who, list_names},
    },
    requests::{Field, Secret},
};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// Workspaces with more than a handful of collections show each collection as one collapsed row.
const COLLAPSE_THRESHOLD: usize = 5;

/// How long a shown value stays on screen.
const SHOWN: f64 = 30.0;
/// How long a copied value stays on the clipboard.
const CLIPBOARD: Duration = Duration::from_secs(60);
const KEYS_WAKE: rune::WakeKey = rune::WakeKey::new(41);
/// Said under every field that takes a value, as on the web.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Open {
    Key { bundle: String, name: String },
    Bundle(String),
}

/// A value on screen for the person who asked, in a secure field that keeps it out of
/// accessibility text, undo and copies, and wipes it when dropped.
pub struct Shown {
    pub bundle: String,
    pub name: String,
    pub text: TextEdit,
    pub until: f64,
}

/// Where new keys go.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Target {
    #[default]
    Personal,
    Bundle(String),
    New,
}

/// A pasted `.env` block: names to show, values kept as secrets for the save.
pub struct Block {
    pub entries: Vec<(String, Secret)>,
    pub invalid: Vec<String>,
    pub empty: Vec<String>,
    /// Existing names whose value should be replaced.
    pub replace: Vec<String>,
}

#[derive(Default)]
pub struct AddForm {
    pub name: TextEdit,
    pub value: TextEdit,
    pub target: Target,
    pub fresh: TextEdit,
    pub fresh_purpose: TextEdit,
    pub block: Option<Block>,
    id: crate::DraftId,
    save: Option<AddSave>,
    pub error: Option<String>,
}

struct AddSave {
    bundle: String,
    single: Option<String>,
    remaining: std::collections::VecDeque<(String, KeysEdit)>,
    done: Vec<String>,
}

impl AddForm {
    fn has_draft(&self) -> bool {
        self.block.is_some() || self.save.is_some()
            || [&self.name, &self.value, &self.fresh, &self.fresh_purpose]
                .iter().any(|field| !field.text.is_empty())
    }
}

#[derive(Default)]
pub struct Keys {
    pub overview: Option<Result<Overview>>,
    pub open: Option<Open>,
    extending: Option<String>,
    pub search: TextEdit,
    /// Collections expanded manually in compact mode (when not searching).
    pub expanded: HashSet<String>,
    /// Collections collapsed manually during the current search.
    pub search_closed: HashSet<String>,
    pub versions: HashMap<(String, String), Result<Vec<Version>>>,
    pub add: Option<AddForm>,
    /// "Neuer Wert" on a key's sheet.
    pub new_value: TextEdit,
    pub purpose: TextEdit,
    purpose_baseline: String,
    purpose_draft: crate::DraftId,
    pub shown: Option<Shown>,
    /// The delete confirmation on a key's sheet.
    pub erase: bool,
    /// The "Zugriff geben" choices are open.
    pub giving: bool,
    pub error: Option<String>,
    copy: Option<rune::SecretCopy>,
    copied: Option<f64>,
}

impl Keys {
    fn overview(&self) -> Option<&Overview> {
        self.overview.as_ref().and_then(|o| o.as_ref().ok())
    }

    fn bundle(&self, name: &str) -> Option<&Bundle> {
        self.overview()?.bundles.iter().find(|b| b.name == name)
    }

    fn collection_frozen(&self, bundle: &Bundle) -> bool {
        self.add.as_ref().and_then(|form| form.save.as_ref()).is_some_and(|save|
            save.bundle == bundle.name || (save.bundle == "personal" && bundle.personal))
    }

    fn personal(&self) -> Option<&Bundle> {
        self.overview()?.bundles.iter().find(|b| b.mine && b.personal)
    }
}

/// What a finished key write does next.
#[derive(Clone, Debug)]
pub enum Action {
    Write,
    Purpose(crate::DraftId, String, String),
    Reveal { bundle: String, name: String, copy: bool },
    /// One step of the frozen save for this draft.
    Add(crate::DraftId),
    Erased,
    Moved { name: String, to: String },
}

fn secure() -> TextEdit {
    TextEdit::default().secure()
}

/// "du" for me, otherwise the name.
fn person_name(who: &Who, me: &str) -> String {
    if who.id == me {
        messages::desktop_keys_you().into()
    } else if who.name.is_empty() {
        format!("@{}", who.handle)
    } else {
        who.name.clone()
    }
}

/// "@scout (dein Agent)", "@scout (Agent von Mara)" or a person asking for themselves.
fn grantee(grant: &Grant, me: &str) -> String {
    if grant.to.kind != "agent" {
        return person_name(&grant.to, me);
    }
    let owner = if grant.person.id == me { messages::desktop_keys_own_agent().to_string() } else { messages::desktop_keys_agent_of(&grant.person.name) };
    format!("@{} ({owner})", grant.to.handle)
}

fn role_words(role: &str) -> String {
    match role {
        "member" => messages::desktop_keys_all_members().into(),
        "owner" => messages::desktop_keys_workspace_owner().into(),
        other => other.into(),
    }
}

/// Who may use a collection's keys, the responsible person first.
fn access_words(bundle: &Bundle, me: &str) -> Vec<String> {
    let mut words = vec![if bundle.owner.id == me { messages::desktop_keys_you().to_string() } else { bundle.owner.name.clone() }];
    words.extend(bundle.access.people.iter().filter(|p| p.id != bundle.owner.id).map(|p| person_name(p, me)));
    words.extend(bundle.access.roles.iter().map(|r| role_words(r)));
    words.extend(bundle.access.groups.iter().map(|g| messages::desktop_keys_group_named(g)));
    let mut seen = Vec::new();
    words.retain(|w| if seen.contains(w) { false } else { seen.push(w.clone()); true });
    words
}

fn bundle_label(bundle: &Bundle) -> String {
    if bundle.personal { messages::desktop_keys_private().into() } else { bundle.name.clone() }
}

/// "20:39" today, otherwise "10.12., 20:39", in local time. The server writes
/// `2026-12-09 05:17:55.765+00` as well as RFC 3339.
pub(super) fn until(at: &str) -> String {
    let Some(at) = crate::api::parse_time(at) else {
        return at.to_string();
    };
    let local = at.with_timezone(&chrono::Local);
    if local.date_naive() == chrono::Local::now().date_naive() {
        local.format(messages::desktop_keys_clock_format()).to_string()
    } else {
        local.format(messages::desktop_keys_until_format()).to_string()
    }
}

/// Whether a grant's end has passed: it no longer runs, even before the server's sweep.
fn live(grant: &Grant) -> bool {
    grant.until.as_deref().and_then(crate::api::parse_time).is_none_or(|at| at > chrono::Utc::now())
}

/// Filter a collection and its keys by search query, matching the web's `filterBundles` and the
/// server's `key.list`: collection name/label, purpose, key name, service alias and
/// `collection/KEY` or `collection/alias`, with whitespace-separated AND terms.
fn match_bundle(bundle: &Bundle, query: &str) -> Option<(Vec<keys::KeyRow>, bool)> {
    let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if terms.is_empty() {
        return Some((bundle.keys.clone(), true));
    }
    let names: Vec<String> = if bundle.personal {
        vec!["personal".into(), bundle_label(bundle).to_lowercase()]
    } else {
        vec![bundle.name.to_lowercase()]
    };
    let purpose = if bundle.personal { String::new() } else { bundle.purpose.to_lowercase() };
    let header_matches = |term: &str| purpose.contains(term) || names.iter().any(|n| n.contains(term));
    if terms.iter().all(|t| header_matches(t)) {
        return Some((bundle.keys.clone(), true));
    }
    let matched: Vec<keys::KeyRow> = bundle
        .keys
        .iter()
        .filter(|key| {
            let key_lower = key.name.to_lowercase();
            let aliases: Vec<String> = key.services.iter().map(|s| s.to_lowercase()).collect();
            let key_matches = |term: &str| {
                key_lower.contains(term)
                    || aliases.iter().any(|a| a.contains(term))
                    || names.iter().any(|n| {
                        format!("{n}/{key_lower}").contains(term)
                            || aliases.iter().any(|a| format!("{n}/{a}").contains(term))
                    })
            };
            terms.iter().all(|t| header_matches(t) || key_matches(t))
        })
        .cloned()
        .collect();
    if matched.is_empty() { None } else { Some((matched, false)) }
}

impl State {
    pub fn load_keys(&mut self) {
        self.load(Page::Keys(KeysPage::Overview));
        if let Some(Open::Key { bundle, name }) = self.keys.open.clone() {
            self.load(Page::Keys(KeysPage::Versions { bundle, name }));
        }
    }

    pub fn keys_loaded(&mut self, page: KeysPage, result: Result<Loaded>) {
        match (page, result) {
            (KeysPage::Overview, Ok(Loaded::Keys(KeysData::Overview(overview)))) => {
                // A sheet whose key or collection is gone closes.
                let gone = match &self.keys.open {
                    Some(Open::Key { bundle, name }) => !overview.bundles.iter()
                        .any(|b| &b.name == bundle && b.keys.iter().any(|k| &k.name == name)),
                    Some(Open::Bundle(bundle)) => !overview.bundles.iter().any(|b| &b.name == bundle),
                    None => false,
                };
                self.keys.overview = Some(Ok(overview));
                if gone {
                    self.close_keys_sheet();
                }
            }
            (KeysPage::Overview, Err(error)) => self.keys.overview = Some(Err(error)),
            (KeysPage::Versions { bundle, name }, Ok(Loaded::Keys(KeysData::Versions(list)))) => {
                self.keys.versions.insert((bundle, name), Ok(list));
            }
            (KeysPage::Versions { bundle, name }, Err(error)) => {
                self.keys.versions.insert((bundle, name), Err(error));
            }
            _ => {}
        }
    }

    pub fn open_key(&mut self, bundle: &str, name: &str, tx: &mut Tx) {
        self.close_keys_sheet();
        self.keys.open = Some(Open::Key { bundle: bundle.into(), name: name.into() });
        self.load(Page::Keys(KeysPage::Versions { bundle: bundle.into(), name: name.into() }));
        tx.focus("key-sheet-close", false);
    }

    pub fn open_key_bundle(&mut self, bundle: &str, tx: &mut Tx) {
        self.close_keys_sheet();
        let purpose = self.keys.bundle(bundle).map(|b| b.purpose.clone()).unwrap_or_default();
        self.keys.purpose.replace_text(&purpose);
        self.keys.purpose_baseline = purpose;
        self.keys.purpose_draft = crate::DraftId::default();
        self.keys.open = Some(Open::Bundle(bundle.into()));
        tx.focus("key-sheet-close", false);
    }

    /// Close a sheet and everything on it: a shown value and a typed one are wiped.
    pub fn close_keys_sheet(&mut self) -> bool {
        let open = self.keys.open.take().is_some();
        self.keys.extending = None;
        self.hide_key_value();
        self.keys.new_value = secure();
        self.keys.erase = false;
        self.keys.giving = false;
        self.keys.error = None;
        open
    }

    pub fn keys_back(&mut self, tx: &mut Tx) -> bool {
        if self.keys.add.is_some() {
            self.escape_add_keys(tx);
        } else if self.keys.open.is_some() {
            self.dismiss_key_sheet(tx);
        } else if !self.keys.search.text.is_empty()
            && (self.inbox_ui.key_note.is_none() || tx.focused() == Some("keys-search"))
        {
            self.clear_keys_search();
        } else if self.inbox_ui.key_note.is_some() {
            if self.inbox_ui.key_decline.text.is_empty() {
                self.inbox_ui.key_note = None;
            }
            tx.blur();
        } else {
            return false;
        }
        true
    }

    pub fn clear_keys_search(&mut self) {
        self.keys.search.clear();
        self.keys.search_closed.clear();
    }

    pub fn toggle_key_bundle(&mut self, name: &str) {
        let searching = !self.keys.search.text.trim().is_empty();
        let set = if searching { &mut self.keys.search_closed } else { &mut self.keys.expanded };
        if !set.remove(name) {
            set.insert(name.to_string());
        }
    }

    /// `/` focuses the key search field when the key page is active with collections.
    pub fn keys_capture(&mut self, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
        if self.model.screen != Screen::Keys
            || self.keys.open.is_some()
            || self.keys.add.is_some()
            || self.composer
            || self.panel.is_some()
            || self.capture.visible
            || tx.text_focused()
            || event.mods.ctrl
            || event.mods.cmd
            || event.mods.logo
            || event.mods.alt
        {
            return false;
        }
        let has_bundles = self.keys.overview().is_some_and(|o| {
            o.bundles.iter().any(|b| !b.keys.is_empty() || (b.mine && !b.personal))
        });
        if has_bundles && crate::keys::hit(self, event, tx, "search") {
            tx.focus_when_shown("keys-search", true);
            return true;
        }
        false
    }

    /// Leaving the page takes every value with it.
    pub fn leave_keys(&mut self) {
        self.close_keys_sheet();
        if !self.keys_add_saving() {
            self.keys.add = None;
        }
    }

    pub fn hide_key_value(&mut self) {
        // Dropping the secure field wipes its buffers.
        self.keys.shown = None;
    }

    fn keys_submit(&mut self, edit: KeysEdit, action: Action, tx: &mut Tx) {
        self.keys.error = None;
        self.submit(Edit::Keys(edit), Submitted::Keys(action), tx);
    }

    pub fn reveal_key(&mut self, bundle: &str, name: &str, copy: bool, tx: &mut Tx) {
        if !copy && self.keys.shown.as_ref().is_some_and(|s| s.bundle == bundle && s.name == name) {
            return self.hide_key_value();
        }
        let shown = self.keys.shown.as_ref().filter(|s| s.bundle == bundle && s.name == name);
        if let Some(shown) = shown.filter(|_| copy) {
            // Already on screen: copy what is shown, no second fetch.
            let copy = tx.copy_secret(shown.text.text.clone(), CLIPBOARD);
            self.keys_copied(copy, tx);
            return;
        }
        self.keys_submit(
            KeysEdit::Reveal { bundle: bundle.into(), name: name.into(), copy },
            Action::Reveal { bundle: bundle.into(), name: name.into(), copy },
            tx,
        );
    }

    fn keys_copied(&mut self, copy: rune::SecretCopy, tx: &mut Tx) {
        let clock = tx.clock();
        self.keys.copy = Some(copy);
        tx.wake_at_key(KEYS_WAKE, clock + 0.06);
    }

    pub fn keys_edited(&mut self, action: Action, mut outcome: Outcome, tx: &mut Tx) {
        match action {
            Action::Reveal { bundle, name, copy } => {
                let Some(secret) = outcome.revealed.take() else {
                    self.keys.error = Some(messages::desktop_keys_reveal_error().into());
                    return;
                };
                if copy {
                    let copy = tx.copy_secret(secret.expose().to_string(), CLIPBOARD);
                    self.keys_copied(copy, tx);
                    self.notice(&messages::desktop_keys_copied_key(name), false);
                } else {
                    let mut text = secure().revealed(true);
                    text.replace_text(secret.expose());
                    let until = tx.clock() + SHOWN;
                    self.keys.shown = Some(Shown { bundle, name, text, until });
                    tx.wake_at_key(KEYS_WAKE, until);
                }
                // The secret is dropped here and its bytes overwritten.
                drop(secret);
                return;
            }
            Action::Add(id) => {
                if let Some(save) = self.keys.add.as_mut().filter(|form| form.id == id)
                    .and_then(|form| form.save.as_mut())
                    && let Some((done, _)) = save.remaining.pop_front()
                {
                    save.done.push(done);
                    return self.add_keys_next(tx);
                }
            }
            Action::Erased => {
                self.close_keys_sheet();
            }
            Action::Moved { name, to } => {
                self.close_keys_sheet();
                self.keys.open = Some(Open::Key { bundle: to.clone(), name: name.clone() });
                self.notice(&messages::desktop_keys_moved(to, name), false);
            }
            Action::Purpose(id, submitted, saved) => {
                if self.keys.purpose_draft == id && matches!(self.keys.open, Some(Open::Bundle(_))) {
                    if self.keys.purpose.text == submitted {
                        self.keys.purpose.replace_text(&saved);
                    }
                    self.keys.purpose_baseline = saved;
                }
            }
            Action::Write => {}
        }
        self.load_keys();
    }

    /// A failed key write, shown where it was made; `false` when that place is gone.
    pub fn keys_failed(&mut self, action: &Action, message: String) -> bool {
        match action {
            Action::Add(id) => {
                let Some(form) = self.keys.add.as_mut().filter(|form| form.id == *id) else { return false };
                let Some(save) = form.save.as_ref() else { return false };
                form.error = Some(if save.done.is_empty() {
                    message
                } else {
                    messages::desktop_keys_already_done(save.done.join(", "), message)
                });
            }
            _ if self.keys.open.is_some() => self.keys.error = Some(message),
            _ => return false,
        }
        true
    }

    pub fn poll_keys(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        // A shown value goes after 30 seconds, or as soon as the window is left.
        if self.keys.shown.as_ref().is_some_and(|s| clock >= s.until || !self.focused) {
            self.hide_key_value();
            changed = true;
        }
        if self.keys.copied.is_some_and(|at| clock >= at) {
            self.keys.copied = None;
            changed = true;
        }
        if let Some(copy) = &self.keys.copy {
            // No cue until the clipboard write has really settled.
            let state = copy.state();
            if state == rune::SecretState::Pending {
                tx.wake_at_key(KEYS_WAKE, clock + 0.06);
            } else {
                changed |= self.settle_key_copy(state, clock, tx);
            }
        }
        changed
    }

    pub fn settle_key_copy(&mut self, state: rune::SecretState, clock: f64, tx: &mut Tx) -> bool {
        match state {
            rune::SecretState::Holding => {
                self.keys.copied = Some(clock + 1.6);
                self.keys.copy = None;
                self.play_user_sound(crate::preferences::Sound::Copy);
                tx.wake_at_key(KEYS_WAKE, clock + 1.6);
                true
            }
            _ => {
                self.keys.error =
                    Some(messages::desktop_keys_copy_failure().into());
                self.keys.copy = None;
                self.play_user_sound(crate::preferences::Sound::Error);
                true
            }
        }
    }

    /// "Speichern" under "Neuer Wert": the value moves out of the field into the write.
    fn save_new_value(&mut self, tx: &mut Tx) {
        let Some(Open::Key { bundle, name }) = self.keys.open.clone() else { return };
        if self.keys.new_value.text.is_empty() {
            return;
        }
        let value = Secret::new(std::mem::take(&mut self.keys.new_value.text));
        self.keys.new_value = secure();
        self.keys_submit(KeysEdit::Set { bundle, name, value }, Action::Write, tx);
    }

    fn save_purpose(&mut self, tx: &mut Tx) {
        let Some(Open::Bundle(bundle)) = self.keys.open.clone() else { return };
        let purpose = self.keys.purpose.text.trim().to_string();
        if purpose.is_empty() || self.keys.bundle(&bundle).is_some_and(|b| b.purpose == purpose) {
            return;
        }
        let action = Action::Purpose(self.keys.purpose_draft, self.keys.purpose.text.clone(), purpose.clone());
        self.keys_submit(KeysEdit::Purpose { bundle, purpose }, action, tx);
    }

    pub fn keys_add_saving(&self) -> bool {
        self.pending.as_ref().is_some_and(|pending| matches!(pending.submitted, Submitted::Keys(Action::Add(_))))
    }

    pub fn open_add_keys(&mut self, tx: &mut Tx) {
        if self.keys_add_saving() { return; }
        self.close_keys_sheet();
        self.keys.add = Some(AddForm { value: secure(), ..AddForm::default() });
        tx.focus("key-add-name", true);
    }

    pub fn escape_add_keys(&mut self, tx: &mut Tx) {
        if self.keys.add.as_ref().is_some_and(AddForm::has_draft) {
            tx.blur();
        } else {
            self.close_add_keys(tx);
        }
    }

    fn dismiss_key_sheet(&mut self, tx: &mut Tx) {
        if self.keys.extending.take().is_some()
            || std::mem::take(&mut self.keys.erase)
            || std::mem::take(&mut self.keys.giving)
        {
            tx.blur();
            return;
        }
        let purpose_dirty = match &self.keys.open {
            Some(Open::Bundle(name)) => self.keys.bundle(name).is_some_and(|bundle|
                crate::draft_changed(
                    (bundle.mine && !bundle.personal).then_some(self.keys.purpose.text.as_str()),
                    self.keys.purpose_baseline.as_str(),
                )),
            _ => false,
        };
        if self.keys.new_value.text.is_empty() && !purpose_dirty {
            self.close_keys_sheet();
        }
        tx.blur();
    }

    pub(super) fn keys_add_frozen(&self) -> bool {
        self.keys.add.as_ref().is_some_and(|form| form.save.is_some())
    }

    fn close_add_keys(&mut self, tx: &mut Tx) {
        if self.keys_add_saving() { return; }
        // Typed values, the pasted block and the remaining save steps are wiped with the form.
        self.keys.add = None;
        tx.blur();
    }

    /// A paste into the name or value field: a block of several variables becomes the list of
    /// names it holds; its values go straight into secrets and are never drawn.
    fn paste_into_add(&mut self, text: &str, from_name: bool) -> bool {
        if self.keys.add.as_ref().is_none_or(|form| form.save.is_some()) { return true; }
        let multi = text.trim().contains('\n');
        if !(multi || (from_name && keys::is_env_block(text))) {
            return false;
        }
        let parsed = keys::parse_env_block(text);
        if parsed.entries.is_empty() && parsed.invalid.is_empty() && parsed.empty.is_empty() {
            return false;
        }
        self.preview_keys(parsed);
        true
    }

    pub(super) fn drop_keys(&mut self, path: &std::path::Path, tx: &mut Tx) -> bool {
        if self.keys_add_frozen() { return false; }
        let parsed = super::file_drop::key_file(path);
        if parsed.is_ok() && self.keys.add.is_none() {
            self.open_add_keys(tx);
        }
        let error = match parsed {
            Ok(Some(block)) => {
                self.preview_keys(block);
                return true;
            }
            Ok(None) => messages::file_drop_no_keys_in_file(),
            Err(error) => error,
        };
        if let Some(form) = &mut self.keys.add {
            form.error = Some(error.into());
        } else {
            self.error = Some(error.into());
        }
        false
    }

    fn preview_keys(&mut self, parsed: keys::EnvBlock) {
        if let Some(form) = &mut self.keys.add {
            form.name.clear();
            form.value = secure();
            form.block = Some(Block {
                entries: parsed.entries,
                invalid: parsed.invalid,
                empty: parsed.empty,
                replace: Vec::new(),
            });
            form.error = None;
        }
    }

    /// The collection the form writes into, and whether a name is already there.
    fn add_target(&self) -> (Option<&Bundle>, String) {
        let Some(form) = &self.keys.add else { return (None, String::new()) };
        match &form.target {
            Target::Personal => (self.keys.personal(), "personal".into()),
            Target::Bundle(name) => (self.keys.bundle(name), name.clone()),
            Target::New => (None, keys::bundle_slug(&form.fresh.text)),
        }
    }

    fn add_holds(&self, name: &str) -> bool {
        self.add_target().0.is_some_and(|b| b.keys.iter().any(|k| k.name == name))
    }

    pub fn save_add_keys(&mut self, tx: &mut Tx) {
        if self.pending.is_some() { return; }
        let Some(form) = &self.keys.add else { return; };
        if form.save.is_none() {
            let plan = self.plan_add_keys(form);
            let form = self.keys.add.as_mut().unwrap();
            match plan {
                Ok(plan) => form.save = Some(plan),
                Err(message) => {
                    form.error = Some(message);
                    return;
                }
            }
        }
        self.keys.add.as_mut().unwrap().error = None;
        tx.blur();
        self.add_keys_next(tx);
    }

    fn plan_add_keys(&self, form: &AddForm) -> std::result::Result<AddSave, String> {
        let (_, bundle) = self.add_target();
        if form.target == Target::New && bundle.is_empty() {
            return Err(messages::desktop_keys_name_required().into());
        }
        let (fresh, replaced): (Vec<(String, Secret)>, Vec<(String, Secret)>) = match &form.block {
            Some(block) => (
                block.entries.iter().filter(|(name, _)| !self.add_holds(name)).cloned().collect(),
                block.entries.iter().filter(|(name, _)| self.add_holds(name) && block.replace.contains(name)).cloned().collect(),
            ),
            None => {
                let name = keys::normalize_name(&form.name.text);
                if !keys::valid_name(&name) {
                    return Err(messages::desktop_keys_invalid_name().into());
                }
                if form.value.text.is_empty() {
                    return Err(messages::desktop_keys_need_value().into());
                }
                if self.add_holds(&name) {
                    return Err(messages::desktop_keys_open_existing(name));
                }
                (vec![(name, Secret::new(form.value.text.clone()))], Vec::new())
            }
        };
        if fresh.is_empty() && replaced.is_empty() {
            return Err(messages::desktop_keys_nothing_to_save().into());
        }
        let names = |list: &[(String, Secret)]| list.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>();
        let mut remaining = std::collections::VecDeque::new();
        if form.target == Target::New && !fresh.is_empty() {
            let purpose = match form.fresh_purpose.text.trim() {
                "" => form.fresh.text.trim(),
                text => text,
            }.to_string();
            remaining.push_back((messages::desktop_keys_collection_created(&bundle),
                KeysEdit::Create { bundle: bundle.clone(), purpose, variables: names(&fresh) }));
        }
        let single = if form.block.is_none() {
            let (name, value) = fresh.into_iter().next().expect("one key");
            remaining.push_back((messages::desktop_keys_save_step(&name),
                KeysEdit::Set { bundle: bundle.clone(), name: name.clone(), value }));
            Some(name)
        } else {
            if !fresh.is_empty() {
                remaining.push_back((messages::desktop_keys_save_steps(list_names(&names(&fresh))),
                    KeysEdit::Import { bundle: bundle.clone(), entries: fresh, overwrite: false }));
            }
            if !replaced.is_empty() {
                remaining.push_back((messages::desktop_keys_replace_steps(list_names(&names(&replaced))),
                    KeysEdit::Import { bundle: bundle.clone(), entries: replaced, overwrite: true }));
            }
            None
        };
        Ok(AddSave { bundle, single, remaining, done: Vec::new() })
    }

    fn add_keys_next(&mut self, tx: &mut Tx) {
        let Some(form) = &self.keys.add else { return; };
        let Some(save) = &form.save else { return; };
        if let Some((_, edit)) = save.remaining.front() {
            return self.keys_submit(edit.clone(), Action::Add(form.id), tx);
        }

        let saved = save.done.last().cloned().unwrap_or_else(|| messages::desktop_keys_saved().into());
        let single = save.single.clone();
        let open = self.keys.personal().filter(|_| save.bundle == "personal")
            .map(|bundle| bundle.name.clone()).unwrap_or_else(|| save.bundle.clone());
        self.close_add_keys(tx);
        self.keys.expanded.insert(open.clone());
        self.notice(&format!("{saved}."), false);
        self.load_keys();
        if let Some(name) = single.filter(|_| self.model.screen == Screen::Keys) {
            self.keys.open = Some(Open::Key { bundle: open.clone(), name: name.clone() });
            self.load(Page::Keys(KeysPage::Versions { bundle: open, name }));
        }
    }

}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

pub fn view(state: &State, _look: Look) -> El {
    let me = state.model.data.as_ref().map(|d| d.me.id.clone()).unwrap_or_default();
    // Key requests that wait come first, inside the scroll: long ones keep their buttons in reach.
    let mut body = col().key("keys-list").w_full().grow(1.0).min_h(0.0).pb(24.0)
        .scroll(rune::ScrollSpec { stick_bottom: false })
        .children(waiting(state, &me));
    let mut lede = messages::desktop_keys_lede().to_string();
    let mut right = row().gap(8.0).center_y();
    let mut search_section: Option<El> = None;
    match &state.keys.overview {
        None => body = body.gap(28.0).child(label(messages::desktop_keys_loading(), META, text_2()).key("keys-loading").px(16.0)),
        Some(Err(_)) => {
            body = body.gap(28.0).child(label(messages::desktop_keys_load_error(), BODY, text_2()).role("alert").key("keys-error").px(16.0).wrap());
        }
        Some(Ok(overview)) => {
            let mut bundles: Vec<Bundle> = overview.bundles.iter()
                .filter(|b| !b.keys.is_empty() || (b.mine && !b.personal))
                .cloned()
                .map(|mut b| { b.grants.retain(live); b })
                .collect();
            // Shared collections first, then the person's own keys.
            bundles.sort_by(|a, b| a.personal.cmp(&b.personal).then_with(|| a.name.cmp(&b.name)));
            let count: usize = bundles.iter().map(|b| b.keys.len()).sum();
            let running: usize = bundles.iter().map(|b| b.grants.len()).sum();
            let compact = bundles.len() > COLLAPSE_THRESHOLD;
            if count > 0 {
                let prefix = if compact { format!("{} · ", messages::desktop_keys_collection_count(bundles.len() as i64)) } else { String::new() };
                lede = messages::desktop_keys_caption_counts(count as i64, match running {
                    0 => String::new(),
                    1 => messages::desktop_keys_grant_running_one().into(),
                    n => messages::desktop_keys_grant_running_many(n),
                }, prefix);
                right = right.child(ghost("keys-add", messages::desktop_keys_add(), Some(&icons::PLUS), State::open_add_keys));
            } else {
                body = body.gap(28.0).child(
                    tile(col().w_full().padding(22.0).gap(12.0).items_center().radius(20.0))
                        .key("keys-empty")
                        .child(label(messages::desktop_keys_no_keys(), TITLE, text_1()))
                        .child(label(messages::desktop_keys_empty_help(), BODY, text_2()).max_w(480.0).wrap())
                        .child(ghost("keys-add-first", messages::desktop_keys_first_key(), Some(&icons::PLUS), State::open_add_keys)),
                );
            }
            let trimmed = state.keys.search.text.trim();
            let searching = !trimmed.is_empty();
            let filtered: Vec<(&Bundle, Vec<keys::KeyRow>, bool)> = bundles
                .iter()
                .filter_map(|b| match_bundle(b, trimmed).map(|(keys, header_matched)| (b, keys, header_matched)))
                .collect();
            let matched_keys: usize = filtered.iter().map(|(_, k, _)| k.len()).sum();
            if !bundles.is_empty() {
                let mut bar = col().w_full().pb(16.0).gap(8.0).child(
                    well(row().h(42.0).w_full().px(14.0).gap(10.0).center_y().radius(999.0))
                        .child(icon(&icons::SEARCH, 15.0, text_3()))
                        .child(
                            text_input(&state.keys.search, BODY)
                                .key("keys-search")
                                .label(messages::desktop_keys_search())
                                .single_line()
                                .grow(1.0)
                                .min_w(0.0)
                                .color(text_1())
                                .max_len(crate::text_limits::KEY_QUERY)
                                .placeholder(messages::desktop_keys_collection_search(), text_3())
                                .on_edit(|s: &mut State| {
                                    s.keys.search_closed.clear();
                                    &mut s.keys.search
                                }),
                        )
                        .child(if state.keys.search.text.is_empty() {
                            keycap("/")
                        } else {
                            round("keys-search-clear", messages::desktop_keys_clear_search(), &icons::CLOSE, |s, tx| {
                                s.clear_keys_search();
                                tx.focus("keys-search", true);
                            })
                        }),
                );
                if searching && !filtered.is_empty() {
                    let col_word = if filtered.len() == 1 { messages::desktop_keys_collection() } else { messages::desktop_keys_collections() };
                    bar = bar.child(
                        label(messages::desktop_keys_filtered_counts(col_word, filtered.len(), matched_keys as i64), META, text_3())
                            .key("keys-search-count")
                            .role("status")
                            .px(4.0),
                    );
                }
                search_section = Some(bar);
            }
            if searching && filtered.is_empty() {
                body = body.child(
                    col().key("keys-no-match").w_full().py(44.0).gap(12.0).items_center()
                        .child(label(messages::desktop_keys_no_hits(trimmed), BODY, text_2()))
                        .child(ghost("keys-clear-search", messages::desktop_keys_clear_search(), None, |s, tx| {
                            s.clear_keys_search();
                            tx.focus("keys-search", true);
                        })),
                );
            } else if compact {
                for (bundle, keys, header_matched) in &filtered {
                    let open = if searching {
                        !state.keys.search_closed.contains(&bundle.name)
                    } else {
                        state.keys.expanded.contains(&bundle.name)
                    };
                    body = body.child(compact_group(bundle, keys, &me, open, searching && !*header_matched));
                }
            } else {
                body = body.gap(28.0);
                for (bundle, keys, _) in &filtered {
                    body = body.child(group(bundle, keys, &me));
                }
            }
        }
    }
    col().key("keys").w_full().grow(1.0).min_h(0.0).px(28.0).items_center()
        .child(col().w_full().max_w(COLUMN).grow(1.0).min_h(0.0)
            .child(header(messages::nav_keys(), Some(lede), Some(right.child(browser_button()))))
            .children(search_section)
            .child(body))
}

/// Key requests that wait for this person, on top of the page: the same ticks, the same
/// release and decline and the same write as their Inbox card. Nothing while nothing waits.
fn waiting(state: &State, me: &str) -> Option<El> {
    let data = state.model.data.as_ref()?;
    let mut items: Vec<_> = data
        .inbox
        .iter()
        .filter(|item| {
            crate::requests::waiting(item)
                && item.request.as_ref().is_some_and(|r| r.owner_id == me && r.key_review().is_some())
        })
        .collect();
    if items.is_empty() {
        return None;
    }
    items.sort_by(|a, b| crate::requests::compare(a, b, data));
    let heading = crate::i18n::messages::web_keys_waiting_for_you(items.len() as i64);
    let mut section = col().key("keys-waiting").w_full().gap(12.0).pb(20.0)
        .child(label(heading, META_STRONG, text_2()).px(4.0));
    for item in items {
        let mut card = tile(col().w_full().padding(20.0).gap(10.0).radius(20.0))
            .key(format!("keys-waiting-{}", item.id))
            .child(label(super::inbox_cards::title(item), TITLE, text_1()).wrap());
        if let Some(why) = super::inbox_cards::why_line(item, Some(data)) {
            card = card.child(label(why, BODY, text_2()).wrap());
        }
        if let Some(ask) = super::inbox_cards::ask_line(state, item) {
            card = card.child(label(ask, BODY, text_1()).wrap());
        }
        card = card.children(super::inbox_cards::key_body(state, item, true));
        let (choices, fields) = state.request_choices(item);
        let mut actions = row().gap(8.0).center_y();
        for (index, choice) in choices.into_iter().enumerate() {
            let armed = state.inbox_ui.armed(&item.id, index, state.shell.clock);
            let caption = if armed { crate::i18n::messages::inbox_waiting_confirm_again().to_string() } else { choice.label.clone() };
            let (id, shown) = (item.id.clone(), choice.label.clone());
            actions = actions.child(ghost(&format!("keys-waiting-{}-{index}", item.id), &caption, None, move |s, tx| {
                s.key_page_choice(&id, index, &shown, tx);
            }));
        }
        // The key review opens as any request link does: by its id, on top and open.
        let (id, request) = (item.id.clone(), item.request.as_ref().map(|r| r.id.clone()));
        actions = actions.child(ghost(&format!("keys-waiting-{}-inbox", item.id), crate::i18n::messages::inbox_waiting_to_inbox(), None, move |s, tx| {
            s.show(Screen::Inbox, tx);
            match &request {
                Some(request) => s.open_request(request, tx),
                None => {
                    s.bring_card(&id);
                }
            }
        }));
        card = card.child(actions);
        if fields.contains(&Field::Decline) {
            card = card.child(decline_note(state, item));
        }
        section = section.child(card);
    }
    Some(section)
}

/// The Inbox card's "Mit Nachricht ablehnen": a quiet button that opens the note, Enter sends.
fn decline_note(state: &State, item: &InboxItem) -> El {
    let (id, key) = (item.id.clone(), format!("keys-decline-{}", item.id));
    if state.inbox_ui.key_note.as_deref() != Some(item.id.as_str()) {
        let caption = format!("{} …", Field::Decline.caption());
        return ghost(&format!("{key}-open"), &caption, None, move |s, tx| {
            s.inbox_ui.key_note = Some(id.clone());
            s.inbox_ui.key_decline.replace_text("");
            tx.focus_when_shown(format!("keys-decline-{id}"), true);
        });
    }
    input(&state.inbox_ui.key_decline, &key, Field::Decline.caption(), Field::Decline.hint())
        .max_len(crate::text_limits::REQUEST_REPLY)
        .on_edit(|s: &mut State| &mut s.inbox_ui.key_decline)
        .on_submit(move |s: &mut State, tx| s.key_page_decline(&id, tx))
}

fn bundle_actions(name: &str, compact: bool) -> super::context::Actions {
    let name = name.to_owned();
    super::context::Actions::new(move |s| {
        let Some(bundle) = s.keys.bundle(&name) else {
            return vec![];
        };
        let open = if s.keys.search.text.trim().is_empty() {
            s.keys.expanded.contains(&name)
        } else {
            !s.keys.search_closed.contains(&name)
        };
        let mut items = Vec::new();
        if compact {
            let toggle = name.clone();
            items.push(super::context::Item::new(
                if open {
                    messages::desktop_wiki_collapse()
                } else {
                    messages::desktop_wiki_expand()
                },
                move |s, _| s.toggle_key_bundle(&toggle),
            ));
        }
        let manage = name.clone();
        let title = messages::desktop_keys_manage(bundle_label(bundle));
        items.push(super::context::Item::new(title, move |s, tx| {
            s.open_key_bundle(&manage, tx)
        }));
        items
    })
}

fn compact_group(bundle: &Bundle, keys: &[keys::KeyRow], me: &str, open: bool, filtered: bool) -> El {
    let actions = bundle_actions(&bundle.name, true);
    let toggle_title = if open { messages::desktop_wiki_collapse() } else { messages::desktop_wiki_expand() };
    let who = access_words(bundle, me);
    let access_line = if bundle.personal {
        messages::desktop_keys_personal_approval().to_string()
    } else {
        let access = messages::desktop_keys_access_list(who.join(", "), if bundle.always_ask { messages::desktop_keys_always_ask_suffix() } else { "" });
        if bundle.purpose.is_empty() { access } else { format!("{} · {access}", bundle.purpose) }
    };
    let live = bundle.grants.len();
    let count_label = if filtered && keys.len() != bundle.keys.len() {
        messages::desktop_keys_key_count_between(bundle.keys.len(), keys.len())
    } else {
        messages::desktop_keys_key_count(bundle.keys.len() as i64)
    };
    let mut toggle = row()
        .key(format!("key-bundle-{}", bundle.name))
        .role("button")
        .label(bundle_label(bundle))
        .focusable(true)
        .press_on_return()
        .grow(1.0)
        .min_w(0.0)
        .min_h(52.0)
        .px(10.0)
        .py(8.0)
        .gap(10.0)
        .center_y()
        .radius(12.0)
        .hover_fill(fill_1())
        .on_press_tx(actions.handler(toggle_title))
        .child(
            icon(&icons::CHEVRON, 14.0, if open { text_2() } else { text_3() })
                .rotate(if open { std::f32::consts::FRAC_PI_2 } else { 0.0 }),
        )
        .child(
            col().grow(1.0).min_w(0.0).gap(2.0)
                .child(label(bundle_label(bundle), STRONG, text_1()).truncate())
                .child(label(access_line, META, text_3()).truncate()),
        );
    if live > 0 {
        toggle = toggle.child(
            row().gap(6.0).center_y()
                .child(el().size(6.0, 6.0).radius(3.0).fill(strom()))
                .child(label(messages::desktop_keys_active_count(live as i64), META, text_2())),
        );
    }
    toggle = toggle.child(
        row().w(86.0).justify_end()
            .child(label(count_label, META, text_3())),
    );
    let head = row()
        .w_full()
        .gap(4.0)
        .py(2.0)
        .center_y()
        .child(actions.menu(toggle))
        .child(round(
            &format!("key-bundle-manage-{}", bundle.name),
            &messages::desktop_keys_manage(bundle_label(bundle)),
            &icons::SETTINGS,
            actions.handler(messages::desktop_keys_manage(bundle_label(bundle))),
        ));
    let mut out = col()
        .key(format!("key-group-{}", bundle.name))
        .w_full()
        .border_sides([0.0, 0.0, 1.0, 0.0], line())
        .child(head);
    if open {
        let mut list = col().w_full().pl(12.0).pb(8.0).border_sides([0.0, 0.0, 0.0, 1.0], line());
        if keys.is_empty() {
            list = list.child(label(messages::desktop_keys_empty_collection_help(), META, text_3()).px(12.0).py(6.0));
        } else {
            for key in keys {
                list = list.child(key_line(bundle, key, me));
            }
        }
        out = out.child(col().w_full().pl(16.0).child(list));
    }
    out
}

fn group(bundle: &Bundle, keys: &[keys::KeyRow], me: &str) -> El {
    let name = bundle.name.clone();
    let who = if bundle.personal {
        messages::desktop_keys_personal_approval().to_string()
    } else {
        messages::desktop_keys_access_list(access_words(bundle, me).join(", "), if bundle.always_ask { messages::desktop_keys_always_ask_suffix() } else { "" })
    };
    let count = if keys.len() == bundle.keys.len() {
        bundle.keys.len().to_string()
    } else {
        format!("{}/{}", keys.len(), bundle.keys.len())
    };
    let actions = bundle_actions(&name, false);
    let mut head = col().key(format!("key-bundle-{name}")).role("button").label(bundle_label(bundle))
        .focusable(true).press_on_return().w_full().px(12.0).pb(8.0).gap(2.0).radius(10.0)
        .hover_fill(fill_1())
        .on_press_tx(actions.handler(messages::desktop_keys_manage(bundle_label(bundle))))
        .child(row().gap(8.0).items_end()
            .child(label(bundle_label(bundle), META_STRONG, text_2()))
            .child(label(count, META, text_3())));
    if !bundle.personal && !bundle.purpose.is_empty() {
        head = head.child(label(&bundle.purpose, META, text_3()).wrap());
    }
    head = head.child(label(who, META, text_3()).wrap());
    let mut list = col().w_full();
    if keys.is_empty() {
        list = list.child(label(messages::desktop_keys_empty_collection_help(), META, text_3()).px(12.0));
    }
    for key in keys {
        list = list.child(key_line(bundle, key, me));
    }
    col()
        .key(format!("key-group-{}", bundle.name))
        .w_full()
        .gap(4.0)
        .child(actions.menu(head))
        .child(list)
}

fn key_line(bundle: &Bundle, key: &keys::KeyRow, me: &str) -> El {
    let grants: Vec<&Grant> = bundle.grants.iter().filter(|g| g.names.contains(&key.name)).collect();
    let note = match grants.first() {
        Some(next) => messages::desktop_keys_grantee_until(grantee(next, me), if grants.len() > 1 { format!(" · +{}", grants.len() - 1) } else { String::new() }, until(next.until.as_deref().unwrap_or_default())),
        None => match key.changed_at.as_deref().and_then(|at| ago(Some(at))) {
            Some(at) => messages::desktop_keys_changed_at(at),
            None => messages::desktop_keys_missing_value().into(),
        },
    };
    let mut name_col = row().grow(1.0).min_w(0.0).gap(8.0).center_y()
        .child(label(&key.name, MONO, text_1()).wrap());
    if !key.services.is_empty() {
        name_col = name_col.child(label(key.services.join(", "), META, text_3()));
    }
    let element = row()
        .key(format!("key-row-{}-{}", bundle.name, key.name))
        .role("button")
        .label(&key.name)
        .focusable(true)
        .press_on_return()
        .w_full()
        .min_h(46.0)
        .px(12.0)
        .gap(12.0)
        .center_y()
        .radius(14.0)
        .hover_fill(fill_1())
        .child(icon(&icons::KEY, 14.0, text_3()))
        .child(name_col)
        .children((!grants.is_empty()).then(|| el().size(6.0, 6.0).radius(3.0).fill(strom())))
        .child(label(
            note,
            META,
            if grants.is_empty() {
                text_3()
            } else {
                text_2()
            },
        ));
    key_menu(element, bundle, key)
}

fn key_menu(element: El, bundle: &Bundle, key: &keys::KeyRow) -> El {
    let actions = key_actions(bundle, key);
    actions.menu(element.on_press_tx(actions.handler(messages::capture_open())))
}

fn move_destination(keys: &Keys, from: &Bundle, key: &keys::KeyRow, target: &Bundle) -> bool {
    from.mine && target.mine && target.name != from.name
        && !keys.collection_frozen(from) && !keys.collection_frozen(target)
        && !target.keys.iter().any(|k| k.name == key.name)
}

fn key_actions(bundle: &Bundle, key: &keys::KeyRow) -> super::context::Actions {
    let (b, n) = (bundle.name.clone(), key.name.clone());
    super::context::Actions::new(move |state| {
        let Some(current) = state.keys.bundle(&b) else {
            return vec![];
        };
        let Some(key) = current.keys.iter().find(|k| k.name == n) else {
            return vec![];
        };
        let (mine, usable) = (current.mine, current.usable);
        let (bundle, name) = (b.clone(), n.clone());
        let open = {
            let (b, n) = (bundle.clone(), name.clone());
            move |s: &mut State, tx: &mut Tx| s.open_key(&b, &n, tx)
        };
        let mut items =
            vec![super::context::Item::new(messages::capture_open(), open.clone()).shortcut("list.open")];
        let b = bundle.clone();
        items.push(super::context::Item::new(
            messages::desktop_keys_collection(),
            move |s, tx| s.open_key_bundle(&b, tx),
        ));
        if usable && state.pending.is_none() {
            for (title, copy) in [
                (messages::desktop_keys_reveal(), false),
                (messages::desktop_keys_copy(), true),
            ] {
                let (b, n) = (bundle.clone(), name.clone());
                items.push(super::context::Item::new(title, move |s, tx| {
                    if !matches!(&s.keys.open, Some(Open::Key {bundle,name}) if bundle == &b && name == &n) {
                        s.open_key(&b, &n, tx);
                    }
                    s.reveal_key(&b, &n, copy, tx);
                }));
            }
        }
        if mine {
            let edit = open.clone();
            items.push(super::context::Item::new(
                messages::desktop_keys_new_value(),
                move |s, tx| {
                    edit(s, tx);
                    tx.focus("key-new-value", true);
                },
            ));
            if state.pending.is_none()
                && let Some(overview) = state.keys.overview()
            {
                for target in overview
                    .bundles
                    .iter()
                    .filter(|b| move_destination(&state.keys, current, key, b))
                {
                    let (from, n, to) = (bundle.clone(), name.clone(), target.name.clone());
                    items.push(
                        super::context::Item::new(
                            format!("{} {}", messages::desktop_keys_move_to(), bundle_label(target)),
                            move |s, tx| {
                                s.keys_submit(
                                    KeysEdit::Move {
                                        bundle: from.clone(),
                                        name: n.clone(),
                                        to: to.clone(),
                                    },
                                    Action::Moved {
                                        name: n.clone(),
                                        to: to.clone(),
                                    },
                                    tx,
                                );
                            },
                        )
                        .identified(format!("move-{}", target.name)),
                    );
                }
            }
            items.push(
                    super::context::Item::new(
                        messages::desktop_keys_delete_more(),
                        move |s, tx| {
                            if !matches!(&s.keys.open, Some(Open::Key {bundle: b,name: n}) if b == &bundle && n == &name) { open(s, tx); }
                            s.keys.erase = true;
                            tx.focus("key-erase-cancel", true);
                            tx.scroll_into_view("key-erase-confirm");
                        },
                    )
                    .danger(),
                );
        }
        items
    })
}

// ---------------------------------------------------------------------------
// Sheets and the add dialog
// ---------------------------------------------------------------------------

pub fn overlays(state: &State, look: Look) -> Vec<El> {
    let mut out = Vec::new();
    if state.model.screen != Screen::Keys && state.keys.add.is_none() {
        return out;
    }
    let me = state.model.data.as_ref().map(|d| d.me.id.clone()).unwrap_or_default();
    match &state.keys.open {
        Some(Open::Key { bundle, name }) => {
            if let Some((b, key)) = state.keys.bundle(bundle).and_then(|b| b.keys.iter().find(|k| &k.name == name).map(|k| (b, k))) {
                out.push(key_sheet_modal(&key.name, look, key_sheet(state, b, key, &me).key(format!("key-detail-{bundle}-{name}"))));
            }
        }
        Some(Open::Bundle(bundle)) => {
            if let Some(b) = state.keys.bundle(bundle) {
                out.push(key_sheet_modal(&bundle_label(b), look, bundle_sheet(state, b, &me).key(format!("collection-detail-{bundle}"))));
            }
        }
        None => {}
    }
    if let Some(form) = &state.keys.add {
        out.push(super::time::modal_shell_with_drop(
            "key-add", messages::desktop_keys_add_key(), 560.0, look, close_add,
            add_form(state, form), super::file_drop::Place::Keys,
            State::escape_add_keys,
        ));
    }
    out
}

fn key_sheet_modal(title: &str, look: Look, body: El) -> El {
    super::time::modal_shell_with_drop(
        "key-sheet", title, 560.0, look, close_sheet, body,
        super::file_drop::Place::Refuse, State::dismiss_key_sheet,
    )
}

fn close_sheet(state: &mut State, tx: &mut Tx) {
    state.close_keys_sheet();
    tx.blur();
}

fn close_add(state: &mut State, tx: &mut Tx) {
    state.close_add_keys(tx);
}

fn part(title: &str, hint: Option<String>, content: El) -> El {
    col().w_full().gap(8.0).pt(14.0).border_sides([1.0, 0.0, 0.0, 0.0], line())
        .child(label(title, META_STRONG, text_2()))
        .children(hint.map(|h| label(h, META, text_3()).wrap()))
        .child(content)
}

fn error_line(error: &str) -> El {
    label(error, META, glut()).wrap().role("status")
}

fn key_sheet(state: &State, bundle: &Bundle, key: &keys::KeyRow, me: &str) -> El {
    let mut lede = if bundle.personal { messages::desktop_keys_private().to_string() } else { messages::desktop_keys_collection_name(&bundle.name) };
    if key.version > 0 && let Some(at) = key.changed_at.as_deref().and_then(|at| ago(Some(at))) {
        lede.push_str(&messages::desktop_keys_value_change(if key.version > 1 { messages::desktop_keys_changed() } else { messages::desktop_keys_stored() }, at));
    }
    if !key.services.is_empty() {
        lede.push_str(&messages::desktop_keys_aliases(key.services.join(messages::desktop_keys_alias_separator())));
    }
    let actions = key_actions(bundle, key);
    let mut sheet = col().w_full().gap(14.0)
        .child(row().w_full().gap(8.0).center_y()
            .child(label(lede, META, text_2()).grow(1.0).min_w(0.0).wrap())
            .child(actions.button(state, "key-open-bundle", messages::desktop_keys_collection(), None)))
        .children(state.keys.error.as_deref().map(error_line));
    sheet = sheet.child(part(messages::desktop_keys_value(), None, if bundle.usable {
        reveal(state, bundle, key)
    } else {
        label(if bundle.always_ask {
            messages::desktop_keys_ask_owner(&bundle.owner.name)
        } else {
            messages::desktop_keys_no_direct_access(&bundle.owner.name)
        }, BODY, text_2()).wrap()
    }));
    if bundle.mine {
        sheet = sheet.child(part(messages::desktop_keys_new_value(), Some(messages::desktop_keys_rotation_help().into()),
            row().w_full().gap(8.0).center_y()
                .child(
                    well(text_input(&state.keys.new_value, MONO).key("key-new-value").label(messages::desktop_keys_new_value_for(&key.name))
                        .single_line().secure().w_full().h(40.0).px(12.0).py(9.0).radius(12.0).color(text_1()).max_len(crate::text_limits::CREDENTIAL)
                        .on_edit(|s: &mut State| &mut s.keys.new_value)
                        .on_submit(|s: &mut State, tx| s.save_new_value(tx)))
                    .placeholder(messages::desktop_keys_paste_value(), text_3()).grow(1.0),
                )
                .child(ghost("key-new-value-save", messages::settings_save(), None, |s, tx| s.save_new_value(tx))
                    .disabled(state.keys.new_value.text.is_empty() || state.pending.is_some()))));
    }
    let hint = if bundle.personal {
        messages::desktop_keys_personal_access_details().to_string()
    } else {
        messages::desktop_keys_used_by_in(&bundle.name, if bundle.keys.len() == 1 { messages::desktop_keys_this_key().to_string() } else { messages::desktop_keys_all_keys(bundle.keys.len()) })
    };
    sheet = sheet.child(part(messages::desktop_keys_key_access(), Some(hint), if bundle.personal { el() } else { access(state, bundle, me) }));
    sheet = sheet.child(grants(state, bundle, key, me));
    if bundle.mine {
        sheet = sheet.children(versions(state, bundle, key)).child(manage(state, bundle, key));
    }
    sheet
}

/// The value, masked until asked for (the web's `Reveal`).
fn reveal(state: &State, bundle: &Bundle, key: &keys::KeyRow) -> El {
    let shown = state.keys.shown.as_ref().filter(|s| s.bundle == bundle.name && s.name == key.name);
    let actions = key_actions(bundle, key);
    let field = match shown {
        // A secure field, revealed: the characters show, every other protection stays.
        Some(shown) => well(text_input(&shown.text, MONO).key("key-value").label(messages::desktop_keys_value_of(&key.name))
            .single_line().secure().revealed(true).read_only(true).w_full().h(40.0).px(12.0).py(9.0).radius(12.0).color(text_1())),
        None => well(label("••••••••••••••••", MONO, text_3()).key("key-value").label(messages::desktop_keys_hidden_value(&key.name))
            .w_full().h(40.0).px(12.0).py(9.0).radius(12.0)),
    };
    col().w_full().gap(6.0)
        .child(row().w_full().gap(8.0).center_y().child(field.grow(1.0).min_w(0.0))
            .child(actions.named_button(state, "key-reveal", messages::desktop_keys_reveal(), if shown.is_some() { messages::desktop_keys_hide() } else { messages::desktop_keys_reveal() }, None))
            .child(actions.named_button(state, "key-copy", messages::desktop_keys_copy(), if state.keys.copied.is_some() { messages::desktop_keys_copied() } else { messages::desktop_keys_copy() }, Some(&icons::COPY))))
        .child(label(if shown.is_some() {
            messages::desktop_keys_hide_soon()
        } else {
            messages::desktop_keys_copy_log()
        }, META, text_3()).wrap())
}

/// Standing access: the responsible person, people, roles and groups; give and take it.
fn access_actions(name: String, subject: Subject, button_id: String) -> super::context::Actions {
    super::context::Actions::new(move |s| {
        let Some(b) = s.keys.bundle(&name) else {
            return vec![];
        };
        let exists = match &subject {
            Subject::Person(h) => b
                .access
                .people
                .iter()
                .any(|p| p.handle == *h && p.id != b.owner.id),
            Subject::Role(r) => b.access.roles.contains(r),
            Subject::Group(g) => b.access.groups.contains(g),
        };
        if !exists || !b.mine {
            return vec![];
        }
        let (name, subject) = (name.clone(), subject.clone());
        vec![
            super::context::Item::new(messages::desktop_keys_revoke(), move |s, tx| {
                s.keys_submit(
                    KeysEdit::Revoke {
                        bundle: name.clone(),
                        from: subject.clone(),
                    },
                    Action::Write,
                    tx,
                )
            })
            .identified(button_id.clone())
            .disabled(s.pending.is_some())
            .danger(),
        ]
    })
}

fn access(state: &State, bundle: &Bundle, me: &str) -> El {
    let Some(overview) = state.keys.overview() else { return el() };
    let mut list = col().w_full().gap(2.0);
    list = list.child(row().w_full().min_h(36.0).center_y()
        .child(label(messages::desktop_keys_owner(person_name(&bundle.owner, me)), BODY, text_1()).grow(1.0).truncate()));
    let mut rows: Vec<(String, String, Subject)> = Vec::new();
    for p in bundle.access.people.iter().filter(|p| p.id != bundle.owner.id) {
        rows.push((format!("person-{}", p.handle), person_name(p, me), Subject::Person(p.handle.clone())));
    }
    for role in &bundle.access.roles {
        rows.push((format!("role-{role}"), role_words(role), Subject::Role(role.clone())));
    }
    for group in &bundle.access.groups {
        let members = overview.groups.iter().find(|g| &g.name == group)
            .map(|g| g.members.iter().map(|h| format!("@{h}")).collect::<Vec<_>>().join(", ")).unwrap_or_default();
        rows.push((format!("group-{group}"), if members.is_empty() { messages::desktop_keys_group_caption(group) } else { messages::desktop_keys_group_members(group, members) }, Subject::Group(group.clone())));
    }
    let busy = state.pending.is_some();
    for (id, caption, subject) in rows {
        let actions = access_actions(bundle.name.clone(), subject, format!("key-revoke-{id}"));
        let entry = row().key(format!("key-access-{id}")).focusable(bundle.mine).w_full().min_h(36.0).gap(8.0).center_y()
            .child(label(&caption, BODY, text_1()).grow(1.0).truncate())
            .children(actions.buttons(state));
        list = list.child(actions.menu(entry));
    }
    if !bundle.mine {
        return list.child(label(messages::desktop_keys_can_change(&bundle.owner.name), META, text_3()));
    }
    let mut options: Vec<(String, String, Subject)> = overview.people.iter()
        .filter(|p| p.id != bundle.owner.id && !bundle.access.people.iter().any(|x| x.id == p.id))
        .map(|p| (format!("person-{}", p.handle), if p.name.is_empty() { format!("@{}", p.handle) } else { p.name.clone() }, Subject::Person(p.handle.clone())))
        .collect();
    options.extend(["member", "owner"].into_iter().filter(|r| !bundle.access.roles.iter().any(|x| x == r))
        .map(|r| (format!("role-{r}"), role_words(r), Subject::Role(r.into()))));
    options.extend(overview.groups.iter().filter(|g| !bundle.access.groups.contains(&g.name))
        .map(|g| (format!("group-{}", g.name), messages::desktop_keys_group(&g.name), Subject::Group(g.name.clone()))));
    if options.is_empty() {
        return list;
    }
    list = list.child(row().pt(4.0).child(ghost("key-give", messages::desktop_keys_give_access(), Some(&icons::PLUS), |s, _| s.keys.giving = !s.keys.giving).disabled(busy)));
    if state.keys.giving {
        let mut choices = row().key("key-give-choices").w_full().gap(6.0).flex_wrap();
        for (id, caption, subject) in options {
            let name = bundle.name.clone();
            choices = choices.child(ghost(&format!("key-give-{id}"), &caption, None, move |s, tx| {
                s.keys.giving = false;
                s.keys_submit(KeysEdit::Grant { bundle: name.clone(), to: subject.clone() }, Action::Write, tx)
            }));
        }
        list = list.child(choices);
    }
    list
}

/// Live grants on a key: who, which names, until when; end one early.
fn grant_actions(b: String, n: String, gid: String) -> super::context::Actions {
    super::context::Actions::new(move |s| {
        let Some(b) = s.keys.bundle(&b).filter(|b| b.keys.iter().any(|key| key.name == n)) else { return vec![] };
        let Some(g) = b
            .grants
            .iter()
            .find(|g| g.id == gid && g.names.contains(&n) && self::live(g))
        else {
            return vec![];
        };
        let mut items = Vec::new();
        if g.can_extend {
            let id = gid.clone();
            items.push(
                super::context::Item::new(messages::key_extensions_also_for(), move |s, _| {
                    s.keys.extending = (s.keys.extending.as_deref() != Some(&id)).then(|| id.clone());
                })
                .identified(format!("key-extend-{gid}"))
                .disabled(s.pending.is_some()),
            );
        }
        if b.mine || s.model.data.as_ref().is_some_and(|d| d.me.id == g.person.id) {
            let id = gid.clone();
            items.push(
                super::context::Item::new(messages::desktop_keys_end(), move |s, tx| {
                    s.keys_submit(KeysEdit::End { id: id.clone() }, Action::Write, tx)
                })
                .identified(format!("key-end-{gid}"))
                .disabled(s.pending.is_some())
                .danger(),
            );
        }
        items
    })
}

fn grants(state: &State, bundle: &Bundle, key: &keys::KeyRow, me: &str) -> El {
    let live: Vec<&Grant> = bundle.grants.iter().filter(|g| g.names.contains(&key.name) && live(g)).collect();
    let mut list = col().w_full().gap(2.0);
    if live.is_empty() {
        list = list.child(label(messages::desktop_keys_no_approvals(), BODY, text_3()));
    }
    for grant in live {
        let line = messages::desktop_keys_grant_summary(
            if grant.automatic { "automatic" } else { "manual" },
            if grant.fetched.is_empty() { "empty" } else { "some" },
            list_names(&grant.fetched),
            list_names(&grant.names),
            until(grant.until.as_deref().unwrap_or_default()),
        );
        let actions = grant_actions(bundle.name.clone(), key.name.clone(), grant.id.clone());
        let machine = crate::requests::key_machine_label(grant.machine.as_deref(), grant.connection_id.is_some());
        let release = row().key(format!("key-grant-{}", grant.id)).w_full().min_h(44.0).gap(10.0).center_y()
            .child(col().grow(1.0).min_w(0.0)
                .child(label(format!("{} · {machine}", grantee(grant, me)), BODY, text_1()).wrap())
                .child(label(line, META, text_3()).wrap()))
            .focusable(true)
            .children(actions.buttons(state));
        list = list.child(actions.menu(release));
        if grant.can_extend && state.keys.extending.as_deref() == Some(grant.id.as_str()) {
            list = list.child(extension_choices(state, grant));
        }
    }
    part(messages::desktop_keys_approvals(), Some(messages::desktop_keys_approval_description().into()), list)
}

fn extension_choices(state: &State, grant: &Grant) -> El {
    let mut list = col().w_full().gap(4.0);
    for target in state.keys.overview().into_iter().flat_map(|o| &o.extension_targets) {
        if !grant.extension_target_ids.contains(&target.id) {
            continue;
        }
        let caption = messages::key_extensions_agent_on_machine(&target.handle, &target.machine);
        let (id, connection) = (grant.id.clone(), target.id.clone());
        list = list.child(ghost(&format!("key-extend-{id}-{connection}"), &caption, None, move |s, tx| {
            s.keys.extending = None;
            s.keys_submit(KeysEdit::Extend { id: id.clone(), connection: connection.clone() }, Action::Write, tx)
        }).disabled(state.pending.is_some()));
    }
    list.child(label(messages::key_extensions_unknown_machine(), META, text_3()).wrap())
}

/// The retained older values; one comes back as the newest version.
fn version_actions(b: String, n: String, v: u32) -> super::context::Actions {
    super::context::Actions::new(move |s| {
        if !s
            .keys
            .bundle(&b)
            .is_some_and(|b| b.mine && b.keys.iter().any(|k| k.name == n && k.version != v))
            || !s
                .keys
                .versions
                .get(&(b.clone(), n.clone()))
                .and_then(|r| r.as_ref().ok())
                .is_some_and(|vs| vs.iter().any(|item| item.version == v))
        {
            return vec![];
        }
        let (b, n) = (b.clone(), n.clone());
        vec![
            super::context::Item::new(messages::desktop_keys_restore(), move |s, tx| {
                s.keys_submit(
                    KeysEdit::Restore {
                        bundle: b.clone(),
                        name: n.clone(),
                        version: v,
                    },
                    Action::Write,
                    tx,
                )
            })
            .identified(format!("key-restore-{v}"))
            .disabled(s.pending.is_some()),
        ]
    })
}

fn versions(state: &State, bundle: &Bundle, key: &keys::KeyRow) -> Option<El> {
    let list = state.keys.versions.get(&(bundle.name.clone(), key.name.clone()))?.as_ref().ok()?;
    let older: Vec<&Version> = list.iter().filter(|v| v.version != key.version).collect();
    if older.is_empty() {
        return None;
    }
    let mut rows = col().w_full().gap(2.0);
    for version in older {
        let v = version.version;
        let actions = version_actions(bundle.name.clone(), key.name.clone(), v);
        rows = rows.child(actions.menu(row().key(format!("key-version-{v}")).focusable(true).w_full().min_h(36.0).gap(8.0).center_y()
            .child(label(messages::desktop_keys_version(ago(Some(&version.created_at)).unwrap_or_default(), v), BODY, text_2()).grow(1.0))
            .children(actions.buttons(state))));
    }
    Some(part(messages::desktop_keys_previous_values(), Some(messages::desktop_keys_restore_help().into()), rows))
}

/// Move to another of my collections, or delete after a confirmation that names the loss.
fn manage(state: &State, bundle: &Bundle, key: &keys::KeyRow) -> El {
    let actions = key_actions(bundle, key);
    let busy = state.pending.is_some();
    let mut out = col().w_full().gap(10.0).pt(14.0).border_sides([1.0, 0.0, 0.0, 0.0], line());
    let mut moves = row().key("key-move").w_full().gap(6.0).center_y().flex_wrap().child(label(messages::desktop_keys_move_to(), META, text_2()));
    let mut has_moves = false;
    for target in state.keys.overview().into_iter().flat_map(|o| &o.bundles).filter(|b| move_destination(&state.keys, bundle, key, b)) {
        has_moves = true;
        moves = moves.child(actions.named_button(state, &format!("key-move-{}", target.name), &format!("move-{}", target.name), &bundle_label(target), None));
    }
    if has_moves { out = out.child(moves); }
    if !state.keys.erase {
        return out.child(row().w_full().justify_end().child(actions.button(state, "key-erase", messages::desktop_keys_delete_more(), Some(&icons::TRASH))));
    }
    let count = key.version.min(3);
    let grants: Vec<String> = bundle.grants.iter().filter(|g| g.names.contains(&key.name)).map(|g| format!("@{}", g.to.handle)).collect();
    let (b, n) = (bundle.name.clone(), key.name.clone());
    out.child(tile(col().key("key-erase-confirm").role("alertdialog").label(messages::desktop_keys_confirm_delete(&key.name)).w_full().padding(14.0).gap(8.0).radius(16.0))
        .child(label(messages::desktop_keys_confirm_delete(&key.name), TITLE, text_1()))
        .child(label(messages::desktop_keys_delete_versions_warning(if count == 1 { messages::desktop_keys_single_version().to_string() } else { messages::desktop_keys_all_versions(count) }), BODY, text_2()).wrap())
        .child(label(messages::desktop_keys_delete_agents_warning(if grants.is_empty() { String::new() } else { messages::desktop_keys_including_approval(grants.join(", ")) }, &key.name), BODY, text_2()).wrap())
        .child(label(messages::desktop_keys_delete_reader_warning(), BODY, text_2()).wrap())
        .child(row().w_full().gap(8.0).justify_end()
            .child(ghost("key-erase-cancel", messages::desktop_keys_cancel(), None, |s, _| s.keys.erase = false))
            .child(ghost("key-erase-confirm-button", &messages::desktop_keys_delete(&key.name), Some(&icons::TRASH), move |s, tx| {
                s.keys_submit(KeysEdit::Erase { bundle: b.clone(), name: n.clone() }, Action::Erased, tx)
            }).disabled(busy))))
}

fn bundle_sheet(state: &State, bundle: &Bundle, me: &str) -> El {
    let lede = if bundle.personal {
        messages::desktop_keys_personal_description().to_string()
    } else if bundle.owner.id == me {
        messages::desktop_keys_personal_title().into()
    } else {
        messages::desktop_keys_collection_owner(person_name(&bundle.owner, me))
    };
    let mut sheet = col().w_full().gap(14.0).child(label(lede, META, text_2()))
        .children(state.keys.error.as_deref().map(error_line));
    if !bundle.personal {
        sheet = sheet.child(part(messages::desktop_keys_purpose(), None, if bundle.mine {
            row().w_full().gap(8.0).center_y()
                .child(input(&state.keys.purpose, "key-purpose", messages::desktop_keys_collection_purpose(), messages::desktop_keys_purpose_example())
                    .max_len(crate::text_limits::KEY_PURPOSE).on_edit(|s: &mut State| &mut s.keys.purpose).on_submit(|s: &mut State, tx| s.save_purpose(tx)).grow(1.0))
                .child(ghost("key-purpose-save", messages::settings_save(), None, |s, tx| s.save_purpose(tx))
                    .disabled(state.keys.purpose.text.trim() == bundle.purpose || state.keys.purpose.text.trim().is_empty()))
        } else {
            label(if bundle.purpose.is_empty() { messages::desktop_keys_no_description() } else { &bundle.purpose }, BODY, text_2()).wrap()
        }));
        sheet = sheet.child(part(messages::desktop_keys_collection_access(),
            Some(messages::desktop_keys_access_details(access_words(bundle, me).join(", "))),
            access(state, bundle, me)));
        if bundle.mine {
            let (name, on) = (bundle.name.clone(), bundle.always_ask);
            sheet = sheet.child(row().w_full().gap(10.0).pt(14.0).border_sides([1.0, 0.0, 0.0, 0.0], line())
                .child(col().grow(1.0).min_w(0.0)
                    .child(label(messages::desktop_keys_always_ask(), BODY, text_1()))
                    .child(label(messages::desktop_keys_always_ask_help(), META, text_3()).wrap()))
                .child(super::time::checkbox("key-always-ask", if on { messages::desktop_keys_on() } else { messages::desktop_keys_off() }, on, move |s, tx| {
                    s.keys_submit(KeysEdit::AlwaysAsk { bundle: name.clone(), on: !on }, Action::Write, tx)
                })));
        }
    }
    let mut list = col().w_full().gap(2.0);
    if bundle.keys.is_empty() {
        list = list.child(label(messages::desktop_keys_empty_collection(), BODY, text_3()));
    }
    for key in &bundle.keys {
        list = list.child(key_menu(
            row()
                .key(format!("key-sheet-row-{}", key.name))
                .role("button")
                .label(&key.name)
                .focusable(true)
                .press_on_return()
                .w_full()
                .min_h(36.0)
                .px(8.0)
                .center_y()
                .radius(10.0)
                .hover_fill(fill_1())
                .child(label(&key.name, MONO, text_1()).wrap()),
            bundle,
            key,
        ));
    }
    sheet.child(part(messages::desktop_keys_key(), None, list))
}

fn add_form(state: &State, form: &AddForm) -> El {
    let (into, _) = state.add_target();
    let holds = |name: &str| into.is_some_and(|b| b.keys.iter().any(|k| k.name == name));
    let mut body = col().w_full().gap(14.0)
        .child(label(messages::desktop_keys_entry_help(), META, text_2()).wrap());
    match &form.block {
        Some(block) => {
            let mut list = col().key("key-add-block").w_full().gap(2.0);
            for (name, _) in &block.entries {
                let mut line = row().key(format!("key-add-entry-{name}")).w_full().min_h(36.0).gap(10.0).center_y()
                    .child(label(name, MONO, text_1()).grow(1.0).min_w(0.0).wrap());
                line = if holds(name) {
                    let n = name.clone();
                    line.child(super::time::checkbox(&format!("key-add-replace-{name}"), messages::desktop_keys_replace_existing(), block.replace.contains(name), move |s, _| {
                        if let Some(Block { replace, .. }) = s.keys.add.as_mut().and_then(|f| f.block.as_mut()) {
                            if let Some(at) = replace.iter().position(|x| x == &n) { replace.remove(at); } else { replace.push(n.clone()); }
                        }
                    }))
                } else {
                    line.child(label(messages::desktop_keys_new_entry(), META, minze()))
                };
                list = list.child(line);
            }
            body = body
                .child(label(match block.entries.len() {
                    0 => messages::desktop_keys_no_values().to_string(),
                    1 => messages::desktop_keys_names_found_one().to_string(),
                    n => messages::desktop_keys_names_found(n),
                }, BODY, text_2()))
                .children((!block.entries.is_empty()).then(|| well(list.padding(10.0)).radius(14.0)))
                .children((!block.empty.is_empty()).then(|| label(messages::desktop_keys_skip_empty(block.empty.join(", ")), META, text_3()).wrap()))
                .children((!block.invalid.is_empty()).then(|| label(messages::desktop_keys_skip_invalid(block.invalid.join(", ")), META, text_3()).wrap()))
                .child(row().child(ghost("key-add-single", messages::desktop_keys_single_key(), None, |s, _| {
                    if let Some(form) = &mut s.keys.add { form.block = None; }
                })));
        }
        None => {
            let name = keys::normalize_name(&form.name.text);
            body = body
                .child(col().w_full().gap(6.0)
                    .child(label(messages::settings_name(), META_STRONG, text_2()))
                    .child(input(&form.name, "key-add-name", messages::settings_name(), "SPEECH_API_KEY").max_len(keys::NAME_MAX)
                        .on_edit(|s: &mut State| &mut s.keys.add.as_mut().unwrap().name)
                        .on_input_paste(|s: &mut State, content: &rune::ClipboardContent, _| s.paste_into_add(content.text(), true)))
                    .children((!name.is_empty() && holds(&name)).then(|| label(messages::desktop_keys_already_exists(name), META, text_3()))))
                .child(col().w_full().gap(6.0)
                    .child(label(messages::desktop_keys_value(), META_STRONG, text_2()))
                    .child(well(text_input(&form.value, MONO).key("key-add-value").label(messages::desktop_keys_value()).single_line().secure()
                        .w_full().h(44.0).px(14.0).py(11.0).radius(12.0).color(text_1()).max_len(crate::text_limits::CREDENTIAL)
                        .on_edit(|s: &mut State| &mut s.keys.add.as_mut().unwrap().value)
                        .on_input_paste(|s: &mut State, content: &rune::ClipboardContent, _| s.paste_into_add(content.text(), false))
                        .on_submit(|s: &mut State, tx| s.save_add_keys(tx)))
                        .placeholder(messages::desktop_keys_paste_value(), text_3()))
                    .child(label(messages::desktop_keys_storage_description(), META, text_3()).wrap()));
        }
    }
    let mut targets = row().key("key-add-where").w_full().gap(6.0).flex_wrap();
    let mut choices = vec![(Target::Personal, messages::desktop_keys_private().to_string())];
    if let Some(overview) = state.keys.overview() {
        choices.extend(overview.bundles.iter().filter(|b| b.mine && !b.personal).map(|b| (Target::Bundle(b.name.clone()), messages::desktop_keys_collection_name(&b.name))));
    }
    choices.push((Target::New, messages::desktop_keys_new_team_collection().into()));
    for (index, (target, caption)) in choices.into_iter().enumerate() {
        let selected = form.target == target;
        let pick = target.clone();
        targets = targets.child(ghost(&format!("key-add-target-{index}"), &caption, selected.then_some(&icons::CHECK), move |s, tx| {
            if let Some(form) = &mut s.keys.add {
                form.target = pick.clone();
                    form.error = None;
            }
            if pick == Target::New { tx.focus("key-add-fresh", true); }
        }).a11y_selected(selected));
    }
    let hint = match &form.target {
        Target::Personal => messages::desktop_keys_share_later().to_string(),
        Target::New => messages::desktop_keys_share_collection().into(),
        Target::Bundle(name) => messages::desktop_keys_has_collection_access(name),
    };
    body = body.child(col().w_full().gap(6.0).child(label(messages::desktop_keys_where(), META_STRONG, text_2())).child(targets).child(label(hint, META, text_3()).wrap()));
    if form.target == Target::New {
        body = body.child(row().w_full().gap(8.0)
            .child(input(&form.fresh, "key-add-fresh", messages::desktop_keys_new_collection_name(), messages::desktop_keys_name_example()).max_len(crate::text_limits::SLUG)
                .on_edit(|s: &mut State| &mut s.keys.add.as_mut().unwrap().fresh).w(200.0))
            .child(input(&form.fresh_purpose, "key-add-fresh-purpose", messages::desktop_keys_new_collection_purpose(), messages::desktop_keys_purpose_example()).max_len(crate::text_limits::KEY_PURPOSE)
                .on_edit(|s: &mut State| &mut s.keys.add.as_mut().unwrap().fresh_purpose).grow(1.0)));
    }
    if form.save.is_some() {
        body = body.inert();
    }
    let ready = form.save.is_some() || match &form.block {
        Some(block) => block.entries.iter().any(|(n, _)| !holds(n) || block.replace.contains(n)),
        None => !form.name.text.trim().is_empty() && !form.value.text.is_empty(),
    };
    let count = form.block.as_ref().map(|b| b.entries.iter().filter(|(n, _)| !holds(n) || b.replace.contains(n)).count());
    col().w_full().gap(14.0).child(body).children(form.error.as_deref().map(error_line))
        .child(row().w_full().justify_end().child(
            ghost("key-add-save", &count.map_or_else(|| messages::settings_save().to_string(), |n| messages::desktop_keys_save_count(n)), None, |s, tx| s.save_add_keys(tx))
                .disabled(!ready || state.pending.is_some()),
        ))
}

// ---------------------------------------------------------------------------
// Scenes
// ---------------------------------------------------------------------------

pub mod scenes {
    use super::*;
    use crate::api::Api;

    /// The made-up team of the Inbox scenes, then the key page with its demo collections.
    pub fn page(state: &mut State) {
        if let Some(mock) = &mut state.mock {
            crate::mock::inbox::fragen(mock);
            mock.keys = crate::mock::keys::MockKeys::seed(&mock.data.me);
            if let Ok(snapshot) = mock.snapshot() {
                state.model.replace(snapshot);
            }
        }
        state.show(Screen::Keys, &mut Tx::default());
    }

    pub fn pending_write(state: &mut State) {
        page(state);
        // Headless fixture: an unrelated write has been sent but has not replied.
        state.pending = Some(crate::Pending {
            before: None, submitted: Submitted::None, finish_sound: None, caption: None,
        });
    }

    pub fn key(state: &mut State) {
        page(state);
        state.open_key("lantern-test", "LANTERN_TEST_TOKEN", &mut Tx::default());
    }

    pub fn bundle(state: &mut State) {
        page(state);
        state.open_key_bundle("lantern-test", &mut Tx::default());
    }

    pub fn add(state: &mut State) {
        page(state);
        state.open_add_keys(&mut Tx::default());
    }

    /// A pasted `.env` block with made-up names; its values are never drawn.
    pub fn env(state: &mut State) {
        add(state);
        if let Some(form) = &mut state.keys.add {
            form.target = Target::Bundle("lantern-test".into());
        }
        state.paste_into_add(messages::desktop_keys_mock_dotenv(), true);
    }

    /// A workspace with ~80 invented collections and ~900 invented keys (compact collapsible list).
    pub fn many(state: &mut State) {
        if let Some(mock) = &mut state.mock {
            crate::mock::inbox::fragen(mock);
            mock.keys = crate::mock::keys::MockKeys::seed_many(&mock.data.me);
            if let Ok(snapshot) = mock.snapshot() {
                state.model.replace(snapshot);
            }
        }
        state.show(Screen::Keys, &mut Tx::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grant_ends_at_the_servers_time_in_either_format() {
        let ended = Grant { until: Some("2020-01-01 05:17:55.765+00".into()), ..Grant::default() };
        let running = Grant { until: Some((chrono::Utc::now() + chrono::TimeDelta::minutes(30)).format("%Y-%m-%d %H:%M:%S%.3f+00").to_string()), ..Grant::default() };
        let rfc = Grant { until: Some((chrono::Utc::now() + chrono::TimeDelta::minutes(30)).to_rfc3339()), ..Grant::default() };
        assert!(!live(&ended));
        assert!(live(&running) && live(&rfc));
        assert_eq!(until("2020-01-01 05:17:55.765+00"), chrono::DateTime::parse_from_rfc3339("2020-01-01T05:17:55+00:00").unwrap()
            .with_timezone(&chrono::Local).format("%-d.%-m., %H:%M").to_string());
    }

    #[test]
    fn search_matches_collection_purpose_key_and_alias() {
        let mut orchard = Bundle {
            name: "orchard-dev".into(),
            purpose: "Orchard lokal starten".into(),
            keys: vec![
                keys::KeyRow { name: "DATABASE_URL".into(), services: vec!["db".into()], version: 1, changed_at: None },
                keys::KeyRow { name: "STRIPE_SECRET_KEY".into(), services: Vec::new(), version: 1, changed_at: None },
            ],
            ..Bundle::default()
        };
        let personal = Bundle {
            name: "personal".into(),
            personal: true,
            keys: vec![keys::KeyRow { name: "KARTEN_API_KEY".into(), services: vec!["karten".into()], version: 1, changed_at: None }],
            ..Bundle::default()
        };
        // Collection name keeps all keys
        let (keys, header) = match_bundle(&orchard, "orchard").unwrap();
        assert!(header && keys.len() == 2);
        // Purpose keeps all keys
        let (keys, header) = match_bundle(&orchard, "lokal").unwrap();
        assert!(header && keys.len() == 2);
        // Key name narrows to matching key
        let (keys, header) = match_bundle(&orchard, "stripe").unwrap();
        assert!(!header && keys.len() == 1 && keys[0].name == "STRIPE_SECRET_KEY");
        // Service alias narrows to matching key
        let (keys, header) = match_bundle(&orchard, "db").unwrap();
        assert!(!header && keys.len() == 1 && keys[0].name == "DATABASE_URL");
        // Multi-term AND narrows across collection + alias
        let (keys, header) = match_bundle(&orchard, "orchard db").unwrap();
        assert!(!header && keys.len() == 1 && keys[0].name == "DATABASE_URL");
        // Personal matches both "personal" and German label
        assert!(match_bundle(&personal, "personal").is_some());
        assert!(match_bundle(&personal, "Nur für dich").is_some());
        // Alias on personal
        let (keys, header) = match_bundle(&personal, "karten").unwrap();
        assert!(!header && keys.len() == 1 && keys[0].name == "KARTEN_API_KEY");
        // No match
        assert!(match_bundle(&orchard, "gibt-es-nicht").is_none());
        orchard.purpose.clear();
        assert!(match_bundle(&orchard, "lokal").is_none());
    }
}


#[cfg(test)]
mod save_tests {
    use super::*;

    #[test]
    fn a_collection_change_cannot_redirect_the_remaining_key_writes() {
        let mut state = State::new();
        state.open_add_keys(&mut Tx::default());
        assert!(state.paste_into_add("FIXTURE_KEY=fixture-only\nSECOND_FIXTURE=fixture-only", true));
        let form = state.keys.add.as_mut().unwrap();
        form.target = Target::New;
        form.fresh.text = "fixture-collection".into();
        let mut save = state.plan_add_keys(state.keys.add.as_ref().unwrap()).unwrap();
        assert!(matches!(save.remaining.pop_front(), Some((_, KeysEdit::Create { bundle, .. }))
            if bundle == "fixture-collection"));
        state.keys.add.as_mut().unwrap().target = Target::Personal;
        state.keys.add.as_mut().unwrap().block.as_mut().unwrap().entries.clear();
        assert!(matches!(save.remaining.pop_front(), Some((_, KeysEdit::Import { bundle, entries, overwrite: false }))
            if bundle == "fixture-collection" && entries.iter().map(|(name, _)| name.as_str())
                .eq(["FIXTURE_KEY", "SECOND_FIXTURE"])));
    }
}

#[test]
fn sheet_actions_follow_live_grant_permissions_access_and_versions() {
    use crate::{api::Api, mock::Mock};
    let mut state = State::new();
    let mut mock = Mock::new();
    state.model.replace(mock.snapshot().unwrap());
    state.mock = Some(mock);
    scenes::key(&mut state);
    let b = "lantern-test";
    let n = "LANTERN_TEST_TOKEN";
    let bundle = state.keys.bundle(b).unwrap();
    let key = key_actions(bundle, bundle.keys.iter().find(|k| k.name == n).unwrap());
    assert!(key.available(&state, "move-personal"));
    state.pending = Some(crate::Pending { before: None, submitted: Submitted::None, caption: None, finish_sound: None });
    assert!(!key.available(&state, "move-personal"));
    state.pending = None;
    state.keys.add = Some(AddForm {
        save: Some(AddSave {
            bundle: "personal".into(), single: None, remaining: Default::default(), done: Vec::new(),
        }),
        ..AddForm::default()
    });
    assert!(!key.available(&state, "move-personal"));
    state.keys.add = None;
    let grant = grant_actions(b.into(), n.into(), "grant-1".into());
    let access = access_actions(b.into(), Subject::Group("werkstatt".into()), "revoke".into());
    let version = version_actions(b.into(), n.into(), 1);
    let set_permissions = |s: &mut State, mine, extend| {
        let bundle = s.keys.overview.as_mut().unwrap().as_mut().unwrap().bundles.iter_mut().find(|item| item.name == b).unwrap();
        bundle.mine = mine;
        bundle.grants[0].person.id = "other".into();
        bundle.grants[0].can_extend = extend;
    };
    set_permissions(&mut state, true, true);
    for (actions, id) in [(&grant, "key-extend-grant-1"), (&grant, "key-end-grant-1"), (&access, "revoke"), (&version, "key-restore-1")] {
        assert!(actions.available(&state, id), "{id}");
    }
    let extend = grant.handler("key-extend-grant-1");
    set_permissions(&mut state, false, false);
    extend(&mut state, &mut Tx::default());
    assert!(state.keys.extending.is_none());
    for (actions, id) in [(&grant, "key-extend-grant-1"), (&grant, "key-end-grant-1"), (&access, "revoke"), (&version, "key-restore-1")] {
        assert!(!actions.available(&state, id), "{id}");
    }
}
