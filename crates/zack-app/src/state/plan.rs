//! Project settings, milestones, cycles.
use super::*;
use crate::actions::{On, Row};

/// Every action of this part. `Act::Plan` carries it.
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
    pub(super) fn plan(&mut self, act: Do) {
        match act {}
    }

    pub(super) fn new_project(&mut self) {
        self.draft = capture::draft();
        self.draft.lead = self.db.me.clone();
        self.ov = Some(Overlay::NewProject);
    }
    pub(super) fn create_project(&mut self) {
        let d = self.draft.clone();
        let name = d.title.text.trim().to_string();
        if name.is_empty() {
            return;
        }
        let id = self.id("project-");
        let used: Vec<Bead> = self.db.projects.iter().map(|p| p.bead).collect();
        let target = chrono::NaiveDate::parse_from_str(&d.target, "%b %d %Y").ok();
        let day = match d.target.as_str() {
            "Jan 30" => 90,
            "Feb 27" => 118,
            "Mar 27" => 146,
            _ => target.map_or(0, |date| {
                self.db.timeline.today
                    + (date - chrono::Local::now().date_naive()).num_days() as i32
            }),
        };
        let goal = d.desc.text.trim().to_string();
        let project = Project {
            id: id.clone(),
            name: name.clone(),
            bead: Bead::ALL
                .into_iter()
                .find(|b| !used.contains(b))
                .unwrap_or(Bead::Slate),
            health: Health::Unknown,
            lead: d.lead.clone(),
            target: d.target,
            goal: goal.clone(),
            product: false,
            from: self.db.timeline.today,
            to: day,
            ms: vec![],
            remote: None,
        };
        self.ov = None;
        self.change(format!("{name} created"), |db| db.projects.push(project));
        let mut input = json!({"id": uuid::Uuid::new_v4(), "expected": "0", "name": name,
            "goal": goal, "lead_id": self.person_id(&d.lead), "health": "unknown"});
        if let Some(date) = target {
            input["target_date"] = json!(date.to_string());
        }
        self.send("project.save", None, input);
        if self.ptab != PTab::Roadmap || self.proj.is_some() {
            self.apply(Act::OpenProject(id));
        }
    }
}
