use super::*;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ProjectCounts {
    pub total: usize,
    pub sales: usize,
    pub produkt: usize,
}

#[derive(Clone, Debug)]
pub enum ProjectEdit {
    Create {
        slug: String,
        name: String,
        tier: String,
        parent: Option<String>,
    },
    Status {
        slug: String,
        text: String,
    },
    Focus {
        slug: String,
        focus: Option<String>,
    },
    Move {
        slug: String,
        patch: ProjectPatch,
    },
    Details {
        slug: String,
        patch: ProjectPatch,
    },
    Archive(String),
    /// Brings an archived project back into its area; undo reverts the event it wrote.
    Restore(String),
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ProjectPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<Option<String>>,
}

impl ProjectPatch {
    pub fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.tier.is_none()
            && self.color.is_none()
            && self.focus.is_none()
            && self.parent.is_none()
            && self.before.is_none()
            && self.after.is_none()
            && self.sort.is_none()
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineEntry {
    pub id: String,
    pub at: String,
    pub kind: String,
    pub level: u8,
    pub title: String,
    pub body: Option<String>,
    pub project: Option<String>,
    pub task: Option<u32>,
    pub source_id: Option<String>,
    pub actor_id: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct NewTimelineEntry {
    pub title: String,
    pub kind: String,
    pub level: u8,
    pub at: String,
    pub project: String,
}

#[derive(Clone, Debug)]
pub enum ProjectUndo {
    Move {
        projects: Vec<Project>,
        sides: Vec<(String, Option<String>)>,
    },
    Archive(Project),
    TimelineRemove(TimelineEntry),
}

impl Http {
    pub(super) fn edit_project(&self, edit: ProjectEdit) -> Result<Outcome> {
        match edit {
            ProjectEdit::Create {
                slug,
                name,
                tier,
                parent,
            } => {
                let mut body = json!({"slug": slug, "name": name, "tier": tier});
                if let Some(parent) = parent {
                    body["parent"] = json!(parent);
                }
                self.write("project.create", body)?;
            }
            ProjectEdit::Status { slug, text } => {
                self.write("project.status", json!({"slug": slug, "text": text}))?;
            }
            ProjectEdit::Focus { slug, focus } => {
                self.write("project.update", json!({"slug": slug, "focus": focus}))?;
            }
            ProjectEdit::Details { slug, patch } | ProjectEdit::Move { slug, patch } => {
                let mut fields = json!(patch);
                fields["slug"] = json!(slug);
                return self.admin_audited("project.update", fields);
            }
            ProjectEdit::Restore(slug) => {
                return self.admin_audited("project.restore", json!({"slug": slug}));
            }
            ProjectEdit::Archive(slug) => {
                return self.admin_audited("project.archive", json!({"slug": slug}));
            }
        }
        Ok(Outcome::default())
    }

    pub(super) fn archived_projects(&self) -> Result<Vec<Project>> {
        let mut projects: Vec<Project> = self.call("project.list", json!({"archived": true, "limit": 500}))?;
        projects.retain(|project| project.archived_at.is_some());
        Ok(projects)
    }

    pub(super) fn load_project_tasks(&self, slug: &str) -> Result<Vec<Task>> {
        self.call(
            "task.list",
            json!({"project": slug, "subprojects": true, "limit": 500}),
        )
    }

    pub(super) fn load_timeline(&self, projects: &[String]) -> Result<Vec<TimelineEntry>> {
        let mut entries = Vec::new();
        for project in projects {
            entries.extend(self.call::<Vec<TimelineEntry>>(
                "timeline.list",
                json!({"project": project, "limit":500}),
            )?);
        }
        sort_timeline(&mut entries);
        Ok(entries)
    }

    pub(super) fn load_source_title(&self, id: &str) -> Result<String> {
        #[derive(Deserialize)]
        struct SourceTitle {
            title: String,
        }
        Ok(self
            .call::<SourceTitle>("source.get", json!({"id": id}))?
            .title)
    }

    pub(super) fn add_timeline_entry(&self, entry: NewTimelineEntry) -> Result<Outcome> {
        self.call::<Value>("timeline.add", entry)?;
        Ok(Outcome::default())
    }

    pub(super) fn admin_audited(&self, op: &str, body: Value) -> Result<Outcome> {
        let events = self.audited(op, body)?;
        Ok(Outcome {
            undo: (!events.is_empty()).then_some(Undo::Remote {
                events,
                inverse: None,
            }),
            ..Outcome::default()
        })
    }
}

pub fn sort_timeline(entries: &mut [TimelineEntry]) {
    entries.sort_by_cached_key(|entry| std::cmp::Reverse(parse_time(&entry.at)));
}


#[cfg(test)]
#[test]
fn project_patch_distinguishes_unchanged_from_cleared() {
    let patch = ProjectPatch {
        name: Some("Neuer Name".into()),
        focus: Some(None),
        ..ProjectPatch::default()
    };
    assert_eq!(json!(patch), json!({"name": "Neuer Name", "focus": null}));
}

pub(crate) fn apply_move(
    data: &mut Snapshot,
    slug: &str,
    patch: &ProjectPatch,
) -> Result<ProjectUndo> {
    let invalid = || ApiError::local(crate::i18n::messages::web_projects_move_depth());
    let source = data
        .projects
        .iter()
        .find(|p| p.slug == slug)
        .ok_or_else(invalid)?
        .clone();
    let parent = match &patch.parent {
        Some(Some(slug)) => {
            let p = data
                .projects
                .iter()
                .find(|p| &p.slug == slug && p.archived_at.is_none())
                .ok_or_else(invalid)?;
            if p.id == source.id
                || p.parent_id.is_some()
                || data
                    .projects
                    .iter()
                    .any(|c| c.parent_id.as_ref() == Some(&source.id))
            {
                return Err(invalid());
            }
            Some(p.id.clone())
        }
        Some(None) => None,
        None => source.parent_id.clone(),
    };
    let tier = patch.tier.clone().or(source.tier.clone());
    let mut ranks = Vec::new();
    let mut sort = patch.sort.unwrap_or(source.sort);
    if let Some(anchor) = patch.before.as_ref().or(patch.after.as_ref()) {
        if patch.sort.is_some() || (patch.before.is_some() && patch.after.is_some()) {
            return Err(invalid());
        }
        let mut siblings: Vec<_> = data
            .projects
            .iter()
            .filter(|p| {
                p.id != source.id
                    && p.archived_at.is_none() && p.dormant_at.is_none()
                    && p.tier == tier
                    && p.parent_id == parent
            })
            .collect();
        siblings.sort_by_key(|p| (p.sort, &p.name));
        let index = siblings
            .iter()
            .position(|p| &p.slug == anchor)
            .ok_or_else(invalid)?
            + usize::from(patch.after.is_some());
        let lower = index
            .checked_sub(1)
            .map_or(i32::MIN as i64 - 1, |i| siblings[i].sort.into());
        let upper = siblings
            .get(index)
            .map_or(i32::MAX as i64 + 1, |p| p.sort.into());
        if upper - lower > 1 {
            sort = if index == 0 {
                upper - 1
            } else if index == siblings.len() {
                lower + 1
            } else {
                (lower + upper).div_euclid(2)
            } as i32;
        } else {
            sort = index as i32 * 10;
            ranks.extend(
                siblings
                    .iter()
                    .enumerate()
                    .map(|(i, p)| (p.id.clone(), (i + usize::from(i >= index)) as i32 * 10)),
            );
        }
    }
    let mut projects = Vec::new();
    let mut family = Vec::new();
    for p in &mut data.projects {
        let rank = ranks
            .iter()
            .find(|(id, _)| id == &p.id)
            .map(|(_, sort)| *sort);
        let change_tier =
            tier != source.tier && (p.id == source.id || p.parent_id.as_ref() == Some(&source.id));
        if p.id == source.id || rank.is_some_and(|rank| rank != p.sort) || change_tier {
            projects.push(p.clone());
        }
        if change_tier {
            p.tier = tier.clone();
            if tier.as_deref() != Some("produkt") {
                p.focus = None;
            }
            family.push(p.id.clone());
        }
        if p.id == source.id {
            p.parent_id = parent.clone();
            p.sort = sort;
            if let Some(focus) = &patch.focus {
                p.focus = focus.clone();
            }
        } else if let Some(rank) = rank {
            p.sort = rank;
        }
    }
    let mut sides = Vec::new();
    for task in data.tasks.iter_mut().chain(&mut data.done) {
        if task
            .project_id
            .as_ref()
            .is_some_and(|id| family.contains(id))
        {
            sides.push((task.id.clone(), task.side.clone()));
            task.side = if tier.as_deref() == Some("produkt") {
                Some(task.side.clone().unwrap_or_else(|| "produkt".into()))
            } else {
                None
            };
        }
    }
    data.projects
        .sort_by(|a, b| (a.sort, &a.name).cmp(&(b.sort, &b.name)));
    Ok(ProjectUndo::Move { projects, sides })
}
