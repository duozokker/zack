//! Where a person stores a key. The app opens this page, since the sign-in it saves in a file
//! proves nobody who decides about keys.
use super::*;
use zack_proto::{KeyName, KeySetInput};

const PATH: &str = "/keys";
const INTRO: &str = "<h1>Sign in to add a key</h1><p>Keys are stored from the browser only.</p>";
const SIGN_IN: SignIn = SignIn {
    path: PATH,
    intro: INTRO,
    front: false,
};

/// `mail api-key` becomes `MAIL_API_KEY`.
fn key_name(text: &str) -> String {
    let mut out = String::new();
    for c in text.trim().to_uppercase().chars() {
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_start_matches(|c: char| c.is_ascii_digit() || c == '_')
        .into()
}

/// The collections this person may write to.
async fn collections(app: &App, caller: &Caller) -> Result<Vec<String>, ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    sqlx::query_scalar(
        "SELECT slug FROM key_collections WHERE workspace_id=$1 AND archived_at IS NULL
        AND (owner_id=$2 OR $2=ANY(writers)) ORDER BY slug LIMIT 100",
    )
    .bind(p.workspace)
    .bind(p.actor)
    .fetch_all(&mut *tx)
    .await
    .map_err(db)
}
async fn version(app: &App, caller: &Caller, key: &KeyName) -> Result<Option<i64>, ErrorCode> {
    let p = caller.principal;
    let (slug, name) = key.parts();
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    sqlx::query_scalar(
        "SELECT s.current_version FROM secrets s JOIN key_collections c
        ON c.workspace_id=s.workspace_id AND c.id=s.collection_id
        WHERE s.workspace_id=$1 AND c.slug=$2 AND s.name=$3
        AND s.archived_at IS NULL AND c.archived_at IS NULL",
    )
    .bind(p.workspace)
    .bind(slug)
    .bind(name)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)
}

/// The form with everything that was typed except the value. `replace` is the version that a
/// second try may replace.
async fn show(
    app: &App,
    caller: &Caller,
    typed: &Form,
    status: u16,
    message: Option<&str>,
    replace: Option<i64>,
) -> Result<Response, ErrorCode> {
    let all = collections(app, caller).await?;
    let mut out = format!(
        "<h1>Add key</h1>{}<form method=\"post\" action=\"{PATH}\"><input type=\"hidden\" name=\"csrf\" value=\"{}\">",
        note(message),
        csrf(app, &holder(caller), PATH)
    );
    if all.is_empty() {
        out.push_str("<p>You have no key collection yet. Ask your agent to make one that names you as writer and approver, then come back.</p>");
    } else {
        out.push_str(
            "<label class=\"f\">Collection<select class=\"t\" name=\"collection\" required>",
        );
        for slug in &all {
            let on = if *slug == typed.collection {
                " selected"
            } else {
                ""
            };
            let _ = write!(out, "<option{on}>{}</option>", esc(slug));
        }
        let _ = write!(
            out,
            "</select></label><label class=\"f\">Name<input class=\"t\" name=\"name\" value=\"{}\" placeholder=\"MAIL_API_KEY\" autocomplete=\"off\" autocapitalize=\"characters\" spellcheck=\"false\" required maxlength=\"180\"></label><label class=\"f\">Value<input class=\"t\" type=\"password\" name=\"value\" autocomplete=\"off\" required maxlength=\"8192\"></label>",
            cut(&typed.name, 180)
        );
        if let Some(version) = replace {
            let _ = write!(
                out,
                "<label class=\"c\"><input type=\"checkbox\" name=\"rev\" value=\"{version}\"><span>Replace the stored value. Agents that use it now lose their access.</span></label>"
            );
        }
        out.push_str("<p class=\"fine\">Nobody can read the value back here. Agents ask you before they use it.</p><button class=\"p\" name=\"action\" value=\"save\">Save key</button>");
    }
    let _ = write!(out, "{}</form>{BACK}", signed_in_as(caller));
    Ok(page(status, "Add key", &out))
}

pub(super) async fn get(State(app): AppRef, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        match person(&app, &parts).await? {
            None => Ok(SIGN_IN.show(&app, &parts, 200, None)),
            Some(caller) => show(&app, &caller, &Form::default(), 200, None, None).await,
        }
    };
    run.await.unwrap_or_else(failed)
}

pub(super) async fn post(State(app): AppRef, request: Request) -> Response {
    let run = async {
        let (parts, mut form) = submitted(&app, request).await?;
        let Some(mut caller) = person(&app, &parts).await? else {
            return Ok(SIGN_IN.post(&app, &parts, &form).await);
        };
        let value = form.value.take();
        if !csrf_valid(&app, &holder(&caller), PATH, &form.csrf) {
            let text = "This page was open too long. Enter the value again.";
            return show(&app, &caller, &form, 403, Some(text), None).await;
        }
        if form.action == "signout" {
            return Ok(sign_out(&app, &caller, PATH).await);
        }
        let name = format!("{}/{}", form.collection, key_name(&form.name));
        let (Ok(key), Some(value)) = (name.parse::<KeyName>(), value) else {
            let text = "Enter a name with letters, digits and _, and a value.";
            return show(&app, &caller, &form, 400, Some(text), None).await;
        };
        if value.expose().is_empty() {
            let text = "Enter a value. Nothing was saved.";
            return show(&app, &caller, &form, 400, Some(text), None).await;
        }
        let input = Input::KeySet(Box::new(KeySetInput {
            r#ref: key.clone(),
            expected: form.rev.unwrap_or(Rev::ZERO),
            value,
        }));
        // This page is the private channel of the browser. The session was checked above, the
        // value goes straight to the vault, and no answer has it.
        caller.principal.private = true;
        let op = operation(input.name()).ok_or(ErrorCode::Unavailable)?;
        // The same form sent twice stores one version.
        let once = format!("page:{}", hex::encode(sha256(form.csrf.as_bytes())));
        let deadline = Deadline::now() + DEADLINE;
        let (status, text) = match api::run(
            &app,
            &caller,
            op,
            input,
            Some(once),
            deadline,
            api::Source::Rest(None),
        )
        .await
        {
            Ok(_) => {
                let body = format!(
                    "<h1>Key saved</h1><p><code>{key}</code> is in the vault. Agents ask you before they use it.</p><p><a href=\"{PATH}\">Add another key</a></p>{BACK}"
                );
                return Ok(page(200, "Key saved", &body));
            }
            Err(ErrorCode::StaleRevision) => {
                let version = version(&app, &caller, &key).await?;
                let text = match version {
                    Some(_) => format!(
                        "{key} exists already. Nothing was changed. To replace it, tick the box and enter the value again."
                    ),
                    None => format!("{key} changed. Nothing was saved, try again."),
                };
                return show(&app, &caller, &form, 409, Some(&text), version).await;
            }
            Err(ErrorCode::Forbidden) => (403, "You may not add keys to this collection."),
            Err(ErrorCode::IdempotencyConflict) => {
                (409, "This form was sent already. Enter the value again.")
            }
            Err(code) => (
                code.http_status(),
                "Zack could not save the key. Enter the value and try again.",
            ),
        };
        show(&app, &caller, &form, status, Some(text), None).await
    };
    run.await.unwrap_or_else(failed)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_typed_name_becomes_a_key_name() {
        for (typed, name) in [
            ("mail api-key", "MAIL_API_KEY"),
            (" 2nd  key ", "ND_KEY"),
            ("STRIPE_KEY", "STRIPE_KEY"),
            ("--", ""),
        ] {
            assert_eq!(super::key_name(typed), name);
        }
    }
}
