use super::*;
use zack_proto::{IssueTodayInput, IssueTodayOutput};

pub(super) async fn sign_in(State(app): AppRef, request: Request) -> Response {
    enter(&app, TODAY, request).await
}

#[derive(Deserialize)]
pub(super) struct Page {
    cursor: Option<String>,
}

pub(super) async fn show(
    State(app): AppRef,
    Query(page): Query<Page>,
    request: Request,
) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(front(TODAY).show(&app, &parts, 200, None));
        };
        let input = IssueTodayInput {
            zone: None,
            limit: Some(15),
            cursor: page.cursor,
        };
        let data = match fetch(&app, &caller, Input::IssueToday(Box::new(input))).await {
            Err(ErrorCode::CursorExpired) => return Ok(redirect(TODAY)),
            result => result?,
        };
        let page: IssueTodayOutput =
            serde_json::from_value(data).map_err(|_| ErrorCode::Unavailable)?;
        let ids: Vec<Id> = page.items.iter().map(|i| i.id).collect();
        let who = caller.principal;
        let mut tx = app.scoped(who.workspace, who.actor).await?;
        let viewer = Viewer::load(&mut tx, who).await?;
        let named = crm::of_issues(&mut tx, &viewer, &ids, &[]).await?;
        drop(tx);
        let zone = zack_core::crm::query::zone(&app.core.pool, &who).await?;
        let more = page.cursor.as_ref().map_or_else(String::new, |cursor| {
            format!(
                r#"<a href="/today?cursor={}">{}</a>"#,
                esc(cursor),
                t!("home.show_more")
            )
        });
        let count = page.items.len() as i64 + i64::from(page.cursor.is_some());
        let day = page.day;
        let rows = list(&page.items, count, 30_000, t!("today.empty"), &more, |i| {
            let chip = if i.due_on.is_some_and(|d| d < day) {
                t!("lists.overdue")
            } else if i.due_on == Some(day) {
                t!("today.due")
            } else if i.planned_on == Some(day) {
                t!("today.planned")
            } else {
                t!("today.carried")
            };
            let mut detail = format!("Z-{}", i.number);
            if let Some(d) = i.planned_on {
                let _ = write!(detail, " · {} {d}", t!("overlays.start_date"));
            }
            if let Some(d) = i.due_on {
                let _ = write!(detail, " · {} {d}", t!("actions.due_date"));
                if let Some(time) = &i.due_time {
                    let _ = write!(detail, " {time}");
                }
            }
            Item {
                customer: crm::beside(&named, Some(i.id), None),
                href: Some(format!("/issues/{}", i.id)),
                until: None,
                title: i.title.clone(),
                detail,
                from_agent: None,
                chip: chip.into(),
            }
        });
        let main = format!(
            r#"<section class="card"><h1>{}</h1><p>{day} · {} {}</p>{rows}</section>"#,
            t!("time.today"),
            t!("settings.time_zone"),
            esc(&zone)
        );
        Ok(shell(200, t!("time.today"), TODAY, 0, &main))
    };
    run.await.unwrap_or_else(failed)
}
