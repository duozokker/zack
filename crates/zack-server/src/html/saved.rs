//! Keep the saved addresses inside the existing wiki route. A nested wiki
//! slug like saved/notes is still a page, as is a UUID without a visible chat.
use super::*;
use axum::extract::Query;
use zack_core::access::wire;
use zack_proto::{List, SavedChat, SavedGetInput, SavedGetOutput, SavedListInput, SavedState};

pub(super) enum Address {
    List,
    Chat(Id),
}
pub(super) fn address(slug: &str) -> Option<Address> {
    if slug == "saved" {
        return Some(Address::List);
    }
    let id = slug.strip_prefix("saved/")?;
    if id.len() != 36 {
        return None;
    }
    id.parse().ok().map(Address::Chat)
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Look {
    q: String,
    state: String,
    cursor: Option<String>,
    all: String,
}

pub(super) async fn show(
    app: &App,
    caller: &Caller,
    address: Address,
    parts: &Parts,
) -> Result<Response, ErrorCode> {
    let Query(look) =
        Query::<Look>::try_from_uri(&parts.uri).map_err(|_| ErrorCode::InvalidInput)?;
    if look.cursor.as_ref().is_some_and(|s| s.len() > 512) {
        return Err(ErrorCode::CursorExpired);
    }
    match address {
        Address::List => index(app, caller, look).await,
        Address::Chat(id) => detail(app, caller, id, look).await,
    }
}

fn label(state: SavedState) -> &'static str {
    match state {
        SavedState::Waiting => t!("model.waiting"),
        SavedState::Filed => t!("saved.filed"),
        SavedState::Skipped => t!("saved.skipped"),
        SavedState::Failed => t!("talk.failed"),
    }
}

fn state(chat: &SavedChat) -> String {
    let state = label(chat.state);
    if chat.urgent {
        format!("{} · {state}", t!("saved.urgent"))
    } else {
        state.into()
    }
}

async fn index(app: &App, caller: &Caller, look: Look) -> Result<Response, ErrorCode> {
    use SavedState::*;
    let states = [Waiting, Filed, Skipped, Failed];
    let selected = states.into_iter().find(|s| wire(s) == look.state);
    let q: String = look.q.trim().chars().take(200).collect();
    let input = SavedListInput {
        query: Some(q.clone()),
        state: selected,
        limit: Some(10),
        cursor: look.cursor,
    };
    let data = fetch(app, caller, Input::SavedList(Box::new(input))).await?;
    let found: List<SavedChat> =
        serde_json::from_value(data).map_err(|_| ErrorCode::Unavailable)?;
    let q = tagless(&q);
    let wiki = t!("wiki.wiki");
    let title = t!("saved.chats");
    let search = t!("saved.search");
    let state_label = t!("saved.state");
    let all_states = t!("saved.states");
    let mut main = format!(
        r#"<section class="card"><a href="/find?show=wiki">{wiki}</a><h1>{title}</h1>
        <form action="/wiki/saved" role="search"><input class="t" type="search" name="q" value="{q}" maxlength="200" placeholder="{search}" aria-label="{search}">
        <select class="t" name="state" aria-label="{state_label}"><option value="">{all_states}</option>"#
    );
    for choice in states {
        let on = if selected == Some(choice) {
            " selected"
        } else {
            ""
        };
        let value = wire(&choice);
        let _ = write!(
            main,
            r#"<option value="{value}"{on}>{}</option>"#,
            label(choice)
        );
    }
    let _ = write!(
        main,
        r#"</select><button class="p">{}</button></form></section><section class="card">"#,
        t!("phone.search")
    );
    main.push_str(&home::list(
        &found.items,
        found.items.len() as i64,
        23_000,
        t!("saved.none"),
        t!("home.show_more"),
        |chat| home::Item {
            href: Some(format!("/wiki/saved/{}", chat.id)),
            until: None,
            title: chat.title.clone(),
            detail: format!(
                "{} · {} · {}",
                home::day(chat.created_at),
                t!("saved.part", part = chat.part),
                chat.app
            ),
            chip: state(chat),
            customer: None,
            from_agent: None,
        },
    ));
    if let Some(cursor) = found.cursor {
        let _ = write!(
            main,
            r#"<form action="/wiki/saved"><input type="hidden" name="q" value="{q}">
            <input type="hidden" name="state" value="{}"><input type="hidden" name="cursor" value="{}">
            <button>{}</button></form>"#,
            selected.as_ref().map(wire).unwrap_or_default(),
            tagless(&cursor),
            t!("saved.older")
        );
    }
    main.push_str("</section>");
    Ok(phone::shell(200, title, "", 0, &main))
}

