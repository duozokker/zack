//! The wiki's data and the pure rules on it, as `apps/web/src/wiki/model.ts` has them: the tree
//! of sections, free slugs, and sort values for a move.

use crate::i18n::{messages, month_name};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

/// A document as `doc.list` returns it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DocItem {
    pub id: String,
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    /// The project's slug, `None` for "Allgemein".
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub sort: i64,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub editor: Option<String>,
    #[serde(default)]
    pub pinned_at: Option<String>,
    #[serde(default)]
    pub archived_at: Option<String>,
    /// `note`, `entity` or `playbook`.
    #[serde(default)]
    pub kind: Option<String>,
    /// An agent's page nobody has published yet.
    #[serde(default)]
    pub draft: bool,
    /// Past its review period ("Prüfen").
    #[serde(default)]
    pub stale: bool,
    /// Faded from briefings ("Ausgeblendet").
    #[serde(default)]
    pub faded: bool,
}

/// Archived pages for "Archiv (n)", each with how many subpages were archived together with
/// it, newest first (the web's `useArchived`): a subpage archived with its parent comes back with
/// it, so only the top is listed.
pub fn archived_tops(docs: &[DocItem]) -> Vec<(DocItem, usize)> {
    let archived: Vec<&DocItem> = docs.iter().filter(|d| d.archived_at.is_some()).collect();
    let by_id: HashMap<&str, &DocItem> = archived.iter().map(|d| (d.id.as_str(), *d)).collect();
    let mut tops: Vec<(DocItem, usize)> = archived
        .iter()
        .filter(|d| {
            d.parent_id.as_deref().and_then(|p| by_id.get(p)).is_none_or(|parent| parent.archived_at != d.archived_at)
        })
        .map(|top| {
            let mut count = 0;
            let mut queue = vec![top.id.as_str()];
            while let Some(id) = queue.pop() {
                for d in &archived {
                    if d.parent_id.as_deref() == Some(id) && d.archived_at == top.archived_at {
                        count += 1;
                        queue.push(d.id.as_str());
                    }
                }
            }
            ((*top).clone(), count)
        })
        .collect();
    tops.sort_by(|a, b| b.0.archived_at.cmp(&a.0.archived_at));
    tops
}

impl DocItem {
    pub fn is_pinned(&self) -> bool {
        self.pinned_at.is_some()
    }
}

/// A document as `doc.get`, `doc.update` and the other writes return it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DocDetail {
    pub id: String,
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub body_md: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub sort: i64,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub updated_by: Option<String>,
    #[serde(default)]
    pub editor: Option<String>,
    #[serde(default)]
    pub pinned_at: Option<String>,
    /// Stand, agent notes, Verlauf and suggestions (`doc.get`).
    #[serde(flatten)]
    pub memory: super::memory::Memory,
}

impl DocDetail {
    pub fn is_pinned(&self) -> bool {
        self.pinned_at.is_some()
    }
}

/// One page linking to the open page (`doc.backlinks`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Backlink {
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub updated_at: String,
}

/// One document hit from `search`, with an optional plain-text snippet for body matches.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub snippet: Option<String>,
}

/// One saved version (`doc.history`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct Version {
    pub id: String,
    #[serde(default)]
    pub title: String,
    pub at: String,
    #[serde(default)]
    pub actor: String,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub doc: DocItem,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug)]
pub struct Section {
    /// The project's slug, `None` for "Allgemein".
    pub project: Option<String>,
    pub label: String,
    pub nodes: Vec<Node>,
}

