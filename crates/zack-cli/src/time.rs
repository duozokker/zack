//! `zack time`: start and stop the timer, add time with a phrase, and fetch what Clockify has. The
//! other operations of the noun go the way of all others.
use crate::{
    client::Client,
    commands,
    error::{Context, Error, Result},
};
use chrono::{DateTime, Datelike, Local, Utc};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::Write,
    path::PathBuf,
    time::Duration,
};
use zack_proto::{
    Date, Id, IssueDetail, KeyCallInput, KeyName, ProjectDetail, Time, TimeEntry, TimeListOutput,
    csv,
    phrase::{self, Said, hours},
};

pub const HELP: &str = "zack time start [PHRASE]   Start the timer, for example: zack time start Z-12 Review
zack time stop             Stop it
zack time add PHRASE       Add time, for example: zack time add 1:30 yesterday Z-12 Call
zack time clockify --key COLLECTION/NAME [--out FILE]
                           Write everything of Clockify into a table for the app

What is written here is noted as written by this installation. Whether it is billable, you say in the app.

";

/// Whether this verb is one of ours. The rest are operations.
pub fn knows(verb: &str) -> bool {
    matches!(verb, "start" | "stop" | "add" | "clockify")
}
pub async fn run(client: &Client, verb: &str, args: &[String]) -> Result<()> {
    if args.iter().any(|a| commands::asks_help(a)) {
        return commands::print_line(HELP.trim_end());
    }
    match verb {
        "stop" if args.is_empty() => stop(client).await,
        "start" => save(client, &args.join(" "), false).await,
        "add" if !args.is_empty() => save(client, &args.join(" "), true).await,
        "clockify" => clockify(client, args).await,
        _ => Err(Error::invalid(HELP.trim_end())),
    }
}

/// The timer of the person this installation belongs to.
async fn running(client: &Client) -> Result<Option<TimeEntry>> {
    let input = json!({"running": true, "agent": false, "limit": 1});
    let list: TimeListOutput = client.call_op("time.list", &input, None).await?.parse()?;
    Ok(list.items.into_iter().next())
}
async fn stop(client: &Client) -> Result<()> {
    let Some(entry) = running(client).await? else {
        return commands::print_line("No timer is running.");
    };
    let now = Utc::now();
    let edit = json!({"entry": {"id": entry.id, "expected": entry.rev, "end": now}});
    client.call_op("time.save", &edit, None).await?;
    let spent = hours(phrase::between(entry.start, now));
    commands::print_line(&format!("Stopped after {spent}."))
}

async fn save(client: &Client, text: &str, add: bool) -> Result<()> {
    use zack_proto::ErrorCode::{InvalidInput, NotFound};
    let now = Local::now();
    let mut said =
        phrase::read(text, now.date_naive()).map_err(|why| Error::invalid(why.text()))?;
    if add && !said.timed() {
        return Err(Error::invalid(phrase::Unclear::HowLong.text()));
    }
    if !add && (said.minutes.is_some() || said.end.is_some()) {
        return Err(Error::invalid(
            "Time that is over goes in with zack time add.",
        ));
    }
    let after = match (&said.day, said.start) {
        (Some(day), None) if *day != now.date_naive() => last(client, *day).await?,
        _ => None,
    };
    let span = said.span(&now, |_| after);
    let (start, end) = span.map_err(|why| Error::invalid(why.text()))?;
    let mut entry =
        json!({"id": Id::new_v4(), "expected": "0", "start": start, "zone": phrase::zone()});
    if let Some(end) = end {
        entry["end"] = json!(end);
    }
    let mut unknown = HashSet::new();
    let on = loop {
        match place(client, &said, &mut entry).await {
            Err(e)
                if matches!(e.api_code(), Some(NotFound | InvalidInput))
                    && let Some(key) = &said.issue
                    && matches!(key.parse(), Ok(zack_proto::Ref::IssueKey(_))) =>
            {
                // A word like ISO-9001 can precede the actual issue.
                unknown.insert(key.clone());
                said = phrase::read_with(text, now.date_naive(), "", |key| !unknown.contains(key))
                    .map_err(|why| Error::invalid(why.text()))?;
            }
            other => break other?,
        }
    };
    if !said.note.is_empty() {
        entry["note"] = json!(said.note);
    }
    client
        .call_op("time.save", &json!({"entry": entry}), None)
        .await?;
    let day = start.with_timezone(&Local);
    commands::print_line(&match end {
        None => format!("The timer runs{on}."),
        Some(end) => format!(
            "{} on {}{on}.",
            hours(phrase::between(start, end)),
            day.format("%A, %B %-d")
        ),
    })
}
/// Issue and project of the phrase, and how they are called.
async fn place(client: &Client, said: &Said, entry: &mut Value) -> Result<String> {
    if let Some(n) = &said.issue {
        let input = json!({"ref": n, "limit": 1});
        let issue: IssueDetail = client.call_op("issue.get", &input, None).await?.parse()?;
        entry["issue"] = json!(issue.id);
        return Ok(format!(
            ", {} {}",
            issue.key.as_ref().unwrap_or(n),
            issue.title
        ));
    }
    let Some(name) = &said.project else {
        return Ok(String::new());
    };
    let projects = projects(client).await?;
    let low = |text: &str| text.to_lowercase().replace(' ', "-");
    let found = projects
        .iter()
        .find(|p| p.slug == *name || low(&p.name) == *name);
    let found = found.ok_or_else(|| Error::invalid(format!("There is no project “{name}”.")))?;
    entry["project"] = json!(found.id);
    Ok(format!(", {}", found.name))
}
async fn projects(client: &Client) -> Result<Vec<ProjectDetail>> {
    let mut all = vec![];
    let mut cursor: Option<String> = None;
    loop {
        let mut input = json!({"limit": 100});
        if let Some(cursor) = &cursor {
            input["cursor"] = json!(cursor);
        }
        let reply = client.call_op("project.list", &input, None).await?;
        let page: zack_proto::List<ProjectDetail> = reply.parse()?;
        all.extend(page.items);
        cursor = page.cursor;
        if cursor.is_none() {
            return Ok(all);
        }
    }
}
/// When the last entry of that day ended.
async fn last(client: &Client, day: Date) -> Result<Option<Time>> {
    let input = json!({"from": day, "to": day, "agent": false, "limit": 100});
    let list: TimeListOutput = client.call_op("time.list", &input, None).await?.parse()?;
    Ok(list.items.iter().filter_map(|e| e.end).max())
}

