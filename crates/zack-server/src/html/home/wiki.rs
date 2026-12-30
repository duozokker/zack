use super::*;

/// Only server paths are links. A supplied label or quote is always plain text.
fn citation(
    fact: &Fact,
    parents: &std::collections::HashMap<String, String>,
    fallback: &str,
    full: bool,
) -> String {
    let reference = fact.source_ref.to_string();
    let label = cut(fact.source.as_deref().unwrap_or(fallback), 400);
    let path = match &fact.source_ref {
        Ref::Object { kind, id } if kind == "page" => Some(format!("/wiki/{id}")),
        Ref::Object { kind, id } if kind == "issue" => Some(format!("/issues/{id}")),
        Ref::Object { kind, id } if kind == "actor" => Some(format!("/people/{id}")),
        _ => parents.get(&reference).cloned(),
    };
    let source = match path {
        Some(path) => format!("<a href=\"{path}\">{label}</a>"),
        None => label,
    };
    let quote = fact
        .quote
        .as_ref()
        .map(|q| format!(" · “{}”", cut(q, if full { 4000 } else { 320 })));
    format!("{source}{}", quote.unwrap_or_default())
}

/// Comments open on their issue, facts on their page and notes and deals on their customer. Check each source again
/// in this transaction before exposing the id of its parent.
async fn parents(
    app: &App,
    caller: &Caller,
    facts: &[Fact],
) -> Result<std::collections::HashMap<String, String>, ErrorCode> {
    let refs: Vec<_> = facts
        .iter()
        .filter_map(|f| match &f.source_ref {
            Ref::Object { kind, .. }
                if matches!(
                    kind.as_str(),
                    "comment" | "fact" | "company" | "contact" | "deal" | "contact_note"
                ) =>
            {
                Some(f.source_ref.to_string())
            }
            _ => None,
        })
        .collect();
    if refs.is_empty() {
        return Ok(Default::default());
    }
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let viewer = Viewer::load(&mut tx, p).await?;
    let off = zack_core::parts::off(&mut tx, viewer.workspace).await?;
    let rows = sqlx::query(&format!(
        "SELECT r.ref,c.issue_id,f.page_id,k.id AS person,b.id AS firm FROM
         (SELECT ref,split_part(ref,':',1) AS kind,split_part(ref,':',2)::uuid AS id FROM unnest($5::text[]) ref) r
         LEFT JOIN comments c ON r.kind='comment' AND c.workspace_id=$1 AND c.id=r.id
         LEFT JOIN memory_facts f ON r.kind='fact' AND f.workspace_id=$1 AND f.id=r.id
         LEFT JOIN contact_notes n ON r.kind='contact_note' AND n.workspace_id=$1 AND n.id=r.id
         LEFT JOIN deals d ON d.workspace_id=$1 AND d.id=CASE WHEN r.kind='deal' THEN r.id ELSE n.deals[1] END AND {deal}
         LEFT JOIN companies b ON b.workspace_id=$1 AND b.id=CASE WHEN r.kind='company' THEN r.id ELSE coalesce(n.companies[1],d.companies[1]) END AND {firm}
         LEFT JOIN contacts k ON k.workspace_id=$1 AND k.id=CASE WHEN r.kind='contact' THEN r.id ELSE coalesce(n.contacts[1],d.contacts[1]) END AND {person}
         WHERE {source}",
         source=open_sql("r.kind", "r.id"),deal=open_sql("'deal'", "d.id"),
         firm=open_sql("'company'", "b.id"),person=open_sql("'contact'", "k.id")))
        .bind(viewer.workspace).bind(viewer.actor).bind(viewer.owner).bind(viewer.delegated)
        .bind(refs).fetch_all(&mut *tx).await.map_err(db)?;
    Ok(rows
        .iter()
        .filter_map(|r| {
            let path = if let Some(id) = r.get::<Option<Id>, _>("issue_id") {
                format!("/issues/{id}#comments")
            } else if let Some(id) = r.get::<Option<Id>, _>("page_id") {
                format!("/wiki/{id}")
            } else if off.contains(&Part::Contacts) {
                return None;
            } else {
                crm::place(r.get("firm"), r.get("person"))?
            };
            Some((r.get("ref"), path))
        })
        .collect())
}