/// Documents grouped by project ("Allgemein" first, then the projects in their order), each a
/// tree in server order. Children of archived or missing parents sit at the top of their group.
pub fn sections(docs: &[DocItem], projects: &[(String, String)]) -> Vec<Section> {
    fn build(id: &str, docs: &[DocItem], seen: &mut HashSet<String>) -> Vec<Node> {
        docs.iter()
            .filter(|d| d.parent_id.as_deref() == Some(id))
            .filter_map(|d| {
                seen.insert(d.id.clone()).then(|| Node { doc: d.clone(), children: build(&d.id, docs, seen) })
            })
            .collect()
    }
    let ids: HashSet<&str> = docs.iter().map(|d| d.id.as_str()).collect();
    let mut seen = HashSet::new();
    let mut roots = Vec::new();
    for doc in docs {
        let orphan = doc.parent_id.as_deref().is_none_or(|p| !ids.contains(p));
        if orphan && seen.insert(doc.id.clone()) {
            roots.push(Node { doc: doc.clone(), children: build(&doc.id, docs, &mut seen) });
        }
    }
    // A parent cycle leaves documents unreached: show them at the top rather than lose them.
    for doc in docs {
        if seen.insert(doc.id.clone()) {
            roots.push(Node { doc: doc.clone(), children: Vec::new() });
        }
    }
    let mut groups: Vec<(Option<String>, Vec<Node>)> = Vec::new();
    for node in roots {
        match groups.iter_mut().find(|(p, _)| *p == node.doc.project) {
            Some((_, nodes)) => nodes.push(node),
            None => groups.push((node.doc.project.clone(), vec![node])),
        }
    }
    let mut take = |project: &Option<String>| {
        groups.iter().position(|(p, _)| p == project).map(|i| groups.remove(i).1)
    };
    let mut out = Vec::new();
    if let Some(nodes) = take(&None) {
        out.push(Section { project: None, label: messages::desktop_wiki_core_general().into(), nodes });
    }
    for (slug, name) in projects {
        if let Some(nodes) = take(&Some(slug.clone())) {
            out.push(Section { project: Some(slug.clone()), label: name.clone(), nodes });
        }
    }
    for (project, nodes) in groups {
        let label = project.clone().unwrap_or_default();
        out.push(Section { project, label, nodes });
    }
    out
}

#[derive(Clone, Copy, Debug)]
pub struct Row<'a> {
    pub node: &'a Node,
    pub depth: usize,
    pub parent: Option<&'a Node>,
    /// The index of the row's section.
    pub section: usize,
}

/// Rows in display order, skipping the children of collapsed documents.
pub fn visible_rows<'a>(sections: &'a [Section], collapsed: &HashSet<String>) -> Vec<Row<'a>> {
    fn walk<'a>(nodes: &'a [Node], depth: usize, parent: Option<&'a Node>, section: usize, collapsed: &HashSet<String>, out: &mut Vec<Row<'a>>) {
        for node in nodes {
            out.push(Row { node, depth, parent, section });
            if !node.children.is_empty() && !collapsed.contains(&node.doc.id) {
                walk(&node.children, depth + 1, Some(node), section, collapsed, out);
            }
        }
    }
    let mut out = Vec::new();
    for (index, section) in sections.iter().enumerate() {
        walk(&section.nodes, 0, None, index, collapsed, &mut out);
    }
    out
}

/// The document and every document below it, parents first.
pub fn subtree(node: &Node) -> Vec<&Node> {
    std::iter::once(node).chain(node.children.iter().flat_map(subtree)).collect()
}

pub fn find<'a>(sections: &'a [Section], slug: &str) -> Option<&'a Node> {
    fn search<'a>(nodes: &'a [Node], slug: &str) -> Option<&'a Node> {
        nodes.iter().find_map(|n| if n.doc.slug == slug { Some(n) } else { search(&n.children, slug) })
    }
    sections.iter().find_map(|s| search(&s.nodes, slug))
}

/// The parent of the document `slug` in the tree, if it has one.
pub fn parent_of<'a>(sections: &'a [Section], slug: &str) -> Option<&'a Node> {
    fn search<'a>(nodes: &'a [Node], slug: &str) -> Option<&'a Node> {
        nodes.iter().find_map(|n| {
            if n.children.iter().any(|c| c.doc.slug == slug) { Some(n) } else { search(&n.children, slug) }
        })
    }
    sections.iter().find_map(|s| search(&s.nodes, slug))
}

/// Ancestors of a document, outermost first.
pub fn ancestors<'a>(docs: &'a [DocItem], parent_id: Option<&str>) -> Vec<&'a DocItem> {
    let mut chain: Vec<&DocItem> = Vec::new();
    let mut parent = parent_id.and_then(|id| docs.iter().find(|d| d.id == id));
    while let Some(doc) = parent {
        if chain.iter().any(|d| d.id == doc.id) {
            break;
        }
        chain.insert(0, doc);
        parent = doc.parent_id.as_deref().and_then(|id| docs.iter().find(|d| d.id == id));
    }
    chain
}

