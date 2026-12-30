//! The handover is one change. Each link is a separate change to its source issue.
use super::*;
use zack_proto::{IssueRelateInput, Relation};

fn handover() -> [(&'static str, &'static str); 5] {
    [
        ("goal", t!("inspector.goal")),
        ("done", t!("model.done")),
        ("next", t!("inbox.next")),
        ("where", t!("agents.where")),
        ("open", t!("edit.open")),
    ]
}

pub(super) fn kept(form: &Form) -> impl Iterator<Item = (&'static str, &String)> {
    handover()
        .into_iter()
        .filter_map(|(key, _)| form.ticks.get(key).map(|v| (key, v)))
}

pub(super) async fn edit(
    State(app): AppRef,
    Path(id): Path<Id>,
    Query(look): Query<Look>,
    request: Request,
) -> Response {
    let run = async {
        let path = format!("/issues/{id}/edit");
        let post = request.method() == axum::http::Method::POST;
        let (mut parts, form) = if post {
            submitted(&app, request).await?
        } else {
            (request.into_parts().0, Form::default())
        };
        let draw = async |caller: &Caller, status, message: &str| {
            let p = caller.principal;
            let mut tx = app.scoped(p.workspace, p.actor).await?;
            let viewer = Viewer::load(&mut tx, p).await?;
            let issue = sqlx::query(&format!(
                "SELECT i.rev,i.number,i.title,i.stand FROM issues i
                 WHERE i.workspace_id=$1 AND i.id=$5 AND {}",
                open_sql("'issue'", "i.id")
            ))
            .bind(p.workspace)
            .bind(p.actor)
            .bind(viewer.owner)
            .bind(viewer.delegated)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?
            .ok_or(ErrorCode::NotFound)?;
            let number: i64 = issue.get("number");
            let rev: i64 = issue.get("rev");
            let stand: Option<Value> = issue.get("stand");
            let mut main = format!(
                r#"<article class="card">{}<a href="/issues/{id}">Z-{number} {}</a><h1>{}</h1>{}<input type="hidden" name="rev" value="{rev}">"#,
                note((!message.is_empty()).then_some(message)),
                cut(issue.get("title"), 180),
                t!("edit.handover"),
                opening(&app, caller, &path)
            );
            for (field, label) in handover() {
                let current = stand
                    .as_ref()
                    .and_then(|s| s[field].as_str())
                    .unwrap_or_default();
                let text = form
                    .ticks
                    .get(field)
                    .filter(|value| !form.unchanged(field, value))
                    .map_or(current, String::as_str);
                main.push_str(&original(field, current));
                let _ = write!(
                    main,
                    r#"<label class="f">{label}<textarea class="t" rows="2" name="{field}">
{}</textarea></label>"#,
                    editable(text)
                );
                if current != text {
                    let _ = write!(
                        main,
                        "<p class=\"fine\">{}</p>",
                        t!("edit.current", text = tagless(current))
                    );
                }
            }
            let _ = write!(
                main,
                r#"<button class="p" name="action" value="handover">{}</button></form></article>"#,
                t!("edit.save_handover")
            );
            let from = look.from.max(0);
            let links = links(&mut tx, &viewer, id, from).await?;
            let open = opening(&app, caller, &path);
            let _ = write!(
                main,
                r#"<section class="card" id="links"><h2>{}</h2>{open}<input type="hidden" name="rev" value="{rev}"><label class="f">Z-{number}<select class="t" name="relation"><option value="blocks">{}</option><option value="relates">{}</option><option value="duplicate">{}</option></select></label><label class="f">{}<input class="t" name="target" required placeholder="Z-12"></label><button name="action" value="link">{}</button></form>"#,
                t!("edit.links"),
                t!("inspector.blocks"),
                t!("linear-edit.relates_to_2"),
                t!("linear-edit.duplicate_of_2"),
                t!("edit.number"),
                t!("edit.add_link")
            );
            for link in links.iter().take(PAGE) {
                let target: Id = link.get("id");
                let other: i64 = link.get("number");
                let incoming: bool = link.get("incoming");
                let relation: &str = link.get("relation");
                let label = match (relation, incoming) {
                    ("blocks", false) => t!("inspector.blocks"),
                    ("blocks", true) => t!("inspector.blocked_by"),
                    ("duplicate", false) => t!("linear-edit.duplicate_of_2"),
                    ("duplicate", true) => t!("edit.duplicated"),
                    _ => t!("linear-edit.relates_to_2"),
                };
                let source_rev = if incoming { link.get("rev") } else { rev };
                let _ = write!(
                    main,
                    r#"{}<input type="hidden" name="rev" value="{source_rev}"><input type="hidden" name="incoming" value="{incoming}"><input type="hidden" name="relation" value="{relation}"><input type="hidden" name="target" value="{other}">{label} <a href="/issues/{target}">Z-{other} {}</a> <button name="action" value="unlink">{}</button></form>"#,
                    opening(&app, caller, &path),
                    cut(link.get("title"), 60),
                    t!("access.remove")
                );
            }
            if links.len() > PAGE {
                let _ = write!(
                    main,
                    r#"<a href="?from={}#links">{}</a>"#,
                    from + PAGE as i64,
                    t!("edit.more")
                );
            }
            main.push_str("</section>");
            let extra = if post { main.len() } else { 0 };
            Ok(shell(
                status,
                &t!("edit.title", number = number),
                "",
                extra,
                &main,
            ))
        };
        let Some(caller) = person(&app, &parts).await? else {
            if !post {
                return Ok(front(&path).show(&app, &parts, 200, None));
            }
            let door = SignIn {
                kept: form.kept(),
                ..front(&path)
            };
            let again = async |caller: &Caller, message: &str| draw(caller, 200, message).await;
            return back_in(&app, &mut parts, &form, door, again).await;
        };
        if !post {
            return draw(&caller, 200, "").await;
        }
        if !csrf_valid(&app, &holder(&caller), &path, &form.csrf) {
            return draw(&caller, 403, t!("phone.this_page_was_open_too")).await;
        }
        let expected = form.rev.ok_or(ErrorCode::InvalidInput)?;
        let input = match form.action.as_str() {
            "handover" => {
                let mut stand = json!({});
                for (key, _) in handover() {
                    let text = form
                        .ticks
                        .get(key)
                        .ok_or(ErrorCode::InvalidInput)?
                        .replace("\r\n", "\n");
                    if let Some(wrong) = too_long(&text, 300) {
                        return draw(&caller, 413, &wrong).await;
                    }
                    stand[key] = json!(text);
                }
                let any = handover().iter().any(|(key, _)| stand[key] != "");
                let patch = json!({"stand":any.then_some(stand)});
                Input::IssueUpdate(Box::new(IssueUpdateInput {
                    id,
                    expected,
                    patch: serde_json::from_value(patch).map_err(|_| ErrorCode::InvalidInput)?,
                    evidence: None,
                }))
            }
            "link" | "unlink" => {
                let p = caller.principal;
                let mut tx = app.scoped(p.workspace, p.actor).await?;
                let viewer = Viewer::load(&mut tx, p).await?;
                let number = form.ticks.get("target").ok_or(ErrorCode::InvalidInput)?;
                let target = numbered(&mut tx, &viewer, number.trim()).await?;
                drop(tx);
                let Some(other) = target else {
                    return draw(&caller, 404, t!("edit.not_found")).await;
                };
                let remove = form.action == "unlink";
                let incoming = remove && form.ticks.get("incoming").is_some_and(|s| s == "true");
                let (id, to) = if incoming { (other, id) } else { (id, other) };
                let kind = form.ticks.get("relation").ok_or(ErrorCode::InvalidInput)?;
                let relation =
                    access::unwire::<Relation>(kind).map_err(|_| ErrorCode::InvalidInput)?;
                Input::IssueRelate(Box::new(IssueRelateInput {
                    id,
                    expected,
                    to,
                    relation,
                    remove,
                }))
            }
            _ => return Err(ErrorCode::InvalidInput),
        };
        match write(&app, &caller, &form, input).await {
            Ok(_) if form.action == "handover" => Ok(redirect(&format!("/issues/{id}"))),
            Ok(_) => Ok(redirect(&format!("{path}#links"))),
            Err(ErrorCode::NotFound) => Err(ErrorCode::NotFound),
            Err(ErrorCode::InvalidTransition | ErrorCode::InvalidInput)
                if form.action != "handover" =>
            {
                draw(&caller, 400, t!("edit.check")).await
            }
            Err(code) => draw(&caller, code.http_status(), refused(code)).await,
        }
    };
    run.await.unwrap_or_else(unread)
}

const PAGE: usize = 8;

/// Check both ends in this query too. An invisible link takes no space on the page.
async fn links(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    id: Id,
    from: i64,
) -> Result<Vec<sqlx::postgres::PgRow>, ErrorCode> {
    sqlx::query(&format!(
        "SELECT i.id,i.number,i.title,i.rev,r.relation,r.to_id=$5 AS incoming
         FROM issue_relations r JOIN issues i ON i.workspace_id=r.workspace_id
           AND i.id=CASE WHEN r.from_id=$5 THEN r.to_id ELSE r.from_id END
         WHERE r.workspace_id=$1 AND $5 IN (r.from_id,r.to_id) AND {} AND {} AND {}
         ORDER BY i.number,r.relation,r.id OFFSET $6 LIMIT $7",
        open_sql("'issue'", "i.id"),
        open_sql("'issue'", "$5"),
        zack_core::issue_live!()
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(id)
    .bind(from)
    .bind(PAGE as i64 + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)
}