/// Core reads the page and its facts. A fact also needs access to all it was taken from.
pub(super) async fn wiki_page(
    app: &App,
    caller: &Caller,
    slug: String,
    full: bool,
) -> Result<Response, ErrorCode> {
    let room = |short| if full { WHOLE } else { short };
    let input = PageGetInput {
        r#ref: Ref::Wiki(slug),
        version: None,
    };
    let page = fetch(app, caller, Input::PageGet(Box::new(input))).await?;
    let page: Page = serde_json::from_value(page).map_err(|_| ErrorCode::Unavailable)?;
    let input = FactListInput {
        page: page.id,
        as_of: None,
        history: None,
        limit: Some(50),
        cursor: None,
    };
    let known = fetch(app, caller, Input::FactList(Box::new(input))).await?;
    let known: List<Fact> = serde_json::from_value(known).map_err(|_| ErrorCode::Unavailable)?;

    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let (name, tool) = actor(&mut tx, p.workspace, page.author).await?;
    drop(tx);
    let who = match tool {
        Some(tool) => format!(
            "{}{}",
            logo(Some(&tool)),
            t!("widgets.agent", name = cut(&name, 80))
        ),
        None => cut(&name, 80),
    };
    let mut text = Bounded::new(room(18_000));
    markdown(&page.markdown, &mut text);
    let mut main = format!(
        "<article class=\"card\"><div class=\"top\"><code>{}</code><span>{w0}</span></div><h1>{}</h1>{}{}</article>",
        cut(&page.slug, 120),
        cut(&page.title, 180),
        text.html,
        if text.full { part(full) } else { String::new() },
        w0 = t!("wiki.updated_by", day = day(page.updated_at), who = who)
    );
    let review = page.review.as_ref();
    let mut ids: BTreeSet<_> = known
        .items
        .iter()
        .filter(|f| f.source.is_none())
        .map(|f| f.author.to_string())
        .collect();
    if let Some(id) = review.and_then(|r| r.checked_by) {
        ids.insert(id.to_string());
    }
    let authors = names(app, caller, ids).await?;
    let author = |id: Id| {
        authors
            .iter()
            .find(|a| a.kind == "actor" && a.id == id.to_string())
            .map(|a| a.name.as_str())
    };
    let mut status = match review.and_then(|r| r.checked_at.zip(r.checked_by)) {
        Some((at, id)) => t!(
            "wiki.checked_by",
            day = day(at),
            who = cut(author(id).unwrap_or(t!("wiki.someone")), 80)
        ),
        None => t!("wiki.unchecked").into(),
    };
    let button = |action: &str, label: &str| {
        format!("<button name=\"action\" value=\"{action}\">{label}</button>")
    };
    let mut buttons = button("check", t!("wiki.check"));
    if review.is_some_and(|r| r.due) {
        status += " · ";
        status += t!("wiki.due");
    } else {
        buttons += &button("due", t!("wiki.request_review"));
    }
    if review.is_some_and(|r| r.fixed) {
        status += " · ";
        status += t!("wiki.fixed");
        buttons += &button("unfix", t!("wiki.unfix"));
    } else {
        buttons += &button("fix", t!("wiki.fix"));
    }
    if matches!(zack_proto::House::of(&page.slug), Some(zack_proto::House::Own(id)) if id != p.actor)
    {
        buttons.clear();
    }
    let open = phone::opening(app, caller, &format!("/wiki/{}", page.id));
    let _ = write!(
        main,
        "<section class=\"card\"><p>{status}</p>{open}<input type=\"hidden\" name=\"rev\" value=\"{}\"><div class=\"moves\">{buttons}</div></form></section>",
        page.rev
    );
    let mut facts = Bounded::new(room(10_000));
    let parents = parents(app, caller, &known.items).await?;
    let mut shortened = false;
    for fact in &known.items {
        let fallback = match &fact.source_ref {
            Ref::Object { kind, id } if kind == "page" && *id == page.id => page.title.as_str(),
            _ => author(fact.author).unwrap_or(t!("inspector.source")),
        };
        shortened |= !full
            && (fact.quote.as_ref().is_some_and(|q| q.chars().count() > 320)
                || fact.text.chars().count() > 800);
        let kind = serde_json::to_value(fact.kind).map_err(|_| ErrorCode::Unavailable)?;
        facts.push(&format!(
            "<li><div><span>{}<small>{w0} · {}</small></span><span class=\"chip\">{}</span></div></li>",
            cut(&fact.text, if full { 4000 } else { 800 }),
            citation(fact, &parents, fallback, full),
            words(kind.as_str().unwrap_or_default()),
            w0 = t!("home.since", valid_from = day(fact.valid_from))
        ));
    }
    if !facts.html.is_empty() {
        let more = if facts.full || shortened || known.cursor.is_some() {
            part(full)
        } else {
            String::new()
        };
        let _ = write!(
            main,
            "<section class=\"card\"><h2>{w0}</h2><ul class=\"rows\">{}</ul>{more}</section>",
            facts.html,
            w0 = t!("home.known_facts")
        );
    }
    let extra = if full { 2 * WHOLE } else { 0 };
    Ok(phone::shell(200, &page.title, "", extra, &main))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn citations_link_only_to_the_record() {
        let id = Id::new_v4();
        let fact: Fact = serde_json::from_value(serde_json::json!({
            "id":id,"rev":"1","page":id,"kind":"decision","text":"Open",
            "source_ref":format!("page:{id}"),"source":"<b>Notes</b>","quote":"A & B",
            "author":id,"valid_from":"2026-01-01T00:00:00Z"
        }))
        .unwrap();
        let html = citation(&fact, &Default::default(), "Guide", false);
        assert!(html.contains(&format!("href=\"/wiki/{id}\"")));
        assert!(html.contains("&lt;b&gt;Notes&lt;/b&gt;"));
        assert!(html.contains("A &amp; B"));
    }
}
