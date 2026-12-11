use crate::i18n::messages;
use super::*;
use crate::api::projects::*;

pub(super) fn seed_timeline() -> Vec<TimelineEntry> {
    [
        (
            2,
            "meeting",
            2,
            messages::desktop_mock_projects_pilot_conversation(),
            Some("pilot-transcript"),
        ),
        (
            12,
            "milestone",
            1,
            messages::desktop_mock_projects_pilot_milestone(),
            None,
        ),
        (16, "commit", 3, messages::desktop_mock_projects_added_appointments(), None),
        (
            39,
            "decision",
            1,
            messages::desktop_mock_projects_core_process(),
            None,
        ),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (age, kind, level, title, source))| TimelineEntry {
        id: format!("demo-timeline-{index}"),
        project: Some("farnquadrat".into()),
        at: (Utc::now() - TimeDelta::days(age)).to_rfc3339(),
        kind: kind.into(),
        level,
        title: title.into(),
        source_id: source.map(Into::into),
        actor_id: Some("toni".into()),
        ..TimelineEntry::default()
    })
    .collect()
}

impl Mock {
    pub(super) fn edit_project(&mut self, edit: ProjectEdit) -> Result<Outcome> {
        let mut outcome = Outcome::default();
        match edit {
            ProjectEdit::Create {
                slug,
                name,
                tier,
                parent,
            } => {
                if self
                    .data
                    .projects
                    .iter()
                    .any(|project| project.slug == slug)
                {
                    return Err(ApiError::local(messages::desktop_mock_projects_duplicate_slug()));
                }
                let parent_id = parent.and_then(|slug| {
                    self.data
                        .projects
                        .iter()
                        .find(|p| p.slug == slug)
                        .map(|p| p.id.clone())
                });
                self.data.projects.push(Project {
                    id: slug.clone(),
                    slug,
                    name,
                    tier: Some(tier),
                    parent_id,
                    ..Project::default()
                });
            }
            ProjectEdit::Status { slug, text } => {
                let by = self.data.me.id.clone();
                let project = self.find_project(&slug)?;
                project.status_text = Some(text);
                project.status_at = Some(Utc::now().to_rfc3339());
                project.status_by = Some(by);
            }
            ProjectEdit::Focus { slug, focus } => self.find_project(&slug)?.focus = focus,
            ProjectEdit::Move { slug, patch } => {
                let undo = apply_move(&mut self.data, &slug, &patch)?;
                outcome.undo = Some(Undo::ProjectMock(undo));
            }
            ProjectEdit::Details { slug, patch } => {
                let parent = patch.parent.map(|parent| {
                    parent.and_then(|slug| self.find_project(&slug).ok().map(|p| p.id.clone()))
                });
                let project = self.find_project(&slug)?;
                outcome.undo = Some(Undo::ProjectMock(ProjectUndo::Archive(project.clone())));
                if let Some(name) = patch.name { project.name = name; }
                if let Some(tier) = patch.tier { project.tier = Some(tier); }
                if let Some(color) = patch.color { project.color = color; }
                if let Some(focus) = patch.focus { project.focus = focus; }
                if let Some(parent) = parent { project.parent_id = parent; }
            }
            ProjectEdit::Archive(slug) => {
                let project = self.find_project(&slug)?;
                outcome.undo = Some(Undo::ProjectMock(ProjectUndo::Archive(project.clone())));
                project.archived_at = Some(Utc::now().to_rfc3339());
            }
            ProjectEdit::Restore(slug) => {
                let project = self.find_project(&slug)?;
                if project.archived_at.is_some() {
                    outcome.undo = Some(Undo::ProjectMock(ProjectUndo::Archive(project.clone())));
                    project.archived_at = None;
                }
            }
        }
        Ok(outcome)
    }

    fn find_project(&mut self, slug: &str) -> Result<&mut Project> {
        self.data
            .projects
            .iter_mut()
            .find(|p| p.slug == slug)
            .ok_or_else(|| ApiError::local(messages::desktop_mock_projects_missing_project()))
    }

    pub(super) fn add_timeline(&mut self, entry: NewTimelineEntry) {
        self.timeline.push(TimelineEntry {
            id: format!("demo-new-timeline-{}", self.next),
            title: entry.title,
            at: entry.at,
            kind: entry.kind,
            level: entry.level,
            project: Some(entry.project),
            actor_id: Some(self.data.me.id.clone()),
            ..TimelineEntry::default()
        });
        self.next += 1;
    }

    pub(super) fn remove_timeline(&mut self, id: &str) -> Result<Outcome> {
        let index = self
            .timeline
            .iter()
            .position(|entry| entry.id == id)
            .ok_or_else(|| ApiError::local(messages::desktop_mock_projects_missing_entry()))?;
        Ok(Outcome {
            undo: Some(Undo::ProjectMock(ProjectUndo::TimelineRemove(
                self.timeline.remove(index),
            ))),
            ..Outcome::default()
        })
    }

    pub(super) fn project_tasks(&self, slug: &str) -> Vec<Task> {
        let Some(root) = self.data.projects.iter().find(|p| p.slug == slug) else {
            return vec![];
        };
        self.data
            .tasks
            .iter()
            .filter(|task| {
                self.data
                    .project(task)
                    .is_some_and(|p| p.id == root.id || p.parent_id.as_deref() == Some(&root.id))
                    && !matches!(task.status, Status::Trash | Status::Done)
            })
            .take(500)
            .cloned()
            .collect()
    }

    pub(super) fn load_timeline(&self, slugs: &[String]) -> Vec<TimelineEntry> {
        let mut entries: Vec<_> = self
            .timeline
            .iter()
            .filter(|entry| entry.project.as_ref().is_some_and(|p| slugs.contains(p)))
            .cloned()
            .collect();
        sort_timeline(&mut entries);
        entries
    }

    pub(super) fn undo_project(&mut self, undo: ProjectUndo) {
        match undo {
            ProjectUndo::Move { projects, sides } => {
                for original in projects {
                    if let Ok(p) = self.find_project(&original.slug) {
                        p.parent_id = original.parent_id;
                        p.tier = original.tier;
                        p.focus = original.focus;
                        p.sort = original.sort;
                    }
                }
                self.data
                    .projects
                    .sort_by(|a, b| (a.sort, &a.name).cmp(&(b.sort, &b.name)));
                for (id, side) in sides {
                    if let Some(task) = self
                        .data
                        .tasks
                        .iter_mut()
                        .chain(&mut self.data.done)
                        .find(|t| t.id == id)
                    {
                        task.side = side;
                    }
                }
            }
            ProjectUndo::Archive(project) => {
                if let Some(current) = self.data.projects.iter_mut().find(|p| p.id == project.id) {
                    *current = project;
                }
            }
            ProjectUndo::TimelineRemove(entry) => self.timeline.push(entry),
        }
    }
}