/// A URL slug for a German title: `Release-Prozess für Q4` → `release-prozess-fuer-q4`.
pub fn slugify(title: &str) -> String {
    let mut out = String::new();
    for c in title.to_lowercase().chars() {
        match c {
            'ä' => out.push_str("ae"),
            'ö' => out.push_str("oe"),
            'ü' => out.push_str("ue"),
            'ß' => out.push_str("ss"),
            'a'..='z' | '0'..='9' => out.push(c),
            _ => match fold(c) {
                Some(plain) => out.push_str(plain),
                None => out.push('-'),
            },
        }
    }
    // Runs of anything else become one dash, trimmed at both ends.
    let mut slug = String::new();
    for part in out.split(|c: char| !c.is_ascii_alphanumeric()).filter(|p| !p.is_empty()) {
        if !slug.is_empty() {
            slug.push('-');
        }
        slug.push_str(part);
    }
    let mut slug: String = slug.chars().take(60).collect();
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() { "dokument".into() } else { slug }
}

/// Latin letters with marks, as Unicode decomposition strips them (`é` → `e`).
fn fold(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'ç' | 'ć' | 'č' | 'ĉ' | 'ċ' => "c",
        'ď' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ō' | 'ŏ' | 'ő' => "o",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' => "s",
        'ţ' | 'ť' => "t",
        'ù' | 'ú' | 'û' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ŵ' => "w",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'ﬁ' => "fi",
        'ﬂ' => "fl",
        '²' => "2",
        '³' => "3",
        '¹' => "1",
        _ => return None,
    })
}

/// The slug, or the slug with the first free `-2`, `-3` … suffix.
pub fn free_slug(title: &str, taken: &HashSet<String>) -> String {
    let base = slugify(title);
    let mut slug = base.clone();
    let mut n = 2;
    while taken.contains(&slug) {
        slug = format!("{base}-{n}");
        n += 1;
    }
    slug
}

/// Sort values that put `slug` at `index` among its new siblings (the moved document
/// excluded): a free value between the neighbours when there is one, otherwise the siblings
/// renumbered in steps of 1024.
pub fn place_at(siblings: &[(String, i64)], index: usize, slug: &str) -> Vec<(String, i64)> {
    let before = index.checked_sub(1).and_then(|i| siblings.get(i)).map(|s| s.1);
    let after = siblings.get(index).map(|s| s.1);
    match (before, after) {
        (None, None) => return vec![(slug.into(), 0)],
        (None, Some(after)) => return vec![(slug.into(), after - 1024)],
        (Some(before), None) => return vec![(slug.into(), before + 1024)],
        (Some(before), Some(after)) if after - before > 1 => {
            return vec![(slug.into(), (before + after).div_euclid(2))];
        }
        _ => {}
    }
    let mut order: Vec<&str> = siblings.iter().map(|s| s.0.as_str()).collect();
    order.insert(index.min(order.len()), slug);
    order
        .into_iter()
        .enumerate()
        .map(|(i, item)| (item.to_string(), (i as i64 + 1) * 1024))
        .filter(|(item, sort)| item == slug || siblings.iter().find(|s| &s.0 == item).is_none_or(|s| s.1 != *sort))
        .collect()
}

/// The run of three or more backticks or tildes a line opens with, after indentation.
pub fn fence_marker(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let first = trimmed.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let run: String = trimmed.chars().take_while(|c| *c == first).collect();
    (run.len() >= 3).then_some(run)
}

/// Where a moved document lands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// As the last child of this document (by slug).
    Inside(String),
    Before { sibling: String, parent: Option<String> },
    After { sibling: String, parent: Option<String> },
    /// At the end of a section's top level.
    Section(Option<String>),
}

/// The writes a move needs: new sort values, and the moved document's new parent and project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MovePlan {
    pub changes: Vec<(String, i64)>,
    pub parent: Option<String>,
    pub project: Option<String>,
}

