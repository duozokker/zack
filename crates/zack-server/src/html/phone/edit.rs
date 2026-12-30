//! Plain forms for existing text. On a conflict show both versions before another save.
use super::*;
use zack_proto::CommentEditInput;

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/issues/{id}/details", routing::get(details).post(details))
        .route(
            "/issues/{id}/comments/{comment}",
            routing::get(comment).post(comment),
        )
}

async fn details(State(app): AppRef, Path(issue): Path<Id>, request: Request) -> Response {
    editor(app, issue, None, request).await
}

async fn comment(
    State(app): AppRef,
    Path((issue, id)): Path<(Id, Id)>,
    request: Request,
) -> Response {
    editor(app, issue, Some(id), request).await
}

async fn editor(app: Arc<App>, issue: Id, comment: Option<Id>, request: Request) -> Response {
    let run = async {
        let (path, back, heading, label, save, required) = match comment {
            Some(id) => (
                format!("/issues/{issue}/comments/{id}"),
                format!("/issues/{issue}#comments"),
                t!("edit.comment"),
                t!("edit.yours"),
                t!("edit.save_comment"),
                " required",
            ),
            None => (
                format!("/issues/{issue}/details"),
                format!("/issues/{issue}"),
                t!("edit.issue"),
                t!("overlays.details"),
                t!("edit.save_issue"),
                "",
            ),
        };
        let post = request.method() == axum::http::Method::POST;
        let (mut parts, form) = if post {
            submitted(&app, request).await?
        } else {
            (request.into_parts().0, Form::default())
        };
        let text = form.text.replace("\r\n", "\n");
        let load = async |caller: &Caller| {
            let p = caller.principal;
            let mut tx = app.scoped(p.workspace, p.actor).await?;
            let viewer = Viewer::load(&mut tx, p).await?;
            let sql = match comment {
                Some(_) => format!(
                    "SELECT NULL::text,c.body,c.rev FROM comments c WHERE c.workspace_id=$1 AND c.author_id=$2
                     AND c.issue_id=$5 AND c.id=$6 AND c.archived_at IS NULL AND coalesce(c.github_origin,'') NOT LIKE 'in:%' AND {}",
                    open_sql("'issue'", "c.issue_id")
                ),
                None => format!(
                    "SELECT i.title,coalesce(i.body,''),i.rev FROM issues i
                     WHERE i.workspace_id=$1 AND i.id=$5 AND {}",
                    open_sql("'issue'", "i.id")
                ),
            };
            let mut query = sqlx::query_as(&sql)
                .bind(p.workspace)
                .bind(p.actor)
                .bind(viewer.owner)
                .bind(viewer.delegated)
                .bind(issue);
            if let Some(id) = comment {
                query = query.bind(id);
            }
            query
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?
                .filter(|(_, body, _): &(Option<String>, String, i64)| {
                    comment.is_none() || !zack_core::rooms::handed_on(body)
                })
                .ok_or(ErrorCode::NotFound)
        };
        let draw = async |caller: &Caller, status, message: &str| {
            let (title, body, rev): (Option<String>, String, i64) = load(caller).await?;
            let draft = if post && (comment.is_some() || !form.unchanged("text", &text)) {
                &text
            } else {
                &body
            };
            let mut current = String::new();
            let mut title_field = String::new();
            if let Some(title) = title {
                let typed = if post && !form.unchanged("title", &form.title) {
                    &form.title
                } else {
                    &title
                };
                if typed != &title {
                    let _ = write!(
                        current,
                        "<h2>{}</h2><p>{}</p>",
                        t!("edit.current_title"),
                        tagless(&title)
                    );
                }
                title_field = format!(
                    r#"{}{}<label class="f">{}<input class="t" name="title" value="{}" required></label>"#,
                    original("title", &title),
                    original("text", &body),
                    t!("inspector.title"),
                    editable(typed)
                );
            }
            if post && draft != &body {
                let what = if comment.is_some() {
                    t!("edit.current_comment")
                } else {
                    t!("edit.current_details")
                };
                let _ = write!(current, "<h2>{what}</h2><pre>{}</pre>", tagless(&body));
            }
            let main = format!(
                r#"<article class="card">{}<h1>{heading}</h1>{current}{}<input type="hidden" name="rev" value="{rev}">{title_field}<label class="f">{label}<textarea class="t" rows="6" name="text"{required}>
{}</textarea></label><button class="p">{save}</button> <a href="{back}">{}</a></form></article>"#,
                note((!message.is_empty()).then_some(message)),
                opening(&app, caller, &path),
                editable(draft),
                t!("overlays.cancel")
            );
            Ok(shell(
                status,
                heading,
                "",
                current.len() + title_field.len() + 6 * draft.len(),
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
        let input = if let Some(id) = comment {
            if let Some(wrong) = too_long(&text, TEXT) {
                return draw(&caller, 413, &wrong).await;
            }
            if text.trim().is_empty() {
                return draw(&caller, 400, t!("phone.write_a_comment_first")).await;
            }
            Input::CommentEdit(Box::new(CommentEditInput {
                id,
                expected,
                body: text.clone(),
            }))
        } else {
            // A repeated submission must produce the same patch even after the first save.
            // For forms opened before these fields existed, compare with the stored issue.
            let (same_title, same_text) =
                if form.ticks.contains_key("base_title") && form.ticks.contains_key("base_text") {
                    (
                        form.unchanged("title", &form.title),
                        form.unchanged("text", &text),
                    )
                } else {
                    let (title, body, _) = load(&caller).await?;
                    (
                        fingerprint("title", &title.unwrap_or_default())
                            == fingerprint("title", &form.title),
                        fingerprint("text", &body) == fingerprint("text", &text),
                    )
                };
            let mut patch = json!({});
            if !same_title {
                let title = form.title.trim();
                if title.is_empty() {
                    return draw(&caller, 400, t!("phone.give_the_issue_a_title")).await;
                }
                if let Some(wrong) = too_long(title, TITLE) {
                    return draw(&caller, 413, &wrong).await;
                }
                patch["title"] = json!(title);
            }
            if !same_text {
                if let Some(wrong) = too_long(&text, TEXT) {
                    return draw(&caller, 413, &wrong).await;
                }
                patch["body"] = json!((!text.trim().is_empty()).then_some(&text));
            }
            Input::IssueUpdate(Box::new(IssueUpdateInput {
                id: issue,
                expected,
                patch: serde_json::from_value(patch).map_err(|_| ErrorCode::InvalidInput)?,
                evidence: None,
            }))
        };
        match write(&app, &caller, &form, input).await {
            Ok(reply) if reply.staged() => {
                draw(&caller, 200, t!("phone.the_owner_of_this_agent")).await
            }
            Ok(_) => Ok(redirect(&back)),
            Err(ErrorCode::NotFound | ErrorCode::Forbidden) => Err(ErrorCode::NotFound),
            Err(ErrorCode::InvalidInput) => draw(&caller, 400, t!("edit.change")).await,
            Err(code @ (ErrorCode::StaleRevision | ErrorCode::IdempotencyConflict))
                if comment.is_some() =>
            {
                draw(&caller, code.http_status(), t!("edit.changed")).await
            }
            Err(code) => draw(&caller, code.http_status(), refused(code)).await,
        }
    };
    run.await.unwrap_or_else(unread)
}
