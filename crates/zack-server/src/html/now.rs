//! What the agents of this person do right now, for the phone and for a screen on the wall. The page
//! loads itself again, so it needs no script.
use super::{crm, home::*, *};
use zack_core::now::{self, Shown};
use zack_proto::Presence;
use zack_proto::now::{Other, Standing, parts, standing};

pub(super) const NOW: &str = "/now";
pub(super) const CSS: &str = include_str!("now.css");

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new().route(NOW, routing::get(page).post(page_post))
}
async fn page_post(State(app): AppRef, request: Request) -> Response {
    enter(&app, NOW, request).await
}
async fn page(State(app): AppRef, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let run = async {
        let Some(caller) = person(&app, &parts).await? else {
            return Ok(front(NOW).show(&app, &parts, 200, None));
        };
        let who = caller.principal;
        let mut tx = app.scoped(who.workspace, who.actor).await?;
        let viewer = Viewer::load(&mut tx, who).await?;
        let (at, all) = now::shown(&mut tx, &viewer).await?;
        // Whom it belongs to sees what it does. The others hear that somebody is at work.
        let others = match all.is_empty() {
            true => now::others(&mut tx, &viewer).await?,
            false => vec![],
        };
        let working = |o: &&Other| o.state == Presence::Working;
        let others = others.iter().filter(working).count();
        let mut all: Vec<(Standing, Option<i64>, Shown)> = all
            .into_iter()
            .map(|s| {
                let age = s.live.sign.map(|sign| (at - sign).num_seconds());
                (standing(s.live.state, age), age, s)
            })
            .collect();
        all.sort_by_key(|(standing, ..)| *standing);
        let busy = all.iter().any(|(s, ..)| *s == Standing::Working);
        let ids: Vec<_> = all.iter().filter_map(|(.., s)| s.live.issue).collect();
        let named = crm::of_issues(&mut tx, &viewer, &ids, &[]).await?;
        let head = format!(
            "<meta http-equiv=\"refresh\" content=\"{}\"><style>{CSS}</style>",
            if busy { 10 } else { 30 }
        );
        Ok(phone::shell_with(
            200,
            t!("now.now"),
            NOW,
            0,
            &head,
            &list(&all, others, &named),
        ))
    };
    run.await.unwrap_or_else(failed)
}
fn list(all: &[(Standing, Option<i64>, Shown)], others: usize, named: &[crm::Named]) -> String {
    if all.is_empty() {
        return format!(
            "<section class=\"card\"><h1>{}</h1><p>{}</p></section>",
            match others {
                0 => t!("now.nobody").into(),
                n => tn!("now.others", n),
            },
            t!("now.shows_up")
        );
    }
    let mut out = String::from("<section class=\"card\"><ul class=\"live\">");
    for (n, (standing, age, s)) in all.iter().enumerate() {
        // The end of the page and the line about the rest need room too.
        if out.len() > CARD - CSS.len() - 2_000 {
            let more = t!("now.more", n = all.len() - n);
            let _ = write!(out, "<li><div>{more}</div>");
            break;
        }
        let class = match standing {
            Standing::Needs => " class=\"needs\"",
            Standing::Working => " class=\"working\"",
            Standing::Quiet | Standing::Idle => "",
        };
        let (words, age) = parts(s.live.state, s.live.doing.as_ref(), *age);
        let words = worded(&words);
        let age = age.map_or(String::new(), |age| {
            format!("<i> · {}</i>", esc(&worded(&age)))
        });
        let title = s.project.as_ref().unwrap_or(&s.agent);
        let number = s.issue.as_ref();
        let mut about: Vec<String> = number
            .map(|(number, title)| format!("{number} {}", cut(title, 120)))
            .into_iter()
            .collect();
        // A computer is often called like its agent, and an agent without a project is the title.
        let mut said = vec![title];
        for name in [&s.agent, &s.machine] {
            if !said.contains(&name) {
                said.push(name);
                about.push(cut(name, 80));
            }
        }
        let about = about.join(" · ");
        let row = format!(
            "<b>{}</b><span><em>{}</em>{age}</span><small>{about}</small>",
            cut(title, 80),
            esc(&words)
        );
        let _ = match s.live.issue {
            Some(id) => write!(out, "<li><a href=\"/issues/{id}\"{class}>{row}</a>"),
            None => write!(out, "<li><div{class}>{row}</div>"),
        };
        if let Some((to, name)) = crm::beside(named, s.live.issue, None) {
            let _ = write!(
                out,
                "<a class=\"cust\" href=\"{to}\">{}</a>",
                cut(&name, 60)
            );
        }
    }
    out + "</ul></section>"
}