/// What `doc.move` calls put `slug` at `target`, as the web's `move` works it out. `None` when
/// the target is the document itself or inside it.
pub fn plan_move(sections: &[Section], slug: &str, target: &Target) -> Option<MovePlan> {
    let node = find(sections, slug)?;
    let top = |project: &Option<String>| -> Vec<&Node> {
        sections.iter().find(|s| &s.project == project).map(|s| s.nodes.iter().collect()).unwrap_or_default()
    };
    let (parent, project, pool, index): (Option<&Node>, Option<String>, Vec<&Node>, Option<&str>) = match target {
        Target::Section(project) => (None, project.clone(), top(project), None),
        Target::Inside(parent) => {
            let parent = find(sections, parent)?;
            (Some(parent), parent.doc.project.clone(), parent.children.iter().collect(), None)
        }
        Target::Before { sibling, parent } | Target::After { sibling, parent } => {
            let sibling_node = find(sections, sibling)?;
            let project = sibling_node.doc.project.clone();
            match parent {
                Some(parent) => {
                    let parent = find(sections, parent)?;
                    (Some(parent), project, parent.children.iter().collect(), Some(sibling.as_str()))
                }
                None => (None, project.clone(), top(&project), Some(sibling.as_str())),
            }
        }
    };
    if let Some(parent) = parent {
        if subtree(node).iter().any(|n| n.doc.id == parent.doc.id) {
            return None;
        }
    }
    let siblings: Vec<(String, i64)> = pool
        .iter()
        .filter(|n| n.doc.id != node.doc.id)
        .map(|n| (n.doc.slug.clone(), n.doc.sort))
        .collect();
    let index = match index {
        None => siblings.len(),
        Some(sibling) => {
            let at = siblings.iter().position(|(s, _)| s == sibling)?;
            if matches!(target, Target::After { .. }) { at + 1 } else { at }
        }
    };
    Some(MovePlan {
        changes: place_at(&siblings, index, slug),
        parent: parent.map(|p| p.doc.slug.clone()),
        project,
    })
}

/// The target of Ctrl/Cmd+Shift+arrow on `slug`: up and down among its siblings, right under
/// the sibling above, left out of its parent.
pub fn keyboard_target(sections: &[Section], slug: &str, key: rune::Key) -> Option<Target> {
    let node = find(sections, slug)?;
    let parent = parent_of(sections, slug);
    let siblings: Vec<&Node> = match parent {
        Some(p) => p.children.iter().collect(),
        None => sections
            .iter()
            .find(|s| s.project == node.doc.project)
            .map(|s| s.nodes.iter().collect())
            .unwrap_or_default(),
    };
    let index = siblings.iter().position(|n| n.doc.id == node.doc.id)?;
    let parent_slug = parent.map(|p| p.doc.slug.clone());
    match key {
        rune::Key::Up if index > 0 => {
            Some(Target::Before { sibling: siblings[index - 1].doc.slug.clone(), parent: parent_slug })
        }
        rune::Key::Down if index + 1 < siblings.len() => {
            Some(Target::After { sibling: siblings[index + 1].doc.slug.clone(), parent: parent_slug })
        }
        rune::Key::Right if index > 0 => Some(Target::Inside(siblings[index - 1].doc.slug.clone())),
        rune::Key::Left => {
            let parent = parent?;
            let grand = parent_of(sections, &parent.doc.slug).map(|g| g.doc.slug.clone());
            Some(Target::After { sibling: parent.doc.slug.clone(), parent: grand })
        }
        _ => None,
    }
}

/// Postgres text timestamps (`2026-12-07 18:10:50.17+00`) and RFC 3339.
pub fn parse_time(value: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    crate::api::parse_time(value).or_else(|| crate::api::parse_time(&format!("{value}00")))
}

