use crate::i18n::messages;
use super::*;
use crate::{
    Submitted,
    api::{
        Edit, Loaded, Page, Result, Task,
        asse::{
            self, AsseEdit, AsseLoaded, AssePage, Asset, AssetDetail, AssetOverview,
            PortfolioMap, ProjectAssetSummary, Routine, RoutineRun, Win, asset_state_label,
            category_label, format_day, format_number, short_title, states_for_kind,
        },
    },
};
use rune::ScrollSpec;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

pub fn asse_meta() -> &'static str {
    messages::desktop_asse_meta()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Overview,
    Produkte,
    Kontakte,
    Hebel,
    Erfolge,
}

impl Tab {
    pub fn key(self) -> &'static str {
        match self {
            Self::Overview => "ueberblick",
            Self::Produkte => "produkte",
            Self::Kontakte => "kontakte",
            Self::Hebel => "hebel",
            Self::Erfolge => "erfolge",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "ueberblick" | "overview" | "" => Self::Overview,
            "produkte" => Self::Produkte,
            "kontakte" => Self::Kontakte,
            "hebel" => Self::Hebel,
            "erfolge" => Self::Erfolge,
            // The web dropped the map; an old link lands on the overview, as it does there.
            "karte" | "matrix" => Self::Overview,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Overview => messages::nav_group_overview(),
            Self::Produkte => messages::labels_tier_products(),
            Self::Kontakte => messages::desktop_asse_contacts(),
            Self::Hebel => messages::desktop_asse_lever(),
            Self::Erfolge => messages::desktop_asse_wins(),
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Overview => {
                messages::desktop_asse_overview_description()
            }
            Self::Produkte => {
                messages::desktop_asse_products_hint()
            }
            Self::Kontakte => {
                messages::desktop_asse_contacts_hint()
            }
            Self::Hebel => messages::desktop_asse_lever_matrix_hint(),
            Self::Erfolge => messages::desktop_asse_wins_hint(),
        }
    }

    pub fn kind(self) -> Option<&'static str> {
        match self {
            Self::Produkte => Some("produkt"),
            Self::Kontakte => Some("kontakt"),
            Self::Hebel => Some("hebel"),
            _ => None,
        }
    }

    /// The views a person uses every day, as `asseTabs` in apps/web/src/shell/views.ts.
    pub const TABS: [Tab; 3] = [Tab::Overview, Tab::Kontakte, Tab::Erfolge];
    /// The views behind "Mehr Ansichten", as `asseMoreViews`.
    pub const MORE: [Tab; 2] = [Tab::Produkte, Tab::Hebel];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortCol {
    #[default]
    Title,
    State,
    Value,
    Effort,
    Confidence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormRev {
    pub id: u64,
    pub hash: u64,
}

fn hash_fields(build: impl FnOnce(&mut DefaultHasher)) -> u64 {
    let mut hasher = DefaultHasher::new();
    build(&mut hasher);
    hasher.finish()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ListKey {
    pub kind: String,
    pub status: Option<String>,
    pub query: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WinsKey {
    pub kind: Option<String>,
    pub of: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Action {
    AssetCreated { kind: String, form: FormRev },
    AssetUpdated(FormRev, [String; 8]),
    AssetRated,
    AssetArchived { kind: String, id: String, form: FormRev },
    MetricAdded(FormRev),
    LinkAdded(FormRev),
    LinkRemoved,
    WinAdded(FormRev, [String; 2]),
    WinUpdated(Option<(FormRev, [String; 2])>),
    WinRemoved { form: FormRev },
    RoutineSaved(FormRev, [String; 4]),
    RoutineToggled,
    RoutineRan,
    RoutineRemoved { form: FormRev },
}

#[derive(Clone, Debug)]
pub(super) enum AssePick {
    ListStatus,
    WinFilterKind,
    WinFilterOf,
    AssetStatus,
    AssetProject,
    ConnectFrom,
    ConnectTo,
    WinKind,
    WinOf,
    WinContact,
    RoutineProject,
    RoutineAssignee,
    RoutineWeight,
    RoutineLever,
}

pub(super) struct InlineAdd {
    pub form_id: u64,
    pub title: TextEdit,
}

impl InlineAdd {
    pub fn rev(&self) -> FormRev {
        FormRev {
            id: self.form_id,
            hash: hash_fields(|h| self.title.text.hash(h)),
        }
    }
}

pub(super) struct AssetEditForm {
    pub(super) baseline: [String; 8],
    pub form_id: u64,
    pub id: String,
    pub kind: String,
    pub title: TextEdit,
    pub summary: TextEdit,
    pub status: Option<String>,
    pub project: Option<String>,
    pub relationship: TextEdit,
    pub use_for: TextEdit,
    pub last_contact: TextEdit,
    pub expected_effect: TextEdit,
    pub value: u8,
    pub effort: u8,
    pub confidence: u8,
    pub tags: TextEdit,
    pub notes: TextEdit,
    pub error: Option<String>,
}

impl AssetEditForm {
    pub(super) fn values(&self) -> [&str; 8] {
        [&self.title.text, &self.summary.text, &self.relationship.text, &self.use_for.text,
            &self.last_contact.text, &self.expected_effect.text, &self.tags.text, &self.notes.text]
    }

    pub fn rev(&self) -> FormRev {
        FormRev {
            id: self.form_id,
            hash: hash_fields(|h| {
                self.id.hash(h);
                self.title.text.hash(h);
                self.summary.text.hash(h);
                self.status.hash(h);
                self.project.hash(h);
                self.relationship.text.hash(h);
                self.use_for.text.hash(h);
                self.last_contact.text.hash(h);
                self.expected_effect.text.hash(h);
                self.value.hash(h);
                self.effort.hash(h);
                self.confidence.hash(h);
                self.tags.text.hash(h);
                self.notes.text.hash(h);
            }),
        }
    }
}

pub(super) struct MetricForm {
    pub form_id: u64,
    pub label: TextEdit,
    pub value: TextEdit,
    pub date: TextEdit,
    pub error: Option<String>,
}

impl MetricForm {
    pub fn rev(&self) -> FormRev {
        FormRev {
            id: self.form_id,
            hash: hash_fields(|h| {
                self.label.text.hash(h);
                self.value.text.hash(h);
                self.date.text.hash(h);
            }),
        }
    }
}

pub(super) struct ConnectForm {
    pub form_id: u64,
    pub from: String,
    pub to: String,
    pub fixed_from: bool,
    pub label: TextEdit,
    pub note: TextEdit,
    pub error: Option<String>,
}

impl ConnectForm {
    pub fn rev(&self) -> FormRev {
        FormRev {
            id: self.form_id,
            hash: hash_fields(|h| {
                self.from.hash(h);
                self.to.hash(h);
                self.label.text.hash(h);
                self.note.text.hash(h);
            }),
        }
    }
}

pub(super) struct WinForm {
    pub(super) baseline: [String; 2],
    pub form_id: u64,
    pub id: Option<String>,
    pub sentence: TextEdit,
    pub kind: String,
    pub at: TextEdit,
    pub of: Option<String>,
    pub contact_id: Option<String>,
    pub contact_fallback: Option<String>,
    pub show_details: bool,
    pub error: Option<String>,
}

impl WinForm {
    pub(super) fn values(&self) -> [&str; 2] {
        [&self.sentence.text, &self.at.text]
    }

    pub fn rev(&self) -> FormRev {
        FormRev {
            id: self.form_id,
            hash: hash_fields(|h| {
                self.id.hash(h);
                self.sentence.text.hash(h);
                self.kind.hash(h);
                self.at.text.hash(h);
                self.of.hash(h);
                self.contact_id.hash(h);
            }),
        }
    }
}

pub(super) struct RoutineForm {
    pub(super) baseline: [String; 4],
    pub form_id: u64,
    pub id: Option<String>,
    pub scoped_asset: Option<String>,
    pub title: TextEdit,
    pub body: TextEdit,
    pub project: String,
    pub assignee: String,
    pub weight: String,
    pub asset_id: Option<String>,
    pub time: TextEdit,
    pub every_weeks: TextEdit,
    pub weekdays: [bool; 7],
    pub error: Option<String>,
}

impl RoutineForm {
    pub(super) fn values(&self) -> [&str; 4] {
        [&self.title.text, &self.body.text, &self.time.text, &self.every_weeks.text]
    }

    fn has_draft(&self) -> bool {
        crate::draft_changed(
            Some(self.values()),
            self.baseline.each_ref().map(String::as_str),
        )
    }

    pub fn rev(&self) -> FormRev {
        FormRev {
            id: self.form_id,
            hash: hash_fields(|h| {
                self.id.hash(h);
                self.scoped_asset.hash(h);
                self.title.text.hash(h);
                self.body.text.hash(h);
                self.project.hash(h);
                self.assignee.hash(h);
                self.weight.hash(h);
                self.asset_id.hash(h);
                self.time.text.hash(h);
                self.every_weeks.text.hash(h);
                self.weekdays.hash(h);
            }),
        }
    }
}

pub struct Asse {
    pub tab: Tab,
    pub(super) form_seq: u64,
    pub(super) overview: Option<Result<AssetOverview>>,
    pub(super) map: Option<Result<PortfolioMap>>,
    pub(super) list: Option<(ListKey, Result<Vec<Asset>>)>,
    pub(super) wins: Option<(WinsKey, Result<Vec<Win>>)>,
    pub(super) routines: Option<Result<Vec<Routine>>>,
    pub(super) levers: Vec<Asset>,
    detail_control: Option<AssetControl>,
    pub(super) detail_id: Option<String>,
    pub(super) detail: Option<Result<Box<AssetDetail>>>,
    pub(super) detail_routines: Option<Result<Vec<Routine>>>,
    pub(super) routine_runs: BTreeMap<String, Result<Vec<RoutineRun>>>,
    pub(super) expanded_runs: BTreeSet<String>,
    pub(super) project_assets: BTreeMap<String, Vec<ProjectAssetSummary>>,

    // List filters & sorting
    pub(super) search: TextEdit,
    pub(super) last_search: String,
    pub(super) status_filter: Option<String>,
    pub(super) sort_col: SortCol,
    pub(super) sort_asc: bool,
    pub(super) matrix: bool,
    pub(super) matrix_cell: Option<(u8, u8)>,
    pub(super) inline_add: Option<InlineAdd>,
    pub(super) inline_error: Option<String>,

    // Detail forms & toggles
    pub(super) editing: Option<AssetEditForm>,
    pub(super) metric_form: Option<MetricForm>,
    pub(super) expanded_metrics: BTreeSet<String>,

    /// The "Mehr Ansichten" menu under the view switch is open.
    pub(super) more_open: bool,
    /// Heute shows the routines instead of the day's tasks (the web's `/?routinen=true`).
    pub heute_routines: bool,

    // Wins filters & capture modal
    pub(super) win_kind_filter: Option<String>,
    pub(super) win_of_filter: Option<String>,
    pub(super) win_focus: Option<String>,
    pub(super) pending_win_scroll: Option<String>,
    /// An unfiltered wall response arrived after the pending scroll target was set.
    pub(super) win_scroll_fresh: bool,
    pub(super) expanded_evidence: BTreeSet<String>,
    pub(super) win_capture: Option<WinForm>,

    // Routines form
    pub(super) routine_form: Option<RoutineForm>,

    // Connections modal
    pub(super) connect: Option<ConnectForm>,

    // Local picker sheet
    pub(super) pick: Option<AssePick>,
}

impl Default for Asse {
    fn default() -> Self {
        Self {
            tab: Tab::Overview,
            form_seq: 0,
            overview: None,
            map: None,
            list: None,
            wins: None,
            routines: None,
            levers: Vec::new(),
            detail_control: None,
            detail_id: None,
            detail: None,
            detail_routines: None,
            routine_runs: BTreeMap::new(),
            expanded_runs: BTreeSet::new(),
            project_assets: BTreeMap::new(),
            search: TextEdit::default(),
            last_search: String::new(),
            status_filter: None,
            sort_col: SortCol::Title,
            sort_asc: true,
            matrix: false,
            matrix_cell: None,
            inline_add: None,
            inline_error: None,
            editing: None,
            metric_form: None,
            expanded_metrics: BTreeSet::new(),
            more_open: false,
            heute_routines: false,
            win_kind_filter: None,
            win_of_filter: None,
            win_focus: None,
            pending_win_scroll: None,
            win_scroll_fresh: false,
            expanded_evidence: BTreeSet::new(),
            win_capture: None,
            routine_form: None,
            connect: None,
            pick: None,
        }
    }
}

impl Asse {
    pub(super) fn next_form_id(&mut self) -> u64 {
        self.form_seq += 1;
        self.form_seq
    }
}

impl State {
    pub(super) fn current_list_key(&self) -> Option<ListKey> {
        let kind = self.asse.tab.kind()?;
        let query = self.asse.search.text.trim().to_string();
        Some(ListKey {
            kind: kind.into(),
            status: self.asse.status_filter.clone(),
            query: (!query.is_empty()).then_some(query),
        })
    }

    pub(super) fn current_wins_key(&self) -> WinsKey {
        WinsKey {
            kind: self.asse.win_kind_filter.clone(),
            of: self.asse.win_of_filter.clone(),
        }
    }

    /// The cached list, only when it answers the kind and status on screen now. A pending
    /// search keeps the previous rows while typing (as the web list does); another kind or
    /// status filter shows the loading state instead of rows that belong to it.
    pub(super) fn visible_asset_list(&self, kind: &str) -> Option<&Result<Vec<Asset>>> {
        let current = self.current_list_key()?;
        self.asse
            .list
            .as_ref()
            .filter(|(k, _)| k.kind == kind && k.kind == current.kind && k.status == current.status)
            .map(|(_, res)| res)
    }

    /// The cached wall, only when it answers the filters on screen now.
    pub(super) fn visible_wins(&self) -> Option<&Result<Vec<Win>>> {
        let current = self.current_wins_key();
        self.asse.wins.as_ref().filter(|(k, _)| *k == current).map(|(_, res)| res)
    }

    pub fn asse_overlay_open(&self) -> bool {
        self.asse.pick.is_some()
            || self.asse.win_capture.is_some()
            || self.asse.connect.is_some()
            || self.asse.detail_id.is_some()
    }

    pub fn asse_path(&self) -> String {
        let mut params = Vec::new();
        if self.asse.tab != Tab::Overview {
            params.push(format!("tab={}", self.asse.tab.key()));
        }
        if let Some(id) = &self.asse.detail_id {
            params.push(format!("ass={id}"));
        } else if let Some(win) = &self.asse.win_focus {
            params.push(format!("erfolg={win}"));
        }
        if params.is_empty() {
            "/asse".into()
        } else {
            format!("/asse?{}", params.join("&"))
        }
    }

    pub fn load_asse_active(&mut self) {
        if !self.area_on("asse") {
            return;
        }
        self.load(Page::Asse(AssePage::Map));
        match self.asse.tab {
            Tab::Overview => self.load(Page::Asse(AssePage::Overview)),
            Tab::Produkte | Tab::Kontakte | Tab::Hebel => self.load_asse_list(),
            Tab::Erfolge => self.load_asse_wins(),
        }
        if let Some(id) = self.asse.detail_id.clone() {
            self.load(Page::Asse(AssePage::Detail(id.clone())));
            self.load(Page::Asse(AssePage::Routines(Some(id))));
        }
        self.refresh_expanded_routine_runs();
    }

    pub(super) fn refresh_expanded_routine_runs(&mut self) {
        if self.asse.expanded_runs.is_empty() {
            return;
        }
        let ids: Vec<String> = if self.heute_routines_shown() {
            self.asse.expanded_runs.iter().cloned().collect()
        } else if self.asse.detail_id.is_some() {
            match self.asse.detail_routines.as_ref().and_then(|r| r.as_ref().ok()) {
                Some(list) => list
                    .iter()
                    .filter(|r| self.asse.expanded_runs.contains(&r.id))
                    .map(|r| r.id.clone())
                    .collect(),
                None => Vec::new(),
            }
        } else {
            Vec::new()
        };
        for id in ids {
            self.load(Page::Asse(AssePage::RoutineRuns(id)));
        }
    }

    pub fn load_asse_list(&mut self) {
        let Some(key) = self.current_list_key() else {
            return;
        };
        self.asse.last_search = key.query.clone().unwrap_or_default();
        self.load(Page::Asse(AssePage::List {
            kind: key.kind,
            status: key.status,
            query: key.query,
        }));
    }

    pub fn load_asse_wins(&mut self) {
        self.load(Page::Asse(AssePage::Wins {
            kind: self.asse.win_kind_filter.clone(),
            of: self.asse.win_of_filter.clone(),
        }));
    }

    pub fn load_project_assets(&mut self) {
        if let Some(slug) = self.model.project.clone() {
            self.load(Page::Asse(AssePage::ProjectAssets(slug)));
        }
    }

    /// Heute with its routines (the web's `/?routinen=true`). Routines are not part of the
    /// Asse area: they stay when it is off, only the lever to file them under goes.
    pub fn show_heute_routines(&mut self, tx: &mut Tx) {
        if self.model.screen != Screen::Today {
            self.show(Screen::Today, tx);
        }
        self.close_asse_overlays();
        self.asse.heute_routines = true;
        self.load_heute_routines();
    }

    /// Back to the day's tasks ("Zu Heute").
    pub fn hide_heute_routines(&mut self) {
        self.asse.heute_routines = false;
        self.asse.routine_form = None;
    }

    pub fn heute_routines_shown(&self) -> bool {
        self.model.screen == Screen::Today && self.asse.heute_routines
    }

    pub fn load_heute_routines(&mut self) {
        if !self.heute_routines_shown() {
            return;
        }
        self.load(Page::Asse(AssePage::Routines(None)));
        if self.area_on("asse") {
            self.load(Page::Asse(AssePage::List { kind: "hebel".into(), status: None, query: None }));
        }
        self.refresh_expanded_routine_runs();
    }

    pub fn show_asse_tab(&mut self, tab: Tab, tx: &mut Tx) {
        let changed = self.asse.tab != tab;
        self.asse.tab = tab;
        if changed {
            self.asse.search.clear();
            self.asse.last_search.clear();
            self.asse.status_filter = None;
            self.asse.sort_col = SortCol::Title;
            self.asse.sort_asc = true;
            self.asse.matrix = false;
            self.asse.matrix_cell = None;
            self.asse.inline_add = None;
            self.asse.inline_error = None;
            self.asse.routine_form = None;
            self.asse.win_focus = None;
            self.asse.pending_win_scroll = None;
        }
        self.asse.more_open = false;
        self.load_asse_active();
        tx.scroll_to_instant("asse-scroll", 0.0, 0.0);
    }

    pub fn open_asse_deep(
        &mut self,
        tab: Option<Tab>,
        asset_id: Option<String>,
        win_id: Option<String>,
        tx: &mut Tx,
    ) {
        if !self.area_on("asse") {
            return;
        }
        self.show(Screen::Asse, tx);
        if let Some(tab) = tab {
            self.show_asse_tab(tab, tx);
        }
        if let Some(id) = asset_id {
            self.open_asset_detail(id, tx);
        }
        if let Some(win) = win_id {
            self.asse.win_kind_filter = None;
            self.asse.win_of_filter = None;
            // show_asse_tab always requests the wall again; the target stays pending until it is
            // found or that fresh response confirms it is absent.
            self.show_asse_tab(Tab::Erfolge, tx);
            self.asse.win_focus = Some(win.clone());
            self.asse.pending_win_scroll = Some(win);
            self.asse.win_scroll_fresh = false;
            self.flush_pending_win_scroll(tx);
        }
    }

    pub(super) fn flush_pending_win_scroll(&mut self, tx: &mut Tx) -> bool {
        if self.model.screen != Screen::Asse || self.asse.tab != Tab::Erfolge {
            return false;
        }
        if self.asse.pending_win_scroll.is_none() {
            return false;
        }
        let expected = WinsKey { kind: None, of: None };
        let Some((key, result)) = &self.asse.wins else {
            return false;
        };
        if *key != expected {
            return false;
        }
        let target = self.asse.pending_win_scroll.as_deref().unwrap();
        let found = result.as_ref().is_ok_and(|wins| wins.iter().any(|w| w.id == target));
        if found {
            let target = self.asse.pending_win_scroll.take().unwrap();
            tx.scroll_into_view(format!("asse-win-{target}"));
            return true;
        }
        if self.asse.win_scroll_fresh {
            // The fresh wall does not hold the target (or failed): stop waiting for it.
            self.asse.pending_win_scroll = None;
        }
        false
    }

    pub fn open_asset_detail(&mut self, id: String, tx: &mut Tx) {
        self.asse.detail_control = None;
        self.asse.detail_id = Some(id.clone());
        self.asse.detail = None;
        self.asse.detail_routines = None;
        self.asse.editing = None;
        self.asse.metric_form = None;
        self.asse.routine_form = None;
        self.asse.pick = None;
        self.load(Page::Asse(AssePage::Detail(id.clone())));
        self.load(Page::Asse(AssePage::Routines(Some(id))));
        if self.asse.map.is_none() {
            self.load(Page::Asse(AssePage::Map));
        }
        tx.focus("asse-detail-close", false);
    }

    fn show_asset_control(&mut self, id: &str, control: AssetControl, tx: &mut Tx) {
        if self.asse.detail_id.as_deref() != Some(id) {
            self.open_asset_detail(id.to_owned(), tx);
        }
        self.asse.detail_control = Some(control);
        self.apply_asset_control(tx);
    }

    fn apply_asset_control(&mut self, tx: &mut Tx) -> bool {
        let Some(control) = self.asse.detail_control else {
            return false;
        };
        let Some(result) = &self.asse.detail else {
            return false;
        };
        self.asse.detail_control = None;
        let Ok(asset) = result else { return false };
        if asset.archived_at.is_some() {
            return false;
        }
        let target = match control {
            AssetControl::Edit | AssetControl::Archive => {
                self.fill_asset_edit(&asset.clone());
                if matches!(control, AssetControl::Archive) { "asse-edit-archive" } else { "asse-edit-title" }
            }
            AssetControl::Metric if asset.kind == "produkt" => {
                self.new_asset_metric(tx);
                "asse-metric-label"
            }
            AssetControl::Metric => return false,
        };
        tx.focus_when_shown(target, true);
        tx.scroll_into_view(target);
        true
    }

    pub fn close_asset_detail(&mut self, tx: &mut Tx) {
        self.asse.detail_id = None;
        self.asse.detail_control = None;
        self.asse.detail = None;
        self.asse.detail_routines = None;
        self.asse.editing = None;
        self.asse.metric_form = None;
        self.asse.routine_form = None;
        tx.blur();
    }

    pub fn open_win_capture(&mut self, win: Option<Win>, of: Option<String>, tx: &mut Tx) {
        let mut sentence = TextEdit::default();
        let mut at = TextEdit::default();
        let (id, kind, belongs, contact_id, contact_fallback, show_details) = match win {
            Some(win) => {
                sentence.text = win.sentence;
                at.text = win.at;
                (
                    Some(win.id),
                    win.kind,
                    win.of,
                    win.contact_id,
                    win.contact,
                    true,
                )
            }
            None => (None, "meilenstein".into(), of, None, None, false),
        };
        let form_id = self.asse.next_form_id();
        self.asse.win_capture = Some(WinForm {
            baseline: [sentence.text.clone(), at.text.clone()],
            form_id,
            id,
            sentence,
            kind,
            at,
            of: belongs,
            contact_id,
            contact_fallback,
            show_details,
            error: None,
        });
        self.asse.pick = None;
        if self.asse.map.is_none() {
            self.load(Page::Asse(AssePage::Map));
        }
        tx.focus("asse-win-sentence", true);
    }

    pub fn close_win_capture(&mut self, tx: &mut Tx) {
        self.asse.win_capture = None;
        if matches!(
            self.asse.pick,
            Some(AssePick::WinKind | AssePick::WinOf | AssePick::WinContact)
        ) {
            self.asse.pick = None;
        }
        if self.palette.is_some() {
            tx.focus("palette-input", false);
        } else if self.composer {
            tx.focus("composer-input", false);
        } else if self.capture.visible {
            tx.focus("close-transcript", false);
        } else if self.panel.is_some() {
            tx.focus("close-panel", false);
        } else if self.asse.detail_id.is_some() {
            tx.focus("asse-detail-close", false);
        } else {
            tx.blur();
        }
    }

    pub fn open_connect_dialog(&mut self, from: String, to: String, fixed_from: bool, tx: &mut Tx) {
        let form_id = self.asse.next_form_id();
        self.asse.connect = Some(ConnectForm {
            form_id,
            from,
            to,
            fixed_from,
            label: TextEdit::default(),
            note: TextEdit::default(),
            error: None,
        });
        self.asse.pick = None;
        if self.asse.map.is_none() {
            self.load(Page::Asse(AssePage::Map));
        }
        tx.focus("asse-connect-label", true);
    }

    pub fn close_asse_overlays(&mut self) {
        self.asse.pick = None;
        self.asse.win_capture = None;
        self.asse.connect = None;
        self.asse.detail_id = None;
        self.asse.detail_control = None;
        self.asse.detail = None;
        self.asse.editing = None;
        self.asse.metric_form = None;
        self.asse.routine_form = None;
        self.asse.inline_add = None;
        self.asse.more_open = false;
    }

    pub fn dismiss_win_capture(&mut self, tx: &mut Tx) {
        if self.asse.win_capture.as_ref().is_some_and(|form| {
            let [sentence, at] = form.baseline.each_ref().map(String::as_str);
            crate::draft_changed(Some(form.sentence.text.as_str()), sentence)
                || crate::draft_changed(form.show_details.then_some(form.at.text.as_str()), at)
        }) {
            tx.blur();
        } else {
            self.close_win_capture(tx);
        }
    }

    pub fn dismiss_asset_connection(&mut self, tx: &mut Tx) {
        if self.asse.connect.as_ref().is_some_and(|form| form.label.text.is_empty() && form.note.text.is_empty()) {
            self.asse.connect = None;
        }
        tx.blur();
    }

    pub fn dismiss_asset_detail(&mut self, tx: &mut Tx) {
        use crate::draft_changed;
        if let Some(form) = &self.asse.editing {
            let [title, summary, relationship, use_for, last_contact, expected_effect, tags, notes] =
                form.baseline.each_ref().map(String::as_str);
            let dirty = draft_changed(Some([form.title.text.as_str(), &form.summary.text, &form.tags.text, &form.notes.text]),
                [title, summary, tags, notes])
                || draft_changed((form.kind == "kontakt").then_some([
                    form.relationship.text.as_str(), &form.use_for.text, &form.last_contact.text,
                ]), [relationship, use_for, last_contact])
                || draft_changed((form.kind == "hebel").then_some(form.expected_effect.text.as_str()), expected_effect);
            if !dirty {
                self.asse.editing = None;
            }
        } else if let Some(form) = &self.asse.routine_form {
            if !form.has_draft() {
                self.asse.routine_form = None;
            }
        } else if let Some(form) = &self.asse.metric_form {
            if !draft_changed(Some([form.label.text.as_str(), &form.value.text, &form.date.text]), ["", "", ""]) {
                self.asse.metric_form = None;
            }
        } else {
            self.close_asset_detail(tx);
            return;
        }
        tx.blur();
    }

    pub fn back_asse(&mut self, tx: &mut Tx) -> bool {
        if self.asse.pick.take().is_some() {
            return true;
        }
        if self.asse.win_capture.is_some() {
            self.dismiss_win_capture(tx);
        } else if self.asse.connect.is_some() {
            self.dismiss_asset_connection(tx);
        } else if self.asse.detail_id.is_some() {
            self.dismiss_asset_detail(tx);
        } else if let Some(form) = &self.asse.routine_form {
            if !form.has_draft() {
                self.asse.routine_form = None;
            }
            tx.blur();
        } else if let Some(form) = &self.asse.inline_add {
            if form.title.text.is_empty() {
                self.asse.inline_add = None;
                self.asse.inline_error = None;
            }
            tx.blur();
        } else {
            return std::mem::take(&mut self.asse.more_open);
        }
        true
    }

    pub fn poll_asse(&mut self, tx: &mut Tx) -> bool {
        let mut changed = self.flush_pending_win_scroll(tx);
        changed |= self.apply_asset_control(tx);
        if self.model.screen == Screen::Asse && self.asse.tab.kind().is_some() {
            let current = self.asse.search.text.trim().to_string();
            if current != self.asse.last_search {
                self.load_asse_list();
                changed = true;
            }
        }
        changed
    }

    pub fn asse_loaded(&mut self, page: AssePage, result: Result<Loaded>) {
        let result = match result {
            Ok(Loaded::Asse(data)) => Ok(data),
            Err(error) => Err(error),
            _ => return,
        };
        match (page, result) {
            (AssePage::Overview, Ok(AsseLoaded::Overview(data))) => {
                self.asse.overview = Some(Ok(data));
            }
            (AssePage::Overview, Err(e)) => self.asse.overview = Some(Err(e)),
            (AssePage::Map, Ok(AsseLoaded::Map(map))) => {
                self.asse.map = Some(Ok(map));
            }
            (AssePage::Map, Err(e)) => self.asse.map = Some(Err(e)),
            (AssePage::List { kind, status, query }, Ok(AsseLoaded::List(items))) => {
                if kind == "hebel" && status.is_none() && query.is_none() {
                    self.asse.levers = items.clone();
                }
                let key = ListKey { kind, status, query };
                if self.current_list_key().as_ref() == Some(&key) {
                    self.asse.list = Some((key, Ok(items)));
                }
            }
            (AssePage::List { kind, status, query }, Err(e)) => {
                let key = ListKey { kind, status, query };
                if self.current_list_key().as_ref() == Some(&key) {
                    self.asse.list = Some((key, Err(e)));
                }
            }
            (AssePage::Detail(id), Ok(AsseLoaded::Detail(detail))) => {
                if self.asse.detail_id.as_deref() == Some(id.as_str()) {
                    self.asse.detail = Some(Ok(detail));
                }
            }
            (AssePage::Detail(id), Err(e)) => {
                if self.asse.detail_id.as_deref() == Some(id.as_str()) {
                    self.asse.detail_control = None;
                    self.asse.detail = Some(Err(e));
                }
            }
            (AssePage::Wins { kind, of }, Ok(AsseLoaded::Wins(wins))) => {
                let key = WinsKey { kind, of };
                if self.current_wins_key() == key {
                    if key.kind.is_none() && key.of.is_none() {
                        self.asse.win_scroll_fresh = true;
                    }
                    self.asse.wins = Some((key, Ok(wins)));
                }
            }
            (AssePage::Wins { kind, of }, Err(e)) => {
                let key = WinsKey { kind, of };
                if self.current_wins_key() == key {
                    if key.kind.is_none() && key.of.is_none() {
                        self.asse.win_scroll_fresh = true;
                    }
                    self.asse.wins = Some((key, Err(e)));
                }
            }
            (AssePage::Routines(None), Ok(AsseLoaded::Routines(list))) => {
                // Routines that no longer exist must not keep queueing history requests.
                let ids: BTreeSet<&str> = list.iter().map(|r| r.id.as_str()).collect();
                self.asse.expanded_runs.retain(|id| ids.contains(id.as_str()));
                self.asse.routine_runs.retain(|id, _| ids.contains(id.as_str()));
                self.asse.routines = Some(Ok(list));
            }
            (AssePage::Routines(None), Err(e)) => self.asse.routines = Some(Err(e)),
            (AssePage::Routines(Some(id)), Ok(AsseLoaded::Routines(list))) => {
                if self.asse.detail_id.as_deref() == Some(id.as_str()) {
                    self.asse.detail_routines = Some(Ok(list));
                }
            }
            (AssePage::Routines(Some(id)), Err(e)) => {
                if self.asse.detail_id.as_deref() == Some(id.as_str()) {
                    self.asse.detail_routines = Some(Err(e));
                }
            }
            // A late history for a routine that was collapsed or pruned meanwhile is dropped.
            (AssePage::RoutineRuns(id), Ok(AsseLoaded::RoutineRuns(runs))) => {
                if self.asse.expanded_runs.contains(&id) {
                    self.asse.routine_runs.insert(id, Ok(runs));
                }
            }
            (AssePage::RoutineRuns(id), Err(e)) => {
                if self.asse.expanded_runs.contains(&id) {
                    self.asse.routine_runs.insert(id, Err(e));
                }
            }
            (AssePage::ProjectAssets(slug), Ok(AsseLoaded::ProjectAssets(cards))) => {
                self.asse.project_assets.insert(slug, cards);
            }
            _ => {}
        }
    }

    pub fn submit_asse(&mut self, edit: AsseEdit, action: Action, tx: &mut Tx) {
        self.submit(Edit::Asse(edit), Submitted::Asse(action), tx);
    }

    pub fn asse_edited(
        &mut self,
        action: Action,
        outcome: &crate::api::Outcome,
        tx: &mut Tx,
    ) {
        let caption = match &action {
            Action::AssetCreated { kind, .. } => Some(messages::desktop_asse_asset_created(category_label(kind))),
            Action::AssetUpdated(..) => Some(messages::desktop_asse_changes_saved().into()),
            Action::AssetRated => Some(messages::desktop_asse_rating_saved().into()),
            Action::AssetArchived { kind, .. } => Some(messages::desktop_asse_asset_archived(category_label(kind))),
            Action::MetricAdded(_) => Some(messages::desktop_asse_metric_recorded().into()),
            Action::LinkAdded(_) => Some(messages::desktop_asse_connection_created().into()),
            Action::LinkRemoved => Some(messages::desktop_asse_connection_removed().into()),
            Action::WinAdded(..) => Some(messages::desktop_asse_win_saved().into()),
            Action::WinUpdated(_) => None,
            Action::WinRemoved { .. } => Some(messages::desktop_asse_win_removed().into()),
            Action::RoutineSaved(..) => None,
            Action::RoutineToggled => None,
            Action::RoutineRan => None,
            Action::RoutineRemoved { .. } => Some(messages::desktop_asse_routine_removed().into()),
        };
        if outcome.suggested {
            self.notice(messages::desktop_asse_proposal_filed(), false);
        } else if let Some(undo) = outcome.undo.clone() {
            self.record_undo(undo, caption);
        } else if let Some(caption) = caption {
            self.notice(caption, false);
        }

        match action {
            Action::AssetCreated { form, .. } => {
                let matched = self.asse.inline_add.as_ref().is_some_and(|f| f.rev() == form);
                if matched {
                    self.asse.inline_add = None;
                    self.asse.inline_error = None;
                    if let Some(id) = outcome.created_id.clone() {
                        if self.model.screen == Screen::Asse && self.asse.detail_id.is_none() {
                            self.open_asset_detail(id, tx);
                        }
                    }
                }
            }
            Action::AssetUpdated(revision, saved) => {
                if let Some(form) = self.asse.editing.as_mut().filter(|form| form.form_id == revision.id) {
                    if form.rev() == revision {
                        self.asse.editing = None;
                    } else {
                        form.baseline = saved;
                    }
                }
            }
            Action::AssetArchived { id, form, .. } => {
                if self.asse.detail_id.as_deref() == Some(id.as_str()) {
                    self.close_asset_detail(tx);
                } else if self.asse.editing.as_ref().is_some_and(|f| f.form_id == form.id) {
                    self.asse.editing = None;
                }
            }
            Action::MetricAdded(form) => {
                if self.asse.metric_form.as_ref().is_some_and(|f| f.rev() == form) {
                    self.asse.metric_form = None;
                }
            }
            Action::LinkAdded(form) => {
                if self.asse.connect.as_ref().is_some_and(|f| f.rev() == form) {
                    self.asse.connect = None;
                }
            }
            Action::WinAdded(revision, saved) | Action::WinUpdated(Some((revision, saved))) => {
                if let Some(form) = self.asse.win_capture.as_mut().filter(|form| form.form_id == revision.id) {
                    if form.rev() == revision {
                        self.close_win_capture(tx);
                    } else {
                        form.baseline = saved;
                    }
                }
            }
            Action::WinRemoved { form } => {
                if self.asse.win_capture.as_ref().is_some_and(|f| f.form_id == form.id) {
                    self.close_win_capture(tx);
                }
            }
            Action::WinUpdated(None) => {}
            Action::RoutineSaved(revision, saved) => {
                if let Some(form) = self.asse.routine_form.as_mut().filter(|form| form.form_id == revision.id) {
                    if form.rev() == revision {
                        self.asse.routine_form = None;
                    } else {
                        form.baseline = saved;
                    }
                }
            }
            Action::RoutineRemoved { form } => {
                if self.asse.routine_form.as_ref().is_some_and(|f| f.form_id == form.id) {
                    self.asse.routine_form = None;
                }
            }
            Action::RoutineRan => {
                if let Some(task_num) = outcome.created {
                    self.open_task(task_num, tx);
                }
            }
            Action::AssetRated | Action::LinkRemoved | Action::RoutineToggled => {}
        }

        if self.model.screen == Screen::Asse {
            self.load_asse_active();
        } else if self.model.screen == Screen::Project {
            self.load_project_assets();
        }
    }

    pub fn asse_edit_failed(&mut self, action: &Action, message: &str) -> bool {
        match action {
            Action::AssetCreated { form, .. }
                if self.asse.inline_add.as_ref().is_some_and(|f| f.rev() == *form) =>
            {
                self.asse.inline_error = Some(message.to_string());
                true
            }
            Action::AssetUpdated(form, _) => {
                if let Some(editing) = self.asse.editing.as_mut().filter(|f| f.rev() == *form) {
                    editing.error = Some(message.to_string());
                    return true;
                }
                false
            }
            Action::AssetArchived { form, .. } => {
                if let Some(editing) = self.asse.editing.as_mut().filter(|f| f.form_id == form.id) {
                    editing.error = Some(message.to_string());
                    return true;
                }
                false
            }
            Action::MetricAdded(form) => {
                if let Some(metric) = self.asse.metric_form.as_mut().filter(|f| f.rev() == *form) {
                    metric.error = Some(message.to_string());
                    return true;
                }
                false
            }
            Action::LinkAdded(form) => {
                if let Some(conn) = self.asse.connect.as_mut().filter(|f| f.rev() == *form) {
                    conn.error = Some(message.to_string());
                    return true;
                }
                false
            }
            Action::WinAdded(form, _) | Action::WinUpdated(Some((form, _))) => {
                if let Some(win) = self.asse.win_capture.as_mut().filter(|f| f.rev() == *form) {
                    win.error = Some(message.to_string());
                    return true;
                }
                false
            }
            // Removal concerns the record, not the draft text: match by form id, as on success.
            Action::WinRemoved { form } => {
                if let Some(win) = self.asse.win_capture.as_mut().filter(|f| f.form_id == form.id) {
                    win.error = Some(message.to_string());
                    return true;
                }
                false
            }
            Action::RoutineSaved(form, _) => {
                if let Some(routine) = self.asse.routine_form.as_mut().filter(|f| f.rev() == *form) {
                    routine.error = Some(message.to_string());
                    return true;
                }
                false
            }
            Action::RoutineRemoved { form } => {
                if let Some(routine) = self.asse.routine_form.as_mut().filter(|f| f.form_id == form.id) {
                    routine.error = Some(message.to_string());
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    pub(super) fn submit_inline_asset(&mut self, tx: &mut Tx) {
        let Some(kind) = self.asse.tab.kind() else {
            return;
        };
        let Some(field) = &self.asse.inline_add else {
            return;
        };
        let title = field.title.text.trim().to_string();
        if title.is_empty() {
            self.asse.inline_error = Some(messages::desktop_asse_name_required().into());
            return;
        }
        let form = field.rev();
        self.asse.inline_error = None;
        self.submit_asse(
            AsseEdit::CreateAsset {
                kind: kind.into(),
                title,
            },
            Action::AssetCreated {
                kind: kind.into(),
                form,
            },
            tx,
        );
    }

    pub(super) fn apply_asse_pick(&mut self, value: Option<String>) {
        let Some(pick) = self.asse.pick.take() else {
            return;
        };
        match pick {
            AssePick::ListStatus => {
                self.asse.status_filter = value;
                self.load_asse_list();
            }
            AssePick::WinFilterKind => {
                self.asse.win_kind_filter = value;
                self.asse.pending_win_scroll = None;
                self.load_asse_wins();
            }
            AssePick::WinFilterOf => {
                self.asse.win_of_filter = value;
                self.asse.pending_win_scroll = None;
                self.load_asse_wins();
            }
            AssePick::AssetStatus => {
                if let Some(form) = &mut self.asse.editing {
                    form.status = value;
                }
            }
            AssePick::AssetProject => {
                if let Some(form) = &mut self.asse.editing {
                    form.project = value;
                }
            }
            AssePick::ConnectFrom => {
                if let Some(form) = &mut self.asse.connect {
                    form.from = value.unwrap_or_default();
                }
            }
            AssePick::ConnectTo => {
                if let Some(form) = &mut self.asse.connect {
                    form.to = value.unwrap_or_default();
                }
            }
            AssePick::WinKind => {
                if let Some(form) = &mut self.asse.win_capture {
                    form.kind = value.unwrap_or_else(|| "meilenstein".into());
                }
            }
            AssePick::WinOf => {
                if let Some(form) = &mut self.asse.win_capture {
                    form.of = value;
                }
            }
            AssePick::WinContact => {
                if let Some(form) = &mut self.asse.win_capture {
                    form.contact_id = value;
                }
            }
            AssePick::RoutineProject => {
                if let Some(form) = &mut self.asse.routine_form {
                    form.project = value.unwrap_or_default();
                }
            }
            AssePick::RoutineAssignee => {
                if let Some(form) = &mut self.asse.routine_form {
                    form.assignee = value.unwrap_or_default();
                }
            }
            AssePick::RoutineWeight => {
                if let Some(form) = &mut self.asse.routine_form {
                    form.weight = value.unwrap_or_else(|| "easy".into());
                }
            }
            AssePick::RoutineLever => {
                if let Some(form) = &mut self.asse.routine_form {
                    form.asset_id = value;
                }
            }
        }
    }
}

// ============================================================================
// Shared UI building blocks (Glut im Glas)
// ============================================================================

pub(super) fn heading(title: &str, action: Option<El>) -> El {
    row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(
            label(title, PANEL, text_1())
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .children(action)
}

pub(super) fn text_link(key: &str, caption: &str, press: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    row()
        .key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .press_on_return()
        .h(32.0)
        .px(8.0)
        .gap(4.0)
        .center_y()
        .radius(10.0)
        .hover_fill(fill_1())
        .focus_ring(2.0, 2.0, strom().alpha(0.7))
        .on_press_tx(press)
        .child(label(caption, META_STRONG, text_2()))
        .child(icon(&icons::CHEVRON, 13.0, text_2()))
}

trait AssetOpen {
    fn asset_open(self, id: String, project: Option<String>, product: bool) -> El;
}

impl AssetOpen for El {
    fn asset_open(self, id: String, project: Option<String>, product: bool) -> El {
        let actions = asset_actions(&id, project, product);
        actions.menu(self.on_press_tx(actions.handler(messages::capture_open())))
    }
}

#[derive(Clone, Copy)]
enum AssetControl {
    Archive,
    Edit,
    Metric,
}

pub(super) fn asset_actions(id: &str, project: Option<String>, product: bool) -> super::context::Actions {
    let id = id.to_owned();
    let open = {
        let (id, project) = (id.clone(), project.clone());
        move |s: &mut State, tx: &mut Tx| match &project {
            Some(slug) => s.show_project(slug, tx),
            None => s.open_asset_detail(id.clone(), tx),
        }
    };
    super::context::Actions::new(move |s| {
        let valid = &id;
        let detail = s
            .asse
            .detail
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .filter(|d| d.id == id);
        let overview = s.asse.overview.as_ref().and_then(|r| r.as_ref().ok());
        let exists = detail.is_some()
            || overview.is_some_and(|o| {
                o.products.iter().any(|a| &a.id == valid) || o.contacts.iter().any(|a| &a.id == valid)
            })
            || s.asse
                .list
                .as_ref()
                .and_then(|(_, r)| r.as_ref().ok())
                .is_some_and(|l| l.iter().any(|a| &a.id == valid))
            || s.asse.levers.iter().any(|a| &a.id == valid);
        if !exists {
            return vec![];
        }
        let mut items =
            vec![super::context::Item::new(messages::capture_open(), open.clone()).shortcut("list.open")];
        if detail.is_some_and(|d| d.archived_at.is_some()) {
            return items;
        }
        let edit = id.clone();
        items.push(super::context::Item::new(
            messages::desktop_asse_edit(),
            move |s, tx| s.show_asset_control(&edit, AssetControl::Edit, tx),
        ));
        if product {
            let id = id.clone();
            items.push(super::context::Item::new(
                messages::desktop_asse_record_figure(),
                move |s, tx| s.show_asset_control(&id, AssetControl::Metric, tx),
            ));
        }
        let link = asse::ref_for(&id);
        items.push(super::context::Item::new(
            messages::desktop_asse_connect_to(),
            move |s, tx| s.open_connect_dialog(link.clone(), String::new(), true, tx),
        ));
        let win = asse::ref_for(&id);
        items.push(super::context::Item::new(
            messages::desktop_asse_record_win_short(),
            move |s, tx| s.open_win_capture(None, Some(win.clone()), tx),
        ));
        let archive = id.clone();
        items.push(
            super::context::Item::new(messages::desktop_asse_archive(), move |s, tx| {
                if let Some(form) = s.asse.editing.as_ref().filter(|f| f.id == archive) {
                    s.submit_asse(
                        AsseEdit::ArchiveAsset(archive.clone()),
                        Action::AssetArchived {
                            kind: form.kind.clone(),
                            id: archive.clone(),
                            form: form.rev(),
                        },
                        tx,
                    );
                } else {
                    s.show_asset_control(&archive, AssetControl::Archive, tx);
                }
            })
            .disabled(s.pending.is_some())
            .danger(),
        );
        items
    })
}

pub(super) fn asset_label(kind: &str, status: Option<&str>) -> El {
    let text = status
        .map(asset_state_label)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| category_label(kind));
    let dot = match status {
        Some("aktiv" | "läuft" | "automatisiert") => bead(strom(), 7.0), // i18n-ignore: stored state key
        Some("eingestellt" | "beendet") => el()
            .size(7.0, 7.0)
            .radius(4.0)
            .border(1.0, text_3()),
        _ => el().size(7.0, 7.0).radius(4.0).fill(text_3()),
    };
    row()
        .gap(7.0)
        .center_y()
        .child(dot)
        .child(label(text, META, text_2()))
}

pub(super) fn agent_mark(caption: &str) -> El {
    row()
        .gap(6.0)
        .center_y()
        .child(
            el().size(7.0, 7.0)
                .radius(4.0)
                .conic_gradient([0.5, 0.5], 210f32.to_radians(), schimmer_stops()),
        )
        .child(label(caption, MONO, text_2()))
}

pub(super) fn rating_bars(caption: &str, value: u8) -> El {
    let mut bars = row()
        .gap(3.0)
        .center_y()
        .label(messages::desktop_asse_rating_out_of_five(caption, value))
        .help(messages::desktop_asse_rating_out_of_five(caption, value));
    for step in 1..=5u8 {
        bars = bars.child(el().size(7.0, 7.0).radius(2.0).fill(if step <= value {
            text_2()
        } else {
            contrast().alpha(0.14)
        }));
    }
    bars
}

pub(super) fn initial_badge(title: &str) -> El {
    el().size(36.0, 36.0)
        .radius(18.0)
        .center()
        .fill(fill_1())
        .border(1.0, line_strong())
        .child(label(short_title(title), MONO, silber()))
}

pub(super) fn sparkline(values: &[f64]) -> Option<El> {
    if values.len() < 2 {
        return None;
    }
    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let span = max - min;
    let pts: Vec<[f32; 2]> = values
        .iter()
        .enumerate()
        .map(|(i, &val)| {
            let x = 3.0 + (i as f32 * 87.0) / (values.len() - 1) as f32;
            let y = if span.abs() < f64::EPSILON {
                17.0
            } else {
                30.0 - (26.0 * ((val - min) / span) as f32)
            };
            [x, y]
        })
        .collect();
    let shape = rune::Shape::new().stroke(pts, 2.0, strom());
    Some(rune::canvas(shape).size(94.0, 34.0))
}

pub(super) fn select_field(
    key: &str,
    field_label: &str,
    current: &str,
    pick: AssePick,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(format!("{field_label}: {current}"))
        .focusable(true)
        .press_on_return()
        .w_full()
        .min_h(40.0)
        .px(12.0)
        .py(8.0)
        .gap(8.0)
        .center_y()
        .radius(12.0)
        .fill(shade(0.34))
        .border(1.0, line_strong())
        .hover_fill(fill_1())
        .focus_ring(2.0, 2.0, strom().alpha(0.7))
        .on_press_tx(move |s: &mut State, _| {
            s.asse.pick = Some(pick.clone());
        })
        .child(label(current, BODY, text_1()).grow(1.0).min_w(0.0).truncate())
        .child(icon(&icons::CHEVRON, 14.0, text_3()))
}

pub(super) fn empty_tile(key: &str, message: &str, action: Option<El>) -> El {
    tile(
        col()
            .key(key)
            .w_full()
            .padding(24.0)
            .gap(12.0)
            .items_center()
            .radius(22.0),
    )
    .child(label(message, BODY, text_2()).wrap())
    .children(action)
}

pub(super) fn node_title(map: Option<&Result<PortfolioMap>>, target: Option<&str>) -> Option<String> {
    let target = target?;
    let Ok(map) = map? else { return None };
    map.nodes
        .iter()
        .find(|n| n.id == target)
        .map(|n| n.title.clone())
}

// ============================================================================
// Main Screen
// ============================================================================

pub fn view(state: &State, _look: Look, cx: &Cx<State>) -> El {
    let win_w = cx.window_size().0;
    let wide = win_w >= 1060.0;
    let show_capture = matches!(state.asse.tab, Tab::Overview | Tab::Erfolge);
    let header_action = show_capture.then(|| {
        primary(state, "asse-capture-win", messages::desktop_asse_record_win(), 164.0, |s, tx| {
            s.open_win_capture(None, None, tx);
        })
    });
    let tabs = view_switch(state);
    let content = match state.asse.tab {
        Tab::Overview => overview_view(state, wide),
        Tab::Produkte => assets_list_view(state, "produkt", wide),
        Tab::Kontakte => assets_list_view(state, "kontakt", wide),
        Tab::Hebel => assets_list_view(state, "hebel", wide),
        Tab::Erfolge => super::asse_wins::wall_view(state, wide),
    };

    super::pages::page(
        "asse-page",
        1120.0,
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(header(messages::nav_aces(), Some(asse_meta().into()), header_action))
            .child(col().w_full().pb(14.0).child(tabs))
            .child(super::pages::scroller("asse-scroll").gap(18.0).child(content)),
    )
}

/// The web's `ViewSwitcher`: the everyday views as segments, the rare ones (Produkte, Hebel)
/// behind one "Mehr Ansichten" segment at the end. When one of those is open, that segment
/// shows its name and is lit, so the person always knows where they are.
fn view_switch(state: &State) -> El {
    let segment = |tab: Tab, active: bool| {
        super::projects::selected_button(
            ghost(&format!("asse-tab-{}", tab.key()), tab.label(), None, move |s, tx| s.show_asse_tab(tab, tx))
                .role("tab")
                .help(tab.hint()),
            active,
        )
    };
    let mut tabs = row().key("asse-tabs").role("tablist").w_full().gap(5.0).flex_wrap();
    for tab in Tab::TABS {
        tabs = tabs.child(segment(tab, state.asse.tab == tab));
    }
    let toggle = |s: &mut State, _: &mut Tx| s.asse.more_open = !s.asse.more_open;
    let more = match Tab::MORE.into_iter().find(|tab| *tab == state.asse.tab) {
        Some(open) => super::projects::selected_button(
            ghost("asse-tab-more", open.label(), Some(&icons::MORE), toggle).help(messages::desktop_asse_more_views()),
            true,
        ),
        None => round("asse-tab-more", messages::desktop_asse_more_views(), &icons::MORE, toggle),
    };
    tabs = tabs.child(more);
    if state.asse.more_open {
        for tab in Tab::MORE.into_iter().filter(|tab| *tab != state.asse.tab) {
            tabs = tabs.child(segment(tab, false));
        }
    }
    tabs
}

// ============================================================================
// Overview Tab
// ============================================================================

fn overview_view(state: &State, wide: bool) -> El {
    let data = match &state.asse.overview {
        Some(Ok(data)) => data,
        Some(Err(_)) => {
            return tile(
                col()
                    .key("asse-overview-error")
                    .role("alert")
                    .w_full()
                    .padding(20.0)
                    .gap(10.0)
                    .radius(20.0),
            )
            .child(
                label(
                    messages::desktop_asse_overview_failed(),
                    BODY,
                    glut(),
                )
                .wrap(),
            )
            .child(row().child(ghost("asse-overview-retry", messages::desktop_asse_retry(), None, |s, _| {
                s.load_asse_active();
            })));
        }
        None => {
            return label(messages::desktop_asse_overview_loading(), BODY, text_2())
                .key("asse-overview-loading")
                .role("status");
        }
    };

    let map = state.asse.map.as_ref();
    let lead = data.pinned_wins.first().or_else(|| data.latest_wins.first());
    let mut supporting: Vec<&Win> = Vec::new();
    for win in data
        .pinned_wins
        .iter()
        .take(2)
        .chain(data.latest_wins.iter())
    {
        if Some(win.id.as_str()) != lead.map(|w| w.id.as_str())
            && !supporting.iter().any(|w| w.id == win.id)
        {
            supporting.push(win);
        }
    }

    // Section 1: Wins
    let mut wins_sec = col().key("asse-overview-wins").w_full().gap(12.0).child(heading(
        messages::desktop_asse_wins_heading(),
        lead.map(|_| {
            text_link("asse-ov-all-wins", messages::desktop_asse_all_wins(), |s, tx| {
                s.show_asse_tab(Tab::Erfolge, tx);
            })
        }),
    ));
    if let Some(lead) = lead {
        let belongs = node_title(map, lead.of.as_deref());
        wins_sec = wins_sec.child(super::asse_wins::win_card(
            state,
            lead,
            true,
            belongs.as_deref(),
            None,
        ));
        if !supporting.is_empty() {
            let mut sup = row().w_full().gap(12.0).items_stretch();
            if !wide {
                let mut stack = col().w_full().gap(10.0);
                for win in supporting.into_iter().take(2) {
                    let belongs = node_title(map, win.of.as_deref());
                    stack = stack.child(super::asse_wins::win_card(
                        state,
                        win,
                        false,
                        belongs.as_deref(),
                        None,
                    ));
                }
                wins_sec = wins_sec.child(stack);
            } else {
                for win in supporting.into_iter().take(2) {
                    let belongs = node_title(map, win.of.as_deref());
                    sup = sup.child(
                        col().grow(1.0).w(0.0).min_w(0.0).child(super::asse_wins::win_card(
                            state,
                            win,
                            false,
                            belongs.as_deref(),
                            None,
                        )),
                    );
                }
                wins_sec = wins_sec.child(sup);
            }
        }
    } else {
        wins_sec = wins_sec.child(empty_tile(
            "asse-ov-wins-empty",
            messages::desktop_asse_empty_wins(),
            Some(ghost(
                "asse-ov-first-win",
                messages::desktop_asse_record_win(),
                Some(&icons::PLUS),
                |s, tx| s.open_win_capture(None, None, tx),
            )),
        ));
    }

    // Section 2: Products
    let mut prod_sec = col()
        .key("asse-overview-products")
        .w_full()
        .gap(12.0)
        .child(heading(
            messages::desktop_asse_product_heading(),
            Some(text_link("asse-ov-products", messages::labels_tier_products(), |s, tx| {
                s.show_asse_tab(Tab::Produkte, tx);
            })),
        ));
    if data.products.is_empty() {
        prod_sec = prod_sec.child(empty_tile(
            "asse-ov-products-empty",
            messages::desktop_asse_products_description(),
            Some(text_link(
                "asse-ov-first-product",
                messages::desktop_asse_first_product(),
                |s, tx| s.show_asse_tab(Tab::Produkte, tx),
            )),
        ));
    } else {
        let mut ledger = tile(col().w_full().padding(14.0).gap(12.0).radius(22.0));
        let mut first_group = true;
        for status in states_for_kind("produkt") {
            let group: Vec<_> = data
                .products
                .iter()
                .filter(|p| p.status.as_deref() == Some(*status))
                .collect();
            if group.is_empty() {
                continue;
            }
            if !first_group {
                ledger = ledger.child(el().w_full().h(1.0).fill(line()));
            }
            first_group = false;
            let mut block = col()
                .w_full()
                .gap(4.0)
                .child(col().px(6.0).pb(2.0).child(asset_label("produkt", Some(status))));
            for product in group {
                let id = product.id.clone();
                // A product that is a project has one truth: the project's page and its Stand.
                // The row leads there, as on the web.
                let project = product.project.as_deref().and_then(|slug| {
                    state.model.data.as_ref()?.projects.iter().find(|p| p.slug == slug)
                });
                let line = project
                    .and_then(|p| p.status_text.as_deref())
                    .filter(|text| !text.is_empty())
                    .unwrap_or(&product.summary);
                let slug = project.map(|p| p.slug.clone());
                let mut left = col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(2.0)
                    .child(label(&product.title, TITLE, text_1()).wrap());
                if !line.is_empty() {
                    left = left.child(label(line, META, text_2()).wrap());
                }
                let right = product.latest.as_ref().map(|m| {
                    let mut val_row = row()
                        .gap(4.0)
                        .justify_end()
                        .items_end()
                        .child(label(format_number(m.value), STRONG, text_1()));
                    if let Some(trend) = product.trend {
                        let sign = if trend > 0.0 { "+" } else { "" };
                        val_row = val_row.child(label(
                            format!("{sign}{}", format_number(trend)),
                            MONO,
                            text_2(),
                        ));
                    }
                    col()
                        .items_end()
                        .min_w(72.0)
                        .child(val_row)
                        .child(label(&m.label, META, text_2()).truncate())
                });
                block = block.child(
                    row()
                        .key(format!("asse-ov-product-{}", product.id))
                        .role("button")
                        .label(&product.title)
                        .focusable(true)
                        .press_on_return()
                        .w_full()
                        .min_h(52.0)
                        .px(8.0)
                        .py(7.0)
                        .gap(12.0)
                        .center_y()
                        .radius(12.0)
                        .hover_fill(fill_1())
                        .press_scale(0.99)
                        .focus_ring(2.0, 2.0, strom().alpha(0.7))
                        .asset_open(id, slug, true)
                        .child(left)
                        .children(right),
                );
            }
            ledger = ledger.child(block);
        }
        prod_sec = prod_sec.child(ledger);
    }

    // Section 3: Routines
    let mut routines_sec = col()
        .key("asse-overview-routines")
        .w_full()
        .gap(12.0)
        .child(heading(
            messages::desktop_asse_regular_work_heading(),
            Some(text_link("asse-ov-routines", messages::desktop_asse_routines(), |s, tx| s.show_heute_routines(tx))),
        ));
    if data.routines.is_empty() {
        routines_sec = routines_sec.child(empty_tile(
            "asse-ov-routines-empty",
            messages::desktop_asse_routine_empty(),
            Some(text_link(
                "asse-ov-first-routine",
                messages::desktop_asse_create_routine(),
                |s, tx| s.show_heute_routines(tx),
            )),
        ));
    } else {
        let mut stack = col().w_full().gap(10.0);
        for routine in &data.routines {
            stack = stack.child(super::asse_routines::routine_card(routine, true, None));
        }
        routines_sec = routines_sec.child(stack);
    }

    // Section 4: Contacts
    let mut contacts_sec = col()
        .key("asse-overview-contacts")
        .w_full()
        .gap(12.0)
        .child(heading(
            messages::desktop_asse_people_heading(),
            Some(text_link("asse-ov-contacts", messages::desktop_asse_contacts(), |s, tx| {
                s.show_asse_tab(Tab::Kontakte, tx);
            })),
        ));
    if data.contacts.is_empty() {
        contacts_sec = contacts_sec.child(empty_tile(
            "asse-ov-contacts-empty",
            messages::desktop_asse_contacts_description(),
            Some(text_link(
                "asse-ov-first-contact",
                messages::desktop_asse_record_contact(),
                |s, tx| s.show_asse_tab(Tab::Kontakte, tx),
            )),
        ));
    } else {
        let mut ledger = tile(col().w_full().padding(14.0).gap(4.0).radius(22.0));
        for (idx, contact) in data.contacts.iter().enumerate() {
            if idx > 0 {
                ledger = ledger.child(el().w_full().h(1.0).fill(line()));
            }
            let id = contact.id.clone();
            let sub = contact
                .use_for
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| (!contact.summary.is_empty()).then(|| contact.summary.clone()))
                .or_else(|| contact.last_contact.as_deref().map(format_day));
            let mut info = col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(label(&contact.title, TITLE, text_1()).wrap());
            if let Some(sub) = sub {
                info = info.child(label(sub, META, text_2()).wrap());
            }
            ledger = ledger.child(
                row()
                    .key(format!("asse-ov-contact-{}", contact.id))
                    .role("button")
                    .label(&contact.title)
                    .focusable(true)
                    .press_on_return()
                    .w_full()
                    .min_h(54.0)
                    .px(8.0)
                    .py(8.0)
                    .gap(12.0)
                    .center_y()
                    .radius(12.0)
                    .hover_fill(fill_1())
                    .press_scale(0.99)
                    .focus_ring(2.0, 2.0, strom().alpha(0.7))
                    .asset_open(id, None, false)
                    .child(initial_badge(&contact.title))
                    .child(info)
                    .child(rating_bars(messages::desktop_asse_confidence(), contact.confidence)),
            );
        }
        contacts_sec = contacts_sec.child(ledger);
    }

    if wide {
        col()
            .key("asse-overview")
            .w_full()
            .gap(24.0)
            .child(
                row()
                    .w_full()
                    .gap(24.0)
                    .items_start()
                    .child(col().grow(1.45).w(0.0).min_w(0.0).child(wins_sec))
                    .child(col().grow(1.0).w(0.0).min_w(0.0).child(prod_sec)),
            )
            .child(
                row()
                    .w_full()
                    .gap(24.0)
                    .items_start()
                    .child(col().grow(1.45).w(0.0).min_w(0.0).child(routines_sec))
                    .child(col().grow(1.0).w(0.0).min_w(0.0).child(contacts_sec)),
            )
    } else {
        col()
            .key("asse-overview")
            .w_full()
            .gap(24.0)
            .child(wins_sec)
            .child(prod_sec)
            .child(routines_sec)
            .child(contacts_sec)
    }
}

// ============================================================================
// Assets List + Lever Matrix
// ============================================================================

fn assets_list_view(state: &State, kind: &'static str, wide: bool) -> El {
    let (title, create_label, empty_copy) = match kind {
        "produkt" => (
            messages::labels_tier_products(),
            messages::desktop_asse_create_product(),
            messages::desktop_asse_products_intro(),
        ),
        "kontakt" => (
            messages::desktop_asse_contacts(),
            messages::desktop_asse_create_contact(),
            messages::desktop_asse_initial_contact(),
        ),
        _ => (
            messages::desktop_asse_lever(),
            messages::desktop_asse_create_lever(),
            messages::desktop_asse_lever_hint(),
        ),
    };

    let mut root = col().key(format!("asse-list-{kind}")).w_full().gap(14.0);
    let create_btn = state.asse.inline_add.is_none().then(|| {
        primary(state, "asse-create-open", create_label, 160.0, |s, tx| {
            let form_id = s.asse.next_form_id();
            s.asse.inline_add = Some(InlineAdd {
                form_id,
                title: TextEdit::default(),
            });
            s.asse.inline_error = None;
            tx.focus("asse-inline-title", true);
        })
    });
    root = root.child(heading(title, create_btn));

    if let Some(inline) = &state.asse.inline_add {
        let mut form = tile(
            col()
                .key("asse-inline-form")
                .w_full()
                .padding(12.0)
                .gap(8.0)
                .radius(18.0),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    input(
                        &inline.title,
                        "asse-inline-title",
                        &messages::desktop_asse_entry_name_for(category_label(kind)),
                        &messages::desktop_asse_name_kind(category_label(kind)),
                    )
                    .max_len(crate::text_limits::ASSET_TITLE)
                    .grow(1.0)
                    .min_w(0.0)
                    .on_edit(|s: &mut State| &mut s.asse.inline_add.as_mut().unwrap().title)
                    .on_submit(State::submit_inline_asset),
                )
                .child(ghost("asse-inline-cancel", messages::desktop_asse_cancel(), None, |s, tx| {
                    s.asse.inline_add = None;
                    s.asse.inline_error = None;
                    tx.blur();
                }))
                .child(
                    primary(state, "asse-inline-submit", messages::desktop_asse_create(), 104.0, State::submit_inline_asset)
                        .disabled(state.pending.is_some()),
                ),
        );
        if let Some(err) = &state.asse.inline_error {
            form = form.child(label(err, META, glut()).wrap().role("status"));
        }
        root = root.child(form);
    }

    // Tools bar: search + status filter + lever tools
    let mut filters = row().gap(8.0).center_y().flex_wrap().grow(1.0).min_w(0.0);
    filters = filters.child(
        row()
            .w(230.0)
            .min_w(160.0)
            .child(
                input(
                    &state.asse.search,
                    "asse-search",
                    &messages::desktop_asse_search_area(title),
                    messages::desktop_asse_search(),
                )
                .max_len(crate::text_limits::ASSET_QUERY)
                .on_edit(|s: &mut State| &mut s.asse.search),
            ),
    );
    if kind != "kontakt" {
        let status_caption = state
            .asse
            .status_filter
            .as_deref()
            .map(asset_state_label)
            .filter(|s| !s.is_empty())
            .unwrap_or(messages::desktop_asse_all_states());
        filters = filters.child(
            ghost(
                "asse-filter-status",
                status_caption,
                None,
                |s, _| s.asse.pick = Some(AssePick::ListStatus),
            )
            .h(40.0),
        );
    }
    let mut tools = row()
        .w_full()
        .gap(10.0)
        .center_y()
        .flex_wrap()
        .child(filters);

    if kind == "hebel" {
        let lever_tools = row()
            .gap(8.0)
            .center_y()
            .child(
                row()
                    .gap(4.0)
                    .child(super::projects::selected_button(
                        ghost("asse-view-list", messages::desktop_asse_list(), None, |s, _| {
                            s.asse.matrix = false;
                        }),
                        !state.asse.matrix,
                    ))
                    .child(super::projects::selected_button(
                        ghost("asse-view-matrix", messages::desktop_asse_matrix(), None, |s, _| {
                            s.asse.matrix = true;
                        }),
                        state.asse.matrix,
                    )),
            )
            .child(ghost(
                "asse-open-routinen",
                messages::desktop_asse_routines(),
                Some(&icons::CLOCK),
                |s, tx| s.show_heute_routines(tx),
            ));
        tools = tools.child(lever_tools);
    }
    root = root.child(tools);

    let list_res = state.visible_asset_list(kind);
    let assets = match list_res {
        Some(Ok(items)) => items,
        Some(Err(_)) => {
            return root
                .child(
                    label(
                        messages::desktop_asse_list_failed(),
                        BODY,
                        glut(),
                    )
                    .key("asse-list-error")
                    .role("alert")
                    .wrap(),
                )
                .child(row().child(ghost("asse-list-retry", messages::desktop_asse_retry(), None, |s, _| {
                    s.load_asse_list();
                })));
        }
        None => {
            return root.child(
                label(messages::desktop_asse_list_loading(), BODY, text_2())
                    .key("asse-list-loading")
                    .role("status"),
            );
        }
    };

    let filtered = !state.asse.search.text.trim().is_empty() || state.asse.status_filter.is_some();
    if assets.is_empty() {
        let action = if filtered {
            Some(ghost("asse-filter-reset", messages::desktop_asse_reset_filters(), None, |s, _| {
                s.asse.search.clear();
                s.asse.last_search.clear();
                s.asse.status_filter = None;
                s.load_asse_list();
            }))
        } else if state.asse.inline_add.is_none() {
            Some(ghost("asse-empty-create", create_label, Some(&icons::PLUS), |s, tx| {
                let form_id = s.asse.next_form_id();
                s.asse.inline_add = Some(InlineAdd {
                    form_id,
                    title: TextEdit::default(),
                });
                s.asse.inline_error = None;
                tx.focus("asse-inline-title", true);
            }))
        } else {
            None
        };
        return root.child(empty_tile(
            "asse-list-empty",
            if filtered {
                messages::desktop_asse_filtered_empty()
            } else {
                empty_copy
            },
            action,
        ));
    }

    if kind == "hebel" && state.asse.matrix {
        return root.child(lever_matrix_view(state, assets));
    }

    // Sort assets client-side (default Title ascending matches server order).
    let mut rows: Vec<&Asset> = assets.iter().collect();
    let asc = state.asse.sort_asc;
    rows.sort_by(|a, b| {
        let ord = match state.asse.sort_col {
            SortCol::Title => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
            SortCol::State => {
                if kind == "kontakt" {
                    a.last_contact.cmp(&b.last_contact)
                } else {
                    a.status.cmp(&b.status)
                }
            }
            SortCol::Value => a.value.cmp(&b.value),
            SortCol::Effort => a.effort.cmp(&b.effort),
            SortCol::Confidence => a.confidence.cmp(&b.confidence),
        };
        let ord = if asc { ord } else { ord.reverse() };
        ord.then_with(|| a.title.cmp(&b.title))
    });

    let state_w = if wide { 142.0 } else { 114.0 };
    let rate_w = if wide { 76.0 } else { 58.0 };
    let sort_btn = |col_id: SortCol, caption: &str, key: &str| {
        let active = state.asse.sort_col == col_id;
        let suffix = if active {
            if state.asse.sort_asc { " ↑" } else { " ↓" }
        } else {
            ""
        };
        row()
            .key(key)
            .role("button")
            .label(caption)
            .focusable(true)
            .press_on_return()
            .px(4.0)
            .py(3.0)
            .radius(6.0)
            .hover_fill(fill_1())
            .on_press_tx(move |s: &mut State, _| {
                if s.asse.sort_col == col_id {
                    s.asse.sort_asc = !s.asse.sort_asc;
                } else {
                    s.asse.sort_col = col_id;
                    s.asse.sort_asc = matches!(col_id, SortCol::Title | SortCol::State);
                }
            })
            .child(label(
                format!("{caption}{suffix}"),
                META,
                if active { text_1() } else { text_3() },
            ))
    };

    let state_col_label = if kind == "kontakt" {
        messages::desktop_asse_last_spoke()
    } else {
        messages::desktop_asse_state()
    };
    let head = row()
        .w_full()
        .px(14.0)
        .py(4.0)
        .gap(10.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .items_start()
                .child(sort_btn(SortCol::Title, category_label(kind), "asse-sort-title")),
        )
        .child(
            col()
                .w(state_w)
                .items_start()
                .child(sort_btn(SortCol::State, state_col_label, "asse-sort-state")),
        )
        .child(
            col()
                .w(rate_w)
                .items_start()
                .child(sort_btn(SortCol::Value, messages::desktop_asse_value(), "asse-sort-value")),
        )
        .child(
            col()
                .w(rate_w)
                .items_start()
                .child(sort_btn(SortCol::Effort, messages::desktop_asse_effort(), "asse-sort-effort")),
        )
        .child(
            col()
                .w(rate_w)
                .items_start()
                .child(sort_btn(SortCol::Confidence, messages::desktop_asse_confidence(), "asse-sort-confidence")),
        )
        .child(el().w(16.0));

    let mut table = col().key("asse-table").w_full().gap(6.0).child(head);
    for asset in rows {
        let id = asset.id.clone();
        let sub = asset
            .use_for
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| (!asset.summary.is_empty()).then_some(asset.summary.as_str()))
            .or_else(|| asset.expected_effect.as_deref().filter(|s| !s.is_empty()));
        let mut name_col = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(label(&asset.title, TITLE, text_1()).wrap());
        if let Some(sub) = sub {
            name_col = name_col.child(label(sub, META, text_2()).wrap());
        }
        if asset.agent_written {
            name_col = name_col.child(agent_mark(messages::labels_weight_easy_hint()));
        }
        let mut lead = row().grow(1.0).min_w(0.0).gap(10.0).center_y();
        if kind == "kontakt" {
            lead = lead.child(initial_badge(&asset.title));
        }
        lead = lead.child(name_col);

        let state_cell = if kind == "kontakt" {
            let txt = asset
                .last_contact
                .as_deref()
                .map(format_day)
                .unwrap_or_else(|| messages::desktop_asse_no_date().into());
            label(txt, META, text_2()).truncate()
        } else {
            asset_label(&asset.kind, asset.status.as_deref())
        };

        table = table.child(
            row()
                .key(format!("asse-row-{}", asset.id))
                .role("button")
                .label(&asset.title)
                .focusable(true)
                .press_on_return()
                .w_full()
                .min_h(64.0)
                .px(14.0)
                .py(10.0)
                .gap(10.0)
                .center_y()
                .radius(14.0)
                .fill(fill_1())
                .border(1.0, line())
                .hover_fill(fill_2())
                .press_scale(0.992)
                .focus_ring(2.0, 2.0, strom().alpha(0.7))
                .asset_open(id, None, asset.kind == "produkt")
                .child(lead)
                .child(col().w(state_w).min_w(state_w).child(state_cell))
                .child(col().w(rate_w).min_w(rate_w).child(rating_bars(messages::desktop_asse_value(), asset.value)))
                .child(col().w(rate_w).min_w(rate_w).child(rating_bars(messages::desktop_asse_effort(), asset.effort)))
                .child(
                    col()
                        .w(rate_w)
                        .min_w(rate_w)
                        .child(rating_bars(messages::desktop_asse_confidence(), asset.confidence)),
                )
                .child(icon(&icons::CHEVRON, 16.0, text_3())),
        );
    }
    root.child(table)
}

fn lever_matrix_view(state: &State, assets: &[Asset]) -> El {
    let mut grid = col()
        .key("asse-matrix")
        .w_full()
        .gap(5.0)
        .child(label(messages::desktop_asse_value(), META_STRONG, text_2()));

    for value in (1u8..=5).rev() {
        let mut line_row = row()
            .w_full()
            .gap(5.0)
            .items_stretch()
            .child(
                el().w(20.0)
                    .center()
                    .child(label(value.to_string(), MONO, text_2())),
            );
        for effort in 1u8..=5 {
            let entries: Vec<&Asset> = assets
                .iter()
                .filter(|a| a.value == value && a.effort == effort)
                .collect();
            let opportunity = value >= 4 && effort <= 2;
            let mut cell = col()
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
                .min_h(64.0)
                .padding(5.0)
                .center()
                .radius(10.0)
                .fill(if opportunity {
                    strom().alpha(0.11)
                } else {
                    fill_1()
                })
                .border(1.0, line());
            if entries.len() == 1 {
                let item = entries[0];
                let id = item.id.clone();
                let automated = item.status.as_deref() == Some("automatisiert");
                cell = cell.child(
                    row()
                        .key(format!("asse-matrix-item-{}", item.id))
                        .role("button")
                        .label(messages::desktop_asse_lever_matrix_label(effort, &item.title, value))
                        .focusable(true)
                        .press_on_return()
                        .w_full()
                        .min_h(40.0)
                        .px(6.0)
                        .py(5.0)
                        .gap(5.0)
                        .center()
                        .radius(8.0)
                        .fill(fill_2())
                        .border(1.0, line_strong())
                        .hover_fill(contrast().alpha(0.14))
                        .focus_ring(2.0, 2.0, strom().alpha(0.7))
                        .asset_open(id, None, false)
                        .children(automated.then(|| bead(strom(), 7.0)))
                        .child(
                            label(&item.title, META_STRONG, text_1())
                                .grow(1.0)
                                .min_w(0.0)
                                .shrink()
                                .wrap()
                                .max_lines(2),
                        ),
                );
            } else if entries.len() > 1 {
                let selected = state.asse.matrix_cell == Some((value, effort));
                let any_auto = entries
                    .iter()
                    .any(|a| a.status.as_deref() == Some("automatisiert"));
                let mut btn = row()
                    .key(format!("asse-matrix-cell-{value}-{effort}"))
                    .role("button")
                    .label(messages::desktop_asse_show_levers(entries.len() as i64))
                    .a11y_selected(selected)
                    .focusable(true)
                    .press_on_return()
                    .w_full()
                    .min_h(40.0)
                    .px(6.0)
                    .py(5.0)
                    .gap(5.0)
                    .center()
                    .radius(8.0)
                    .fill(fill_2())
                    .border(
                        1.0,
                        if selected { strom() } else { line_strong() },
                    )
                    .hover_fill(contrast().alpha(0.14))
                    .focus_ring(2.0, 2.0, strom().alpha(0.7))
                    .on_press_tx(move |s: &mut State, _| {
                        s.asse.matrix_cell = if selected { None } else { Some((value, effort)) };
                    })
                    .children(any_auto.then(|| bead(strom(), 7.0)))
                    .child(label(messages::desktop_asse_lever_count(entries.len() as i64), META_STRONG, text_1()));
                if selected {
                    btn = lit(btn);
                }
                cell = cell.child(btn);
            }
            line_row = line_row.child(cell);
        }
        grid = grid.child(line_row);
    }

    let mut x_ticks = row().w_full().gap(5.0).child(el().w(20.0));
    for level in 1..=5 {
        x_ticks = x_ticks.child(
            el().grow(1.0)
                .w(0.0)
                .center()
                .child(label(level.to_string(), MONO, text_2())),
        );
    }
    grid = grid
        .child(x_ticks)
        .child(row().w_full().justify_center().child(label(messages::desktop_asse_effort(), META_STRONG, text_2())));

    let mut frame = tile(col().w_full().padding(18.0).gap(12.0).radius(22.0)).child(grid);

    if let Some((val, eff)) = state.asse.matrix_cell {
        let mut chosen = row().w_full().gap(6.0).flex_wrap();
        for asset in assets.iter().filter(|a| a.value == val && a.effort == eff) {
            let actions = asset_actions(&asset.id, None, false);
            let auto = asset.status.as_deref() == Some("automatisiert");
            let button = actions.named_button(state, &format!("asse-matrix-pick-{}", asset.id),
                messages::capture_open(), &asset.title, None)
                .children(auto.then(|| bead(strom(), 7.0)));
            chosen = chosen.child(actions.menu(button));
        }
        frame = frame.child(chosen);
    }

    if assets.iter().any(|a| a.status.as_deref() == Some("automatisiert")) {
        frame = frame.child(
            row()
                .w_full()
                .justify_end()
                .gap(7.0)
                .center_y()
                .child(bead(strom(), 7.0))
                .child(label(messages::desktop_asse_automated(), META, text_2())),
        );
    }
    frame
}

// ============================================================================
// External Integration: Project Page & Task Detail Panel
// ============================================================================

pub fn project_assets_view(state: &State, slug: &str) -> Option<El> {
    let cards = state.asse.project_assets.get(slug)?;
    if cards.is_empty() {
        return None;
    }
    let mut stack = col().key("project-assets").w_full().gap(8.0);
    for card in cards {
        let id = card.id.clone();
        let metric = card.latest_metric.as_ref().map(|m| {
            col()
                .items_end()
                .child(label(format_number(m.value), STRONG, text_1()))
                .child(label(&m.label, META, text_2()))
        });
        let mut line = tile(
            row()
                .key(format!("project-asset-{}", card.id))
                .role("button")
                .label(&card.title)
                .focusable(true)
                .press_on_return()
                .w_full()
                .px(16.0)
                .py(12.0)
                .gap(14.0)
                .center_y()
                .radius(18.0)
                .hover_fill(fill_2())
                .focus_ring(2.0, 2.0, strom().alpha(0.7))
                .on_press_tx(move |s: &mut State, tx| {
                    s.open_asse_deep(Some(Tab::Produkte), Some(id.clone()), None, tx);
                }),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(asset_label(&card.kind, card.status.as_deref()))
                .child(label(&card.title, TITLE, text_1()).wrap())
                .children(
                    card.newest_win
                        .as_deref()
                        .map(|w| label(w, META, text_2()).wrap()),
                ),
        )
        .children(metric)
        .child(icon(&icons::CHEVRON, 16.0, text_3()));
        line = line.press_scale(0.99);
        stack = stack.child(line);
    }
    Some(stack)
}

pub fn task_routine_link(task: &Task) -> Option<El> {
    let routine = task.routine.as_ref()?;
    let caption = messages::desktop_asse_routine_from(&routine.title);
    Some(
        row()
            .key("task-routine-link")
            .role("button")
            .label(&caption)
            .focusable(true)
            .press_on_return()
            .gap(6.0)
            .center_y()
            .px(8.0)
            .py(4.0)
            .radius(8.0)
            .hover_fill(fill_1())
            .focus_ring(2.0, 2.0, strom().alpha(0.7))
            // As on the web, a task's routine opens the routines under Heute.
            .on_press_tx(|s: &mut State, tx| {
                s.panel = None;
                s.show_heute_routines(tx);
            })
            .child(icon(&icons::CLOCK, 13.0, text_2()))
            .child(label(caption, META, text_2()).wrap()),
    )
}

// ============================================================================
// Overlays (Detail sheet, Connect dialog, Win capture, Local picker)
// ============================================================================

pub fn overlays(state: &State, look: Look, cx: &Cx<State>) -> Vec<El> {
    let mut out = Vec::new();
    let (width, _height) = cx.window_size();
    let insets = cx.chrome_insets();
    if state.asse.detail_id.is_some() {
        out.push(super::asse_detail::sheet(state, look, insets, width));
    }
    if state.asse.connect.is_some() {
        out.push(super::asse_connections::connect_dialog(state, look));
    }
    out
}

pub fn modal_overlays(state: &State, look: Look) -> Vec<El> {
    let mut out = Vec::new();
    if state.asse.win_capture.is_some() {
        out.push(super::asse_wins::capture_dialog(state, look));
    }
    if let Some(pick) = &state.asse.pick {
        out.push(pick_overlay(state, pick, look));
    }
    out
}

fn pick_overlay(state: &State, pick: &AssePick, look: Look) -> El {
    let map_nodes: &[asse::MapNode] = state
        .asse
        .map
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .map_or(&[], |m| m.nodes.as_slice());
    let data = state.model.data.as_ref();

    let (title, options): (&str, Vec<(String, Option<String>)>) = match pick {
        AssePick::ListStatus => {
            let kind = state.asse.tab.kind().unwrap_or("produkt");
            let mut list = vec![(messages::desktop_asse_all_states().into(), None)];
            list.extend(
                states_for_kind(kind)
                    .iter()
                    .map(|s| (asset_state_label(s).into(), Some((*s).into()))),
            );
            (messages::desktop_asse_filter_state(), list)
        }
        AssePick::WinFilterKind => {
            let mut list = vec![(messages::desktop_asse_all_kinds().into(), None)];
            list.extend(
                asse::win_kinds()
                    .iter()
                    .map(|(k, l)| ((*l).into(), Some((*k).into()))),
            );
            (messages::desktop_asse_win_type(), list)
        }
        AssePick::WinFilterOf => {
            let mut list = vec![(messages::desktop_asse_all_aces().into(), None)];
            list.extend(
                map_nodes
                    .iter()
                    .filter(|n| n.kind != "project" && n.kind != "idea")
                    .map(|n| (n.title.clone(), Some(n.id.clone()))),
            );
            (messages::desktop_asse_filter_wins_by_ace(), list)
        }
        AssePick::AssetStatus => {
            let kind = state
                .asse
                .editing
                .as_ref()
                .map_or("produkt", |f| f.kind.as_str());
            let list = states_for_kind(kind)
                .iter()
                .map(|s| (asset_state_label(s).into(), Some((*s).into())))
                .collect();
            (messages::desktop_asse_state(), list)
        }
        AssePick::AssetProject => {
            let mut list = vec![(messages::desktop_asse_no_project().into(), None)];
            if let Some(d) = data {
                list.extend(
                    d.projects
                        .iter()
                        .map(|p| (p.name.clone(), Some(p.slug.clone()))),
                );
            }
            (messages::labels_field_project(), list)
        }
        AssePick::ConnectFrom => {
            let skip = state
                .asse
                .connect
                .as_ref()
                .map(|c| c.to.as_str())
                .unwrap_or("");
            let list = map_nodes
                .iter()
                .filter(|n| n.id != skip)
                .map(|n| {
                    (
                        format!("{} · {}", n.title, asse::node_kind_label(&n.kind)),
                        Some(n.id.clone()),
                    )
                })
                .collect();
            (messages::desktop_asse_choose_source(), list)
        }
        AssePick::ConnectTo => {
            let skip = state
                .asse
                .connect
                .as_ref()
                .map(|c| c.from.as_str())
                .unwrap_or("");
            let list = map_nodes
                .iter()
                .filter(|n| n.id != skip)
                .map(|n| {
                    (
                        format!("{} · {}", n.title, asse::node_kind_label(&n.kind)),
                        Some(n.id.clone()),
                    )
                })
                .collect();
            (messages::desktop_asse_choose_target(), list)
        }
        AssePick::WinKind => {
            let list = asse::win_kinds()
                .iter()
                .map(|(k, l)| ((*l).into(), Some((*k).into())))
                .collect();
            (messages::desktop_asse_type(), list)
        }
        AssePick::WinOf => {
            let mut list = vec![(messages::desktop_asse_no_association().into(), None)];
            list.extend(map_nodes.iter().map(|n| {
                (
                    format!("{} · {}", n.title, asse::node_kind_label(&n.kind)),
                    Some(n.id.clone()),
                )
            }));
            (messages::desktop_asse_belongs_to(), list)
        }
        AssePick::WinContact => {
            let mut list = vec![(messages::desktop_asse_no_contact().into(), None)];
            list.extend(
                map_nodes
                    .iter()
                    .filter(|n| n.kind == "kontakt")
                    .map(|n| {
                        (
                            n.title.clone(),
                            Some(n.id.strip_prefix("asset:").unwrap_or(&n.id).to_string()),
                        )
                    }),
            );
            (messages::desktop_asse_by(), list)
        }
        AssePick::RoutineProject => {
            let list = data
                .map(|d| {
                    d.projects
                        .iter()
                        .map(|p| (p.name.clone(), Some(p.slug.clone())))
                        .collect()
                })
                .unwrap_or_default();
            (messages::desktop_asse_choose_project(), list)
        }
        AssePick::RoutineAssignee => {
            let list = data
                .map(|d| {
                    d.actors
                        .iter()
                        .filter(|a| a.disabled_at.is_none())
                        .map(|a| {
                            let label = if a.agent() {
                                messages::desktop_asse_agent_name(&a.name)
                            } else {
                                a.name.clone()
                            };
                            (label, Some(a.handle.clone()))
                        })
                        .collect()
                })
                .unwrap_or_default();
            (messages::desktop_asse_assignee(), list)
        }
        AssePick::RoutineWeight => (
            messages::labels_field_weight(),
            vec![
                (messages::desktop_asse_easy().into(), Some("easy".into())),
                (messages::desktop_asse_challenging().into(), Some("hard".into())),
                (messages::labels_weight_big().into(), Some("big".into())),
            ],
        ),
        AssePick::RoutineLever => {
            let mut list = vec![(messages::desktop_asse_no_lever().into(), None)];
            for lever in &state.asse.levers {
                list.push((lever.title.clone(), Some(lever.id.clone())));
            }
            if list.len() == 1 {
                for node in map_nodes.iter().filter(|n| n.kind == "hebel") {
                    list.push((
                        node.title.clone(),
                        Some(node.id.strip_prefix("asset:").unwrap_or(&node.id).to_string()),
                    ));
                }
            }
            (messages::desktop_asse_lever(), list)
        }
    };

    let mut list = col()
        .key("asse-pick-options")
        .role("listbox")
        .w_full()
        .max_h(360.0)
        .gap(2.0)
        .scroll(ScrollSpec { stick_bottom: false });
    for (idx, (caption, value)) in options.into_iter().enumerate() {
        list = list.child(
            row()
                .key(format!("asse-pick-{idx}"))
                .role("option")
                .label(&caption)
                .focusable(true)
                .press_on_return()
                .w_full()
                .min_h(38.0)
                .px(12.0)
                .py(8.0)
                .center_y()
                .radius(10.0)
                .hover_fill(fill_2())
                .focus_ring(2.0, 2.0, strom().alpha(0.7))
                .on_press_tx(move |s: &mut State, _| s.apply_asse_pick(value.clone()))
                .child(label(caption, BODY, text_1()).w_full().wrap()),
        );
    }

    let dialog = super::sheets::rise(
        theme::sheet(
            col()
                .key("asse-picker")
                .role("dialog")
                .label(title)
                .w(380.0)
                .padding(14.0)
                .gap(8.0)
                .radius(22.0),
            look.blur,
        )
        .child(
            row()
                .w_full()
                .center_y()
                .child(label(title, TITLE, text_1()).grow(1.0).px(6.0))
                .child(round("asse-pick-close", messages::common_close(), &icons::CLOSE, |s, _| {
                    s.asse.pick = None;
                })),
        )
        .child(list),
        look,
        14.0,
    );

    super::sheets::dismissible_scrim("asse-pick-overlay", |s, _| { s.asse.pick = None; }).child(layer().center().child(dialog))
}

// ============================================================================
// Headless Scenes for smoke.py and visual verification
// ============================================================================

/// Every Asse scene signs in as Toni Hartwig (`Mock::as_toni`).
fn as_toni(state: &mut State) {
    if let Some(mock) = &mut state.mock {
        mock.as_toni();
        if let Ok(snapshot) = crate::api::Api::snapshot(mock) {
            state.model.replace(snapshot);
        }
    }
}

pub fn scene_overview(state: &mut State) {
    as_toni(state);
    state.show(Screen::Asse, &mut Tx::default());
}

pub fn scene_produkte(state: &mut State) {
    as_toni(state);
    let tx = &mut Tx::default();
    state.show(Screen::Asse, tx);
    state.show_asse_tab(Tab::Produkte, tx);
}

pub fn scene_kontakte(state: &mut State) {
    as_toni(state);
    let tx = &mut Tx::default();
    state.show(Screen::Asse, tx);
    state.show_asse_tab(Tab::Kontakte, tx);
}

pub fn scene_hebel(state: &mut State) {
    as_toni(state);
    let tx = &mut Tx::default();
    state.show(Screen::Asse, tx);
    state.show_asse_tab(Tab::Hebel, tx);
}

pub fn scene_matrix(state: &mut State) {
    as_toni(state);
    let tx = &mut Tx::default();
    state.show(Screen::Asse, tx);
    state.show_asse_tab(Tab::Hebel, tx);
    state.asse.matrix = true;
}

pub fn scene_erfolge(state: &mut State) {
    as_toni(state);
    let tx = &mut Tx::default();
    state.show(Screen::Asse, tx);
    state.show_asse_tab(Tab::Erfolge, tx);
}

pub fn scene_routinen(state: &mut State) {
    as_toni(state);
    state.show_heute_routines(&mut Tx::default());
}

pub fn scene_detail(state: &mut State) {
    as_toni(state);
    let tx = &mut Tx::default();
    state.show(Screen::Asse, tx);
    state.show_asse_tab(Tab::Produkte, tx);
    state.open_asset_detail("11111111-1111-4111-8111-000000000001".into(), tx);
}

pub fn scene_empty(state: &mut State) {
    as_toni(state);
    if let Some(mock) = &mut state.mock {
        mock.clear_asse();
    }
    state.show(Screen::Asse, &mut Tx::default());
}

pub fn scene_error(state: &mut State) {
    as_toni(state);
    let tx = &mut Tx::default();
    state.show(Screen::Asse, tx);
    state.asse.overview = Some(Err(crate::api::ApiError::local(
        messages::desktop_asse_unreachable(),
    )));
}

pub(super) fn trim_json_opt(s: &str) -> serde_json::Value {
    let t = s.trim();
    if t.is_empty() {
        serde_json::Value::Null
    } else {
        json!(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Api;

    #[test]
    fn asset_controls_wait_for_the_selected_live_detail() {
        let mut state = State::new();
        let mut tx = Tx::default();
        for control in [AssetControl::Metric, AssetControl::Edit] {
            state.asse.detail_id = Some("asset".into());
            state.show_asset_control("asset", control, &mut tx);
            assert!(state.asse.metric_form.is_none() && state.asse.editing.is_none());
            state.asse.detail = Some(Ok(Box::new(AssetDetail {
                id: "asset".into(),
                kind: "produkt".into(),
                ..Default::default()
            })));
            assert!(state.apply_asset_control(&mut tx));
            match control {
                AssetControl::Metric => assert!(state.asse.metric_form.is_some()),
                AssetControl::Edit | AssetControl::Archive => assert!(state.asse.editing.is_some()),
            }
            state.close_asset_detail(&mut tx);
        }
    }

    #[test]
    fn parses_asse_deep_links() {
        use crate::desktop::{Target, parse_link};
        assert_eq!(parse_link("zack://asse"), Some(Target::Screen(Screen::Asse)));
        // The web has no map any more; an old link lands on the overview.
        assert_eq!(
            parse_link("zack://asse/karte"),
            Some(Target::Asse { tab: Some(Tab::Overview), asset: None, win: None })
        );
        assert_eq!(parse_link("zack://asse/routinen"), Some(Target::Routines));
        assert_eq!(parse_link("zack://heute/routinen"), Some(Target::Routines));
        assert_eq!(
            parse_link("zack://asse/ass/11111111-1111-4111-8111-000000000001"),
            Some(Target::Asse {
                tab: None,
                asset: Some("11111111-1111-4111-8111-000000000001".into()),
                win: None
            })
        );
        assert_eq!(
            parse_link("zack://asse/erfolg/w-1"),
            Some(Target::Asse {
                tab: Some(Tab::Erfolge),
                asset: None,
                win: Some("w-1".into())
            })
        );
    }

    #[test]
    fn gs_shortcut_opens_asse_and_tabs_switch() {
        let mut state = State::new();
        let mut mock = crate::mock::Mock::new();
        state.model.data = mock.snapshot().ok();
        state.mock = Some(mock);
        let mut tx = Tx::default();
        assert!(state.sequence_key('g', &mut tx));
        assert!(state.sequence_key('s', &mut tx));
        assert_eq!(state.model.screen, Screen::Asse);
        assert!(state.settings.is_none());
        assert_eq!(state.asse.tab, Tab::Overview);
        assert!(state.asse.overview.as_ref().is_some_and(Result::is_ok));
        let gs: Vec<_> = crate::keys::KEYS.iter().filter(|b| b.keys.contains(&"g s")).map(|b| b.id).collect();
        assert_eq!(gs, ["nav.asse"]);
        assert_eq!(crate::keys::nav_screen("nav.asse"), Some(Screen::Asse));
        state.show_asse_tab(Tab::Hebel, &mut tx);
        assert_eq!(state.asse.tab, Tab::Hebel);
        assert_eq!(state.asse_path(), "/asse?tab=hebel");
    }

    #[test]
    fn mock_asse_crud_and_undo_round_trip() {
        let mut mock = crate::mock::Mock::new();
        let created = mock
            .edit(Edit::Asse(AsseEdit::CreateAsset {
                kind: "produkt".into(),
                title: "Testprodukt".into(),
            }))
            .unwrap();
        let id = created.created_id.expect("created asset id");
        mock.edit(Edit::Asse(AsseEdit::RateAsset {
            id: id.clone(),
            value: Some(5),
            effort: Some(1),
            confidence: Some(4),
        }))
        .unwrap();
        mock.edit(Edit::Asse(AsseEdit::AddMetric {
            id: id.clone(),
            label: "Nutzer".into(),
            value: 42.0,
            at: Some("2026-12-08".into()),
        }))
        .unwrap();
        let Loaded::Asse(AsseLoaded::Detail(detail)) =
            mock.load(&Page::Asse(AssePage::Detail(id.clone()))).unwrap()
        else {
            panic!("expected detail");
        };
        assert_eq!(detail.value, 5);
        assert_eq!(detail.metrics.len(), 1);
        assert_eq!(detail.metrics[0].value, 42.0);
        // Undo removes the metric
        mock.edit(Edit::Undo(crate::api::Undo::AsseMock)).unwrap();
        let Loaded::Asse(AsseLoaded::Detail(detail)) =
            mock.load(&Page::Asse(AssePage::Detail(id))).unwrap()
        else {
            panic!("expected detail");
        };
        assert!(detail.metrics.is_empty());
    }

    #[test]
    fn stale_form_completion_and_failure_do_not_touch_later_draft() {
        let mut state = State::new();
        let mut tx = Tx::default();

        // Asset edit A submitted, then replaced by asset edit B.
        let mut title_a = TextEdit::default();
        title_a.text = "Alt A".into();
        let form_a = AssetEditForm {
            baseline: Default::default(),
            form_id: state.asse.next_form_id(),
            id: "asset-a".into(),
            kind: "produkt".into(),
            title: title_a,
            summary: TextEdit::default(),
            status: Some("aktiv".into()),
            project: None,
            relationship: TextEdit::default(),
            use_for: TextEdit::default(),
            last_contact: TextEdit::default(),
            expected_effect: TextEdit::default(),
            value: 3,
            effort: 2,
            confidence: 4,
            tags: TextEdit::default(),
            notes: TextEdit::default(),
            error: None,
        };
        let rev_a = form_a.rev();
        let mut title_b = TextEdit::default();
        title_b.text = "Entwurf B".into();
        let form_b = AssetEditForm {
            baseline: Default::default(),
            form_id: state.asse.next_form_id(),
            id: "asset-b".into(),
            kind: "produkt".into(),
            title: title_b,
            summary: TextEdit::default(),
            status: Some("aktiv".into()),
            project: None,
            relationship: TextEdit::default(),
            use_for: TextEdit::default(),
            last_contact: TextEdit::default(),
            expected_effect: TextEdit::default(),
            value: 4,
            effort: 2,
            confidence: 3,
            tags: TextEdit::default(),
            notes: TextEdit::default(),
            error: None,
        };
        state.asse.editing = Some(form_b);

        // A's failure must not attach its error to B.
        assert!(!state.asse_edit_failed(&Action::AssetUpdated(rev_a, form_a.values().map(str::to_owned)), "Fehler A"));
        assert_eq!(state.asse.editing.as_ref().unwrap().error, None);
        // A's success must not clear B.
        state.asse_edited(Action::AssetUpdated(rev_a, form_a.values().map(str::to_owned)), &crate::api::Outcome::default(), &mut tx);
        assert_eq!(state.asse.editing.as_ref().unwrap().id, "asset-b");

        // Same isolation for wins: open A, replace with B, finish A.
        state.open_win_capture(None, None, &mut tx);
        let win_a = state.asse.win_capture.as_ref().unwrap().rev();
        state.open_win_capture(None, None, &mut tx);
        state.asse.win_capture.as_mut().unwrap().sentence.text = "Neuer Erfolg B".into();
        assert!(!state.asse_edit_failed(&Action::WinAdded(win_a, Default::default()), "Win-Fehler"));
        assert_eq!(state.asse.win_capture.as_ref().unwrap().error, None);
        state.asse_edited(Action::WinAdded(win_a, Default::default()), &crate::api::Outcome::default(), &mut tx);
        assert_eq!(
            state.asse.win_capture.as_ref().unwrap().sentence.text,
            "Neuer Erfolg B"
        );
    }

    #[test]
    fn switching_asset_tab_does_not_relabel_cached_list_before_response() {
        let mut state = State::new();
        let mut tx = Tx::default();
        // Simulate live mode (no mock): switching tabs queues requests without synchronous replies.
        state.model.screen = Screen::Asse;
        state.asse.tab = Tab::Produkte;
        let prod_key = ListKey { kind: "produkt".into(), status: None, query: None };
        let prod = Asset {
            id: "p-1".into(),
            kind: "produkt".into(),
            title: "Glasurfächer".into(),
            ..Default::default()
        };
        state.asse.list = Some((prod_key, Ok(vec![prod.clone()])));

        state.show_asse_tab(Tab::Kontakte, &mut tx);
        // Cached list must still be tagged as produkt, never relabeled as kontakt.
        assert_eq!(
            state.asse.list.as_ref().map(|(k, _)| k.kind.as_str()),
            Some("produkt")
        );
        // A late produkt response arriving after switching to Kontakte must be ignored.
        state.asse_loaded(
            AssePage::List { kind: "produkt".into(), status: None, query: None },
            Ok(Loaded::Asse(AsseLoaded::List(vec![prod]))),
        );
        assert_eq!(
            state.asse.list.as_ref().map(|(k, _)| k.kind.as_str()),
            Some("produkt")
        );
    }

    #[test]
    fn expanded_routine_histories_refresh_on_periodic_snapshot() {
        let mut state = State::new();
        let mut mock = crate::mock::Mock::new();
        let snap = mock.snapshot().unwrap();
        state.model.data = Some(snap.clone());
        state.mock = Some(mock);
        let mut tx = Tx::default();
        state.show_heute_routines(&mut tx);

        // Expand r-1 and inject a stale cached run list.
        state.asse.expanded_runs.insert("r-1".into());
        state.asse.routine_runs.insert("r-1".into(), Ok(Vec::new()));
        assert!(state.asse.routine_runs["r-1"].as_ref().unwrap().is_empty());

        // Periodic refresh reloads visible expanded histories alongside routine summaries.
        state.snapshot(Ok(snap));
        assert!(
            !state.asse.routine_runs["r-1"].as_ref().unwrap().is_empty(),
            "expanded routine history should refresh on snapshot"
        );
    }

    #[test]
    fn win_capture_layers_above_panel_and_composer_and_restores_focus() {
        let mut state = State::new();
        let mut mock = crate::mock::Mock::new();
        let snap = mock.snapshot().unwrap();
        let task = snap.tasks[0].clone();
        state.model.data = Some(snap);
        state.mock = Some(mock);
        let mut tx = Tx::default();

        // Open task panel, then open WinCapture from palette.
        state.open_panel(task, &mut tx);
        state.open_win_capture(None, None, &mut tx);
        let look = Look { vibrancy: false, blur: false, reduced: false };
        assert!(!modal_overlays(&state, look).is_empty());
        assert!(state.panel.is_some());

        // Escape closes WinCapture first without closing the panel underneath.
        crate::capture_draft_tests::escape(&mut state, &mut tx);
        assert!(state.asse.win_capture.is_none());
        assert!(state.panel.is_some());

        // Same when composer is open.
        state.open_composer(&mut tx);
        state.open_win_capture(None, None, &mut tx);
        crate::capture_draft_tests::escape(&mut state, &mut tx);
        assert!(state.asse.win_capture.is_none());
        assert!(state.composer);
    }

    #[test]
    fn opening_targeted_win_clears_filters_and_scrolls_to_card() {
        let mut state = State::new();
        let mut mock = crate::mock::Mock::new();
        state.model.data = mock.snapshot().ok();
        state.mock = Some(mock);
        let mut tx = Tx::default();

        state.show(Screen::Asse, &mut tx);
        state.show_asse_tab(Tab::Erfolge, &mut tx);
        state.asse.win_kind_filter = Some("lob".into());
        state.asse.win_of_filter = Some("asset:11111111-1111-4111-8111-000000000001".into());
        state.load_asse_wins();

        // Target a win of a different kind ("launch").
        let target = "w-2".to_string();
        state.open_asse_deep(Some(Tab::Erfolge), None, Some(target.clone()), &mut tx);

        assert_eq!(state.asse.win_kind_filter, None);
        assert_eq!(state.asse.win_of_filter, None);
        assert_eq!(state.asse.win_focus.as_deref(), Some(target.as_str()));
        assert_eq!(state.asse.pending_win_scroll, None);
        let wins = state.asse.wins.as_ref().unwrap().1.as_ref().unwrap();
        assert!(wins.iter().any(|w| w.id == target));
    }

    #[test]
    fn stale_failure_does_not_mark_revised_draft() {
        let mut state = State::new();
        let mut tx = Tx::default();

        // Submit a win, keep editing the same form while the save is pending, then it fails.
        state.open_win_capture(None, None, &mut tx);
        state.asse.win_capture.as_mut().unwrap().sentence.text = "Erster Satz".into();
        let submitted = state.asse.win_capture.as_ref().unwrap().rev();
        state.asse.win_capture.as_mut().unwrap().sentence.text = "Überarbeiteter Satz".into();
        assert!(!state.asse_edit_failed(&Action::WinAdded(submitted, Default::default()), "Speichern fehlgeschlagen"));
        assert_eq!(state.asse.win_capture.as_ref().unwrap().error, None);
        // The unchanged draft still gets its own error.
        state.asse.win_capture.as_mut().unwrap().sentence.text = "Erster Satz".into();
        assert!(state.asse_edit_failed(&Action::WinAdded(submitted, Default::default()), "Speichern fehlgeschlagen"));

        // Same for the inline asset add.
        let form_id = state.asse.next_form_id();
        let mut title = TextEdit::default();
        title.text = "Alt".into();
        state.asse.inline_add = Some(InlineAdd { form_id, title });
        let submitted = state.asse.inline_add.as_ref().unwrap().rev();
        state.asse.inline_add.as_mut().unwrap().title.text = "Neu".into();
        assert!(!state.asse_edit_failed(
            &Action::AssetCreated { kind: "produkt".into(), form: submitted },
            "Fehler"
        ));
        assert_eq!(state.asse.inline_error, None);
    }

    #[test]
    fn changed_filter_shows_loading_instead_of_other_filters_rows() {
        let mut state = State::new();
        state.model.screen = Screen::Asse;
        state.asse.tab = Tab::Produkte;
        let prod = Asset { id: "p-1".into(), kind: "produkt".into(), title: "Baustein".into(), ..Default::default() };
        state.asse.list = Some((
            ListKey { kind: "produkt".into(), status: None, query: None },
            Ok(vec![prod]),
        ));
        assert!(state.visible_asset_list("produkt").is_some());
        // Typing a search keeps the previous rows until the narrower list arrives.
        state.asse.search.text = "Bau".into();
        assert!(state.visible_asset_list("produkt").is_some());
        // Another status filter must not show the unfiltered rows.
        state.asse.status_filter = Some("archiviert".into());
        assert!(state.visible_asset_list("produkt").is_none());

        state.asse.tab = Tab::Erfolge;
        state.asse.wins = Some((WinsKey { kind: None, of: None }, Ok(vec![Win::default()])));
        assert!(state.visible_wins().is_some());
        state.asse.win_kind_filter = Some("lob".into());
        assert!(state.visible_wins().is_none());
    }

    #[test]
    fn targeted_win_missing_from_cache_waits_for_fresh_wall() {
        let mut state = State::new();
        let mut tx = Tx::default();
        // Live mode: requests are queued, responses arrive later.
        state.model.screen = Screen::Asse;
        state.asse.tab = Tab::Erfolge;
        let win = |id: &str| Win { id: id.into(), sentence: "Satz".into(), kind: "lob".into(), ..Default::default() };
        state.asse.wins = Some((WinsKey { kind: None, of: None }, Ok(vec![win("w-1")])));

        state.open_asse_deep(Some(Tab::Erfolge), None, Some("w-neu".into()), &mut tx);
        // The cached wall lacks the backdated win: the target stays pending.
        assert_eq!(state.asse.pending_win_scroll.as_deref(), Some("w-neu"));
        assert!(!state.poll_asse(&mut tx));
        assert_eq!(state.asse.pending_win_scroll.as_deref(), Some("w-neu"));

        // The fresh response holds it: the card is scrolled to.
        state.asse_loaded(
            AssePage::Wins { kind: None, of: None },
            Ok(Loaded::Asse(AsseLoaded::Wins(vec![win("w-1"), win("w-neu")]))),
        );
        assert!(state.poll_asse(&mut tx));
        assert_eq!(state.asse.pending_win_scroll, None);

        // A target the fresh wall does not hold stops waiting.
        state.open_asse_deep(Some(Tab::Erfolge), None, Some("w-weg".into()), &mut tx);
        assert_eq!(state.asse.pending_win_scroll.as_deref(), Some("w-weg"));
        state.asse_loaded(
            AssePage::Wins { kind: None, of: None },
            Ok(Loaded::Asse(AsseLoaded::Wins(vec![win("w-1")]))),
        );
        state.poll_asse(&mut tx);
        assert_eq!(state.asse.pending_win_scroll, None);
    }

    #[test]
    fn deleted_routine_stops_history_refresh() {
        let mut state = State::new();
        let mut mock = crate::mock::Mock::new();
        state.model.data = mock.snapshot().ok();
        state.mock = Some(mock);
        let mut tx = Tx::default();
        state.show_heute_routines(&mut tx);

        // r-weg was expanded, then deleted elsewhere.
        state.asse.expanded_runs.insert("r-1".into());
        state.asse.expanded_runs.insert("r-weg".into());
        state.asse.routine_runs.insert("r-weg".into(), Ok(Vec::new()));
        state.load_heute_routines();

        assert!(!state.asse.expanded_runs.contains("r-weg"));
        assert!(!state.asse.routine_runs.contains_key("r-weg"), "no history request for a deleted routine");
        assert!(state.asse.expanded_runs.contains("r-1"));
        assert!(state.asse.routine_runs.contains_key("r-1"));

        // A history response still in flight for the deleted routine does not bring it back.
        state.asse_loaded(
            AssePage::RoutineRuns("r-weg".into()),
            Ok(Loaded::Asse(AsseLoaded::RoutineRuns(Vec::new()))),
        );
        assert!(!state.asse.routine_runs.contains_key("r-weg"));
    }

    fn mock_state() -> State {
        let mut state = State::new();
        let mut mock = crate::mock::Mock::new();
        state.model.data = mock.snapshot().ok();
        state.mock = Some(mock);
        state
    }

    fn switch_area(state: &mut State, id: &str, enabled: bool) {
        let data = state.model.data.as_mut().unwrap();
        match data.areas.iter_mut().find(|area| area.id == id) {
            Some(area) => area.enabled = enabled,
            None => data.areas.push(crate::api::AreaSetting {
                id: id.into(),
                name: id.into(),
                description: String::new(),
                hides: String::new(),
                enabled,
            }),
        }
    }

    #[test]
    fn rare_views_sit_behind_more_and_light_it_when_open() {
        let mut state = mock_state();
        let mut tx = Tx::default();
        state.show(Screen::Asse, &mut tx);
        assert_eq!(Tab::TABS, [Tab::Overview, Tab::Kontakte, Tab::Erfolge]);
        assert_eq!(Tab::MORE, [Tab::Produkte, Tab::Hebel]);
        state.asse.more_open = true;
        state.show_asse_tab(Tab::Produkte, &mut tx);
        assert!(!state.asse.more_open, "choosing a view folds the menu");
        state.asse.more_open = true;
        assert!(state.back_asse(&mut tx), "Escape folds it too");
        assert!(!state.asse.more_open);
    }

    #[test]
    fn routines_live_under_heute_and_navigation_returns_to_the_day() {
        let mut state = mock_state();
        let mut tx = Tx::default();
        state.show(Screen::Asse, &mut tx);
        state.show_heute_routines(&mut tx);
        assert_eq!(state.model.screen, Screen::Today);
        assert!(state.heute_routines_shown());
        assert!(state.asse.routines.as_ref().is_some_and(Result::is_ok));
        // G H (or the rail) opens Heute on the day's tasks, as the web's plain link does.
        state.show(Screen::Today, &mut tx);
        assert!(!state.heute_routines_shown());
    }

    #[test]
    fn routines_stay_when_asse_is_off_without_a_lever() {
        let mut state = mock_state();
        switch_area(&mut state, "asse", false);
        let mut tx = Tx::default();
        state.show_heute_routines(&mut tx);
        assert!(state.heute_routines_shown());
        assert!(state.asse.routines.as_ref().is_some_and(Result::is_ok));
        assert!(state.asse.levers.is_empty(), "no lever list is asked for");
        state.open_routine_form(None, None, &mut tx);
        let form = state.asse.routine_form.as_mut().unwrap();
        form.title.text = "Belege sammeln".into();
        // A lever left in the form from before is not sent while the area is off.
        form.asset_id = Some("11111111-1111-4111-8111-000000000008".into());
        state.save_routine_form(&mut tx);
        state.load_heute_routines();
        let created = state.asse.routines.as_ref().unwrap().as_ref().unwrap().iter()
            .find(|r| r.title == "Belege sammeln").cloned().expect("created");
        assert!(created.asset_id.is_none());
    }

    #[test]
    fn asse_switched_off_closes_every_door() {
        let mut state = mock_state();
        switch_area(&mut state, "asse", false);
        let mut tx = Tx::default();
        state.show(Screen::Today, &mut tx);
        assert!(state.sequence_key('g', &mut tx));
        state.sequence_key('s', &mut tx);
        assert_eq!(state.model.screen, Screen::Today);
        state.open_asse_deep(Some(Tab::Erfolge), Some("11111111-1111-4111-8111-000000000001".into()), None, &mut tx);
        assert_eq!(state.model.screen, Screen::Today);
        assert!(state.asse.detail_id.is_none());
        assert!(state.asse.overview.is_none(), "no asset call is made");
    }

    #[test]
    fn a_product_that_is_a_project_opens_the_project() {
        let mut state = mock_state();
        let mut tx = Tx::default();
        state.show(Screen::Asse, &mut tx);
        let data = state.asse.overview.as_ref().unwrap().as_ref().unwrap();
        let product = data.products.iter().find(|p| p.project.is_some()).expect("a product with a project").clone();
        let slug = product.project.clone().unwrap();
        assert!(state.model.data.as_ref().unwrap().projects.iter().any(|p| p.slug == slug));
    }
}