// ── Clockify ───────────────────────────────────────────────────────────────

const HOST: &str = "https://api.clockify.me/api/v1";
const PAGE: usize = 1000;

/// Zack sends every request itself and adds the key, so this computer never has it.
struct Clockify<'a> {
    client: &'a Client,
    key: KeyName,
}
impl Clockify<'_> {
    async fn get(&self, path: &str) -> Result<Vec<Value>> {
        for wait in [2, 10, 30, 60, 0] {
            let input = KeyCallInput {
                r#ref: self.key.clone(),
                method: "GET".into(),
                url: format!("{HOST}{path}"),
                headers: Default::default(),
                body: None,
                body_base64: None,
            };
            let mut answer = self.client.key_call(&input, None).await?;
            let mut body = vec![];
            while let Some(piece) = answer.next().await? {
                body.extend(piece);
            }
            match answer.status {
                200 => {
                    let read = serde_json::from_slice(&body);
                    let read: Value = read.map_err(|_| {
                        Error::Network("Clockify sent something unreadable.".into())
                    })?;
                    return Ok(match read {
                        Value::Array(all) => all,
                        one => vec![one],
                    });
                }
                // Too many requests. A free workspace allows 30 an hour.
                429 if wait > 0 => tokio::time::sleep(Duration::from_secs(wait)).await,
                429 => {
                    return Err(Error::Network(
                        "Clockify allows no more requests for now. Try again in an hour.".into(),
                    ));
                }
                401 | 403 => {
                    return Err(Error::invalid("Clockify does not accept this key."));
                }
                other => return Err(Error::Network(format!("Clockify answered {other}."))),
            }
        }
        Err(Error::Network("Clockify does not answer.".into()))
    }
    async fn pages(&self, path: &str) -> Result<Vec<Value>> {
        let mut all = vec![];
        for page in 1.. {
            let some = self
                .get(&format!("{path}&page-size={PAGE}&page={page}"))
                .await?;
            let more = some.len() == PAGE;
            all.extend(some);
            if !more {
                break;
            }
        }
        Ok(all)
    }
}
fn text<'a>(row: &'a Value, name: &str) -> &'a str {
    row[name].as_str().unwrap_or_default()
}
/// An ID goes into the path of the next request.
fn part(row: &Value) -> Result<&str> {
    let id = text(row, "id");
    let good = !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric());
    good.then_some(id)
        .ok_or_else(|| Error::Network("Clockify sent something unreadable.".into()))
}