/// `7. Dezember, 19:10`, with the year when it is not this year.
pub fn edited_at(value: &str) -> String {
    use chrono::Datelike;
    let Some(at) = parse_time(value).map(|t| t.with_timezone(&chrono::Local)) else {
        return String::new();
    };
    let now = chrono::Local::now();
    let day = if at.year() == now.year() {
        messages::desktop_dates_short_with_month(at.day(), month_name(at.month()))
    } else {
        messages::desktop_dates_named_date(at.day(), month_name(at.month()), at.year())
    };
    format!("{day}, {}", at.format("%H:%M"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(id: &str, parent: Option<&str>, project: Option<&str>, sort: i64) -> DocItem {
        DocItem {
            id: id.into(),
            slug: id.into(),
            title: id.into(),
            parent_id: parent.map(Into::into),
            project: project.map(Into::into),
            sort,
            updated_at: "2026-12-07 18:10:50.17+00".into(),
            editor: None,
            pinned_at: None,
            archived_at: None,
            ..DocItem::default()
        }
    }

    #[test]
    fn archive_lists_tops_with_the_subpages_archived_with_them() {
        let at = |d: DocItem, when: &str| DocItem { archived_at: Some(when.into()), ..d };
        let docs = [
            at(doc("a", None, None, 0), "1"),
            at(doc("b", Some("a"), None, 0), "1"),
            at(doc("c", Some("b"), None, 0), "1"),
            at(doc("d", Some("a"), None, 0), "0"), // archived earlier on its own
            doc("e", None, None, 0),
        ];
        let tops = archived_tops(&docs);
        assert_eq!(tops.iter().map(|(d, n)| (d.slug.as_str(), *n)).collect::<Vec<_>>(), [("a", 2), ("d", 0)]);
    }

    #[test]
    fn groups_by_project_and_nests_children_orphans_on_top() {
        let docs = [doc("a", None, None, 0), doc("b", Some("a"), None, 0), doc("c", Some("gone"), None, 0), doc("d", None, Some("glutbogen"), 0)];
        let sections = sections(&docs, &[("glutbogen".into(), "Glutbogen".into())]);
        assert_eq!(sections.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["Allgemein", "Glutbogen"]);
        assert_eq!(sections[0].nodes.iter().map(|n| n.doc.slug.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        let collapsed: HashSet<String> = ["a".to_string()].into();
        let rows = visible_rows(&sections, &collapsed);
        assert_eq!(rows.iter().map(|r| r.node.doc.slug.as_str()).collect::<Vec<_>>(), ["a", "c", "d"]);
        let open = visible_rows(&sections, &HashSet::new());
        assert_eq!(open[1].depth, 1);
        assert_eq!(open[1].parent.unwrap().doc.slug, "a");
    }

    #[test]
    fn places_between_neighbours_or_renumbers() {
        assert_eq!(place_at(&[], 0, "x"), vec![("x".into(), 0)]);
        let spaced = [("a".to_string(), 0), ("b".to_string(), 10)];
        assert_eq!(place_at(&spaced, 1, "x"), vec![("x".into(), 5)]);
        let tight = [("a".to_string(), 0), ("b".to_string(), 0)];
        assert_eq!(place_at(&tight, 1, "x"), vec![("a".into(), 1024), ("x".into(), 2048), ("b".into(), 3072)]);
        assert_eq!(place_at(&spaced, 0, "x"), vec![("x".into(), -1024)]);
    }

    #[test]
    fn makes_german_slugs() {
        assert_eq!(slugify("Übergabe für Größen & Maße"), "uebergabe-fuer-groessen-masse");
        assert_eq!(slugify("!!!"), "dokument");
        assert_eq!(slugify("Café déjà vu"), "cafe-deja-vu");
        let taken: HashSet<String> = ["onboarding".into(), "onboarding-2".into()].into();
        assert_eq!(free_slug("Onboarding", &taken), "onboarding-3");
        assert_eq!(slugify(&"a".repeat(70)).len(), 60);
    }

    #[test]
    fn plans_moves_like_the_web() {
        let docs = [doc("a", None, None, 0), doc("b", None, None, 1024), doc("c", Some("a"), None, 0), doc("d", None, Some("p"), 0)];
        let sections = sections(&docs, &[("p".into(), "P".into())]);
        // b under a, after c.
        let plan = plan_move(&sections, "b", &Target::Inside("a".into())).unwrap();
        assert_eq!(plan, MovePlan { changes: vec![("b".into(), 1024)], parent: Some("a".into()), project: None });
        // a cannot go inside its own child.
        assert!(plan_move(&sections, "a", &Target::Inside("c".into())).is_none());
        // To another section's end.
        let plan = plan_move(&sections, "b", &Target::Section(Some("p".into()))).unwrap();
        assert_eq!(plan.project.as_deref(), Some("p"));
        assert_eq!(plan.changes, vec![("b".into(), 1024)]);
        // Keyboard: b up goes before a; c left goes after a at the top.
        assert_eq!(keyboard_target(&sections, "b", rune::Key::Up), Some(Target::Before { sibling: "a".into(), parent: None }));
        assert_eq!(keyboard_target(&sections, "c", rune::Key::Left), Some(Target::After { sibling: "a".into(), parent: None }));
        assert_eq!(keyboard_target(&sections, "b", rune::Key::Right), Some(Target::Inside("a".into())));
        assert_eq!(keyboard_target(&sections, "a", rune::Key::Up), None);
        let plan = plan_move(&sections, "c", &Target::After { sibling: "a".into(), parent: None }).unwrap();
        assert_eq!(plan.changes, vec![("c".into(), 512)]);
        assert_eq!(plan.parent, None);
    }

    #[test]
    fn reads_postgres_text_times() {
        assert!(parse_time("2026-12-07 18:10:50.17+00").is_some());
        assert!(parse_time("2026-12-07T18:10:50.170Z").is_some());
        assert!(edited_at("2026-12-07 18:10:50.17+00").contains("7. Dezember"));
    }
}
