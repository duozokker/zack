use crate::i18n::messages;
use super::*;
use crate::api::graph::GraphEdit;

pub(super) fn seed_links() -> Vec<Link> {
    [(42, 49, "blocks"), (42, 48, "relates"), (47, 53, "relates")]
        .into_iter()
        .map(|(from, to, kind)| Link {
            from,
            to,
            kind: kind.into(),
        })
        .collect()
}

impl Mock {
    pub(super) fn graph_links(&self, project: &Option<String>) -> Vec<Link> {
        let open = |num| {
            self.data
                .tasks
                .iter()
                .find(|t| t.num == num && !matches!(t.status, Status::Trash | Status::Done))
        };
        self.links
            .iter()
            .filter(|link| {
                let Some((from, to)) = open(link.from).zip(open(link.to)) else {
                    return false;
                };
                project.as_ref().is_none_or(|slug| {
                    from.project.as_ref() == Some(slug) || to.project.as_ref() == Some(slug)
                })
            })
            .cloned()
            .collect()
    }

    pub(super) fn edit_graph(&mut self, edit: GraphEdit) -> Result<Outcome> {
        let GraphEdit { mut link, remove } = edit;
        if link.kind == "relates" && link.from > link.to {
            std::mem::swap(&mut link.from, &mut link.to);
        }
        let existing = self.links.iter().position(|other| {
            other.from == link.from && other.to == link.to && other.kind == link.kind
        });
        match (remove, existing) {
            (true, Some(index)) => {
                self.links.remove(index);
            }
            (true, None) => return Err(ApiError::local(messages::desktop_mock_projects_missing_link())),
            (false, Some(_)) => return Ok(Outcome::default()),
            (false, None) => self.links.push(link.clone()),
        }
        Ok(Outcome {
            undo: Some(Undo::GraphMock(GraphEdit {
                link,
                remove: !remove,
            })),
            ..Outcome::default()
        })
    }
}