async fn detail(app: &App, caller: &Caller, id: Id, look: Look) -> Result<Response, ErrorCode> {
    let input = SavedGetInput {
        id,
        cursor: look.cursor.clone(),
    };
    let data = fetch(app, caller, Input::SavedGet(Box::new(input))).await?;
    let saved: SavedGetOutput = serde_json::from_value(data).map_err(|_| ErrorCode::Unavailable)?;
    let chat = saved.chat;
    let mut main = format!(
        r#"<article class="card"><a href="/wiki/saved">{title}</a><h1>{}</h1>
        <p>{} · {} · {} · {}</p>"#,
        esc(&chat.title),
        state(&chat),
        home::day(chat.created_at),
        t!("saved.part", part = chat.part),
        esc(&chat.app),
        title = t!("saved.chats")
    );
    for action in ["delete", "redact"] {
        let path = format!("/saved/{id}/{action}");
        let (summary, warning, button, field) = if action == "delete" {
            (
                t!("saved.delete"),
                t!("saved.delete_note"),
                t!("saved.delete_all"),
                String::new(),
            )
        } else {
            let field = format!(
                r#"<textarea class="t" name="text" aria-label="{}" autocomplete="off" spellcheck="false" required></textarea>"#,
                t!("saved.redact")
            );
            (
                t!("saved.redact"),
                t!("saved.redact_note"),
                t!("saved.redact_all"),
                field,
            )
        };
        let _ = write!(
            main,
            r#"<details><summary>{summary}</summary><p>{warning}</p>
            <form method="post" action="{path}"><input type="hidden" name="csrf" value="{}">
            <input type="hidden" name="rev" value="{}">{field}<button name="action" value="{action}">{button}</button></form></details>"#,
            csrf(app, &holder(caller), &path),
            chat.rev.get()
        );
    }
    let header = main.len();
    for (heading, note) in [
        (t!("contacts.note"), saved.note),
        (t!("saved.result"), saved.result),
    ] {
        if let Some(note) = note.filter(|s| !s.is_empty()) {
            let _ = write!(
                main,
                r#"<h2>{heading}</h2><p class="exact">{}</p>"#,
                esc(&note)
            );
        }
    }
    if !saved.pages.is_empty() {
        let _ = write!(
            main,
            r#"<h2>{}</h2><ul class="rows">"#,
            t!("saved.filed_to")
        );
        for page in saved.pages {
            let _ = write!(
                main,
                r#"<li><a href="/wiki/{}"><b>{}</b></a></li>"#,
                page.page,
                tagless(&page.title)
            );
        }
        main.push_str("</ul>");
    }
    let _ = write!(
        main,
        r#"</article><article class="card"><h2>{}</h2>"#,
        t!("talk.conversation")
    );
    let full = look.all == "1";
    let mut text = esc(&saved.text);
    if !full && main.len() + text.len() > CARD - 800 {
        let cursor = look
            .cursor
            .map(|s| format!("&amp;cursor={}", tagless(&s)))
            .unwrap_or_default();
        if main.len() > CARD - 2_000 {
            main.truncate(header);
            let _ = write!(main, "<p>{}</p>", t!("saved.open"));
        }
        let end = text.floor_char_boundary((CARD - 1_000 - main.len()).min(text.len()));
        text.truncate(end);
        let _ = write!(
            main,
            r#"<pre class="exact"><span>{text}</span></pre><p class="more"><a href="?all=1{cursor}">{}</a></p>"#,
            t!("saved.all")
        );
    } else {
        let _ = write!(main, r#"<pre class="exact"><span>{text}</span></pre>"#);
        if let Some(cursor) = saved.cursor {
            let _ = write!(
                main,
                r#"<p class="more"><a href="?all=1&amp;cursor={}">{}</a></p>"#,
                tagless(&cursor),
                t!("saved.continue")
            );
        }
    }
    main.push_str("</article>");
    Ok(phone::shell(
        200,
        &chat.title,
        "",
        if full { 2 * WHOLE } else { 0 },
        &main,
    ))
}

pub(super) async fn change(
    State(app): AppRef,
    Path((id, action)): Path<(Id, String)>,
    request: Request,
) -> Response {
    let run = async {
        let (parts, form) = submitted(&app, request).await?;
        let caller = person(&app, &parts).await?.ok_or(ErrorCode::Forbidden)?;
        let path = format!("/saved/{id}/{action}");
        if form.action != action || !csrf_valid(&app, &holder(&caller), &path, &form.csrf) {
            return Err(ErrorCode::Forbidden);
        }
        let expected = form.rev.ok_or(ErrorCode::InvalidInput)?;
        let (input, to) = match action.as_str() {
            "delete" => (
                Input::SavedDelete(Box::new(zack_proto::SavedDeleteInput { id, expected })),
                "/wiki/saved".to_string(),
            ),
            "redact" => {
                let passage = zack_proto::Secret::new(form.text.replace("\r\n", "\n"))?;
                (
                    Input::SavedRedact(Box::new(zack_proto::SavedRedactInput {
                        id,
                        expected,
                        passages: vec![passage],
                    })),
                    format!("/wiki/saved/{id}"),
                )
            }
            _ => return Err(ErrorCode::InvalidInput),
        };
        match phone::write(&app, &caller, &form, input).await {
            Ok(_) => Ok(redirect(&to)),
            Err(ErrorCode::StaleRevision) => Ok(notice(409, t!("saved.stale"), t!("saved.reload"))),
            Err(code) => Err(code),
        }
    };
    run.await.unwrap_or_else(home::unread)
}
