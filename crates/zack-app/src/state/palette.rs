//! Cmd K: what it finds and in which order.
use super::*;
use crate::actions::{On, Row};

pub type PalRow = Result<PalItem, &'static str>;
#[derive(Clone, Debug)]
pub struct PalItem {
    pub glyph: Glyph,
    pub text: String,
    pub number: String,
    pub draft: bool,
    pub keys: &'static str,
    pub act: Act,
}

/// Every action of this part. `Act::Palette` carries it.
#[derive(Clone, Debug)]
pub enum Do {}
/// What this part remembers while the window is open.
#[derive(Clone, Debug, Default)]
pub struct Local {}

/// The rows for right-click, Cmd K and keys.
pub fn rows(_: &State, _: &On) -> Vec<Row> {
    vec![]
}

impl State {
    pub(super) fn palette(&mut self, act: Do) {
        match act {}
    }

    pub(super) fn open_palette(&mut self) {
        self.query.clear();
        self.team = false;
        self.ov = Some(Overlay::Palette { sel: 0 });
    }

    // ── Command palette ────────────────────────────────────────────────────

    fn commands(&self) -> Vec<PalItem> {
        let c = |text: &str, icon, act, keys| PalItem {
            glyph: Glyph::Icon(icon),
            text: text.into(),
            number: String::new(),
            draft: false,
            keys,
            act,
        };
        let mut v = vec![
            c("New issue", &icons::PLUS, Act::New(String::new()), "C"),
            c("Go to Inbox", &icons::INBOX, Act::Go(Screen::Inbox), "G I"),
            c("Go to My Issues", &icons::USER, Act::Go(Screen::My), "G M"),
            c(
                "Go to All Issues",
                &icons::ISSUES,
                Act::Go(Screen::Issues),
                "G A",
            ),
            c(
                "Go to Projects",
                &icons::PROJECT,
                Act::Go(Screen::Projects),
                "G P",
            ),
            c("Go to Views", &icons::VIEWS, Act::Go(Screen::Views), "G V"),
            c(
                "Go to Wiki & Memory",
                &icons::WIKI,
                Act::Go(Screen::Wiki),
                "G W",
            ),
            c(
                "Go to Agents & Vault",
                &icons::KEY,
                Act::Go(Screen::Agents),
                "G K",
            ),
            c(
                "Open roadmap",
                &icons::CAL2,
                Act::ProjectTab(PTab::Roadmap),
                "",
            ),
            c("New project", &icons::PROJECT, Act::NewProject, ""),
        ];
        if self.proj.is_some() {
            v.push(c(
                "Add contact",
                &icons::USERS,
                Act::Contact(ContactAct::Start),
                if self.on_contacts() { "N" } else { "" },
            ));
        }
        v.extend([
            c("Copy connect prompt", &icons::COPY, Act::CopyPrompt, ""),
            c(
                "Theme and accent",
                &icons::PALETTE,
                Act::ThemePicker,
                "Shift V",
            ),
            c(
                if self.sounds {
                    "Turn sounds off"
                } else {
                    "Turn sounds on"
                },
                &icons::PALETTE,
                Act::Sounds,
                "",
            ),
        ]);
        v.extend(Theme::ALL.map(|t| {
            c(
                &format!("Theme: {}", t.name()),
                &icons::PALETTE,
                Act::Theme(t),
                "",
            )
        }));
        v.extend(Accent::ALL.map(|a| {
            c(
                &format!("Accent: {}", a.name()),
                &icons::PALETTE,
                Act::Accent(a),
                "",
            )
        }));
        if self.demo {
            v.push(c("Connect a workspace", &icons::PLUG, Act::Connect, ""));
        }
        v.push(c("Keyboard shortcuts", &icons::CMD, Act::Shortcuts, "?"));
        if self.live.is_none() {
            v.push(c(
                "Demo: toggle offline state",
                &icons::OFF,
                Act::ToggleOffline,
                "",
            ));
            v.push(c(
                "Demo: toggle unbound app",
                &icons::PLUG,
                Act::ToggleBound,
                "",
            ));
            v.push(c(
                "Demo: reset the sample data",
                &icons::UNDO,
                Act::ResetDemo,
                "",
            ));
        }
        v
    }
    /// Palette rows: `Err` is a group title.
    pub fn results(&self) -> Vec<PalRow> {
        let raw = self.query.text.trim();
        let q = raw.to_lowercase();
        let hit = |t: &str| {
            let t = t.to_lowercase();
            q.split_whitespace().all(|w| t.contains(w))
        };
        let mut out: Vec<PalRow> = vec![];
        let mut group = |title, items: Vec<PalItem>| {
            if !items.is_empty() {
                out.push(Err(title));
                out.extend(items.into_iter().map(Ok));
            }
        };
        let row = |i: &Issue, act| PalItem {
            glyph: Glyph::Ring(i.st),
            text: i.title.clone(),
            number: i.number().into(),
            draft: i.draft,
            keys: "",
            act,
        };
        let plain = |glyph, text: &str, act| PalItem {
            glyph,
            text: text.into(),
            number: String::new(),
            draft: false,
            keys: "",
            act,
        };
        let cmds = self.commands().into_iter().filter(|c| hit(&c.text));
        if q.is_empty() {
            let waiting = self.db.inbox.iter().filter_map(|a| self.db.issue(&a.issue));
            group(
                "Waiting for you",
                waiting.map(|i| row(i, Act::Answer(i.id.clone()))).collect(),
            );
            group("Commands", cmds.take(8).collect());
            return out;
        }
        let cmds: Vec<_> = cmds.take(7).collect();
        let mut issues: Vec<&Issue> = self
            .db
            .issues
            .iter()
            .filter(|i| hit(&format!("{} {}", i.number(), i.title)))
            .collect();
        issues.sort_by_key(|i| i.id.to_lowercase() != q);
        let issues = issues
            .into_iter()
            .take(6)
            .map(|i| row(i, Act::Open(i.id.clone())))
            .collect();
        let mut contacts = self.contact_results(&q, &hit);
        let named = |items: &[PalItem]| {
            items
                .first()
                .is_some_and(|c| c.text.to_lowercase().starts_with(&q))
        };
        if named(&cmds) {
            group("Commands", cmds);
            group("Issues", issues);
        } else {
            // Who types a name means the person, not the issues that mention them.
            if named(&contacts) {
                group("Contacts", std::mem::take(&mut contacts));
            }
            group("Issues", issues);
            group("Commands", cmds);
        }
        group("Contacts", contacts);
        let projects = self.db.active().filter(|p| hit(&p.name));
        group(
            "Projects",
            projects
                .map(|p| plain(Glyph::Bead(p.bead), &p.name, Act::OpenProject(p.id.clone())))
                .collect(),
        );
        let pages = self.db.pages.iter().filter(|p| hit(&p.name));
        group(
            "Pages",
            pages
                .map(|p| {
                    plain(
                        Glyph::Icon(&icons::PAGE),
                        &p.name,
                        Act::OpenPage(p.id.clone()),
                    )
                })
                .collect(),
        );
        let agents = self.db.agents.iter().filter(|a| hit(&a.id));
        group(
            "Agents",
            agents
                .map(|a| plain(Glyph::Badge(a.id.clone()), &a.id, Act::Go(Screen::Agents)))
                .collect(),
        );
        group(
            "Create",
            vec![plain(
                Glyph::Icon(&icons::PLUS),
                &format!("New issue “{raw}”"),
                Act::New(raw.into()),
            )],
        );
        out
    }
    pub fn result_count(&self) -> usize {
        self.results().iter().filter(|r| r.is_ok()).count()
    }
}
