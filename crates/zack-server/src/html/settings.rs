//! What an owner or an admin decides for the whole team without the app. Everybody else reads how it
//! is. The other settings are in the app.
use super::*;
use crate::settings::{decides, switch};
use zack_core::parts;
use zack_proto::parts::Part;

const PATH: &str = "/settings";

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new().route(PATH, routing::get(show).post(save))
}

async fn show(State(app): AppRef, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        match person(&app, &parts).await? {
            Some(caller) => page(&app, &caller).await,
            None => Ok(home::front(PATH).show(&app, &parts, 200, None)),
        }
    };
    run.await.unwrap_or_else(failed)
}
async fn page(app: &App, caller: &Caller) -> Result<Response, ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let kept = parts::off(&mut tx, p.workspace).await?;
    let kept = kept.contains(&Part::Expiry);
    let end = if decides(&mut tx, p).await? {
        let (action, press) = match kept {
            true => ("expire", t!("push.turn_off")),
            false => ("keep", t!("push.turn_on")),
        };
        format!(
            "<form method=\"post\"><input type=\"hidden\" name=\"csrf\" value=\"{}\"><button name=\"action\" value=\"{action}\">{press}</button></form>",
            csrf(app, &holder(caller), PATH)
        )
    } else {
        format!("<p class=\"fine\">{}</p>", t!("company.admin_only"))
    };
    let main = format!(
        "<div class=\"bar\"><p><a href=\"/\">{w0}</a></p></div><section class=\"card\"><div class=\"top\"><span class=\"chip\">{is}</span></div><h1>{w1}</h1><p>{w2}</p>{end}</section>",
        w0 = t!("html.back_to_inbox"),
        is = if kept {
            t!("access.on")
        } else {
            t!("access.off")
        },
        w1 = t!("company.keep"),
        w2 = t!("company.keep_text")
    );
    let title = t!("company.settings");
    Ok(layout(200, title, " class=\"wide\"", &main))
}
async fn save(State(app): AppRef, request: Request) -> Response {
    let run = async {
        let (parts, form) = submitted(&app, request).await?;
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(home::front(PATH).post(&app, &parts, &form).await);
        };
        if !csrf_valid(&app, &holder(&caller), PATH, &form.csrf) {
            return Err(ErrorCode::Forbidden);
        }
        let on = match &*form.action {
            "keep" => false,
            "expire" => true,
            _ => return Err(ErrorCode::InvalidInput),
        };
        let p = caller.principal;
        let mut tx = app.scoped(p.workspace, p.actor).await?;
        oauth::lock_workspace(&mut tx, p.workspace).await?;
        if !decides(&mut tx, p).await? {
            return Err(ErrorCode::Forbidden);
        }
        let hint = switch(&mut tx, p, Part::Expiry, on).await?;
        tx.commit().await.map_err(db)?;
        if let Some(hint) = hint {
            app.core.publish_hint(hint);
        }
        Ok(redirect(PATH))
    };
    run.await.unwrap_or_else(failed)
}
