use super::*;

#[derive(Clone, Debug)]
pub struct GraphEdit {
    pub link: Link,
    pub remove: bool,
}

impl Http {
    pub(super) fn load_links(&self, project: &Option<String>) -> Result<Vec<Link>> {
        let body = project
            .as_ref()
            .map_or_else(|| json!({}), |project| json!({"project": project}));
        self.call("task.links", body)
    }

    pub(super) fn edit_graph(&self, edit: GraphEdit) -> Result<Outcome> {
        let op = if edit.remove {
            "task.unlink"
        } else {
            "task.link"
        };
        self.admin_audited(
            op,
            json!({"id": edit.link.from, "to": edit.link.to, "kind": edit.link.kind}),
        )
    }
}