/// The columns of Clockify's own detailed report as far as the app reads them, and the ID.
pub const COLUMNS: [&str; 13] = [
    "ID",
    "Project",
    "Client",
    "Description",
    "User",
    "Email",
    "Billable",
    "Start",
    "End",
    "Minutes",
    "Hourly rate",
    "Currency",
    "Time zone",
];
/// One entry as a line. What still runs in Clockify stays there.
pub fn table_row(
    entry: &Value,
    user: &Value,
    projects: &HashMap<String, Value>,
) -> Option<[String; 13]> {
    let time = &entry["timeInterval"];
    let at = |name: &str| text(time, name).parse::<DateTime<Utc>>().ok();
    let (start, end) = (at("start")?, at("end")?);
    let project = projects
        .get(text(entry, "projectId"))
        .unwrap_or(&Value::Null);
    let rate = [&entry["hourlyRate"], &project["hourlyRate"]];
    let rate = rate
        .into_iter()
        .find(|r| r["amount"].as_i64().is_some_and(|a| a > 0));
    let billable = entry["billable"].as_bool() == Some(true);
    Some([
        text(entry, "id").into(),
        text(project, "name").into(),
        text(project, "clientName").into(),
        text(entry, "description").into(),
        text(user, "name").into(),
        text(user, "email").into(),
        if billable { "Yes" } else { "No" }.into(),
        start.to_rfc3339(),
        end.to_rfc3339(),
        phrase::between(start, end).to_string(),
        rate.and_then(|r| r["amount"].as_i64())
            .map(|a| format!("{}.{:02}", a / 100, a % 100))
            .unwrap_or_default(),
        rate.map(|r| text(r, "currency").to_owned())
            .unwrap_or_default(),
        text(&user["settings"], "timeZone").into(),
    ])
}
async fn clockify(client: &Client, args: &[String]) -> Result<()> {
    let (mut key, mut out) = (None, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let value = args.next();
        match (arg.as_str(), value) {
            ("--key", Some(name)) => {
                key = Some(
                    name.parse::<KeyName>()
                        .map_err(|_| Error::invalid("Name the key like clockify/API_KEY."))?,
                )
            }
            ("--out", Some(path)) => out = Some(PathBuf::from(path)),
            _ => return Err(Error::invalid(HELP.trim_end())),
        }
    }
    let Some(key) = key else {
        return Err(Error::invalid(
            "Store the key once: zack keys set clockify/API_KEY --host api.clockify.me --as header:X-Api-Key\nThen: zack time clockify --key clockify/API_KEY",
        ));
    };
    let today = Local::now();
    let out = out.unwrap_or_else(|| {
        format!(
            "clockify-{}-{:02}-{:02}.csv",
            today.year(),
            today.month(),
            today.day()
        )
        .into()
    });
    let from = Clockify { client, key };
    let mut lines = csv::line(COLUMNS);
    let (mut count, mut people) = (0, 0);
    for workspace in from.get("/workspaces").await? {
        let at = format!("/workspaces/{}", part(&workspace)?);
        let projects = from.pages(&format!("{at}/projects?hydrated=true")).await?;
        let projects: HashMap<String, Value> = projects
            .into_iter()
            .map(|p| (text(&p, "id").to_owned(), p))
            .collect();
        for user in from.pages(&format!("{at}/users?status=ALL")).await? {
            let entries = from
                .pages(&format!(
                    "{at}/user/{}/time-entries?hydrated=false",
                    part(&user)?
                ))
                .await?;
            let rows: Vec<_> = entries
                .iter()
                .filter_map(|e| table_row(e, &user, &projects))
                .collect();
            people += usize::from(!rows.is_empty());
            count += rows.len();
            lines.extend(rows.iter().map(|r| csv::line(r.iter().map(String::as_str))));
            eprintln!("{count} entries so far");
        }
    }
    // Hours and rates of everybody are for nobody else on this computer.
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&out).at(out.display())?;
    file.write_all(lines.as_bytes()).at(out.display())?;
    commands::print_line(&format!(
        "{count} entries of {people} people in {}\nIn the app: Time, Import, and choose this file.",
        out.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_of_clockify_becomes_a_line() {
        let project = json!({"id": "p1", "name": "Website", "clientName": "Acme",
            "hourlyRate": {"amount": 9050, "currency": "EUR"}});
        let projects = HashMap::from([("p1".to_string(), project)]);
        let user = json!({"id": "u1", "name": "Mara", "email": "mara@example.test",
            "settings": {"timeZone": "Europe/Berlin"}});
        let entry = json!({"id": "e1", "projectId": "p1", "description": "=1+1, call", "billable": true,
            "timeInterval": {"start": "2026-12-21T08:00:00Z", "end": "2026-12-21T09:30:00Z"}});
        let row = table_row(&entry, &user, &projects).unwrap();
        assert_eq!(
            row[..7],
            [
                "e1",
                "Website",
                "Acme",
                "=1+1, call",
                "Mara",
                "mara@example.test",
                "Yes"
            ]
        );
        assert_eq!(row[9..], ["90", "90.50", "EUR", "Europe/Berlin"]);
        // It still runs there.
        let runs =
            json!({"id": "e2", "timeInterval": {"start": "2026-12-21T08:00:00Z", "end": null}});
        assert_eq!(table_row(&runs, &user, &projects), None);
        assert!(part(&json!({"id": "../keys"})).is_err());
    }
}
