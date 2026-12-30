//! Read once under the session lock. A lost reply must repeat the original
//! request even if more lines (including another /save) have arrived meanwhile.
use zack_i18n::t;
mod log;
mod output;
mod scrub;

use crate::{
    client::Client,
    commands,
    dir::Dir,
    door::own,
    error::{Context, Error, Result},
    profile,
};
use log::{Chat, Log, Speech};
use scrub::Scrub;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::Duration;
use zack_proto::{Id, SavedAddInput, SavedReceipt, Time};

#[derive(clap::Args)]
pub struct Args {
    #[arg(long, help = t!("saved.from_command"))]
    from_command: bool,
    #[arg(long, help = t!("saved.session"))]
    session: Option<String>,
    #[arg(long, help = t!("saved.urgent_help"))]
    urgent: bool,
}

#[derive(Serialize, Deserialize)]
struct Cursor {
    last_id: String,
    last_time: String,
    part: u32,
    id: Id,
}

#[derive(Serialize, Deserialize)]
struct Pending {
    bytes: u64,
    urgent: bool,
    digest: String,
    confirmed: usize,
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    cursor: Option<Cursor>,
    pending: Option<Pending>,
}

fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn priority(note: &str) -> bool {
    let first = note.split_whitespace().next().unwrap_or_default();
    let word: String = first
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    matches!(
        word.to_lowercase().as_str(),
        "asap"
            | "fast"
            | "faster"
            | "urgent"
            | "urgently"
            | "quick"
            | "quickly"
            | "now"
            | "priority"
            | "срочно"
            | "быстро"
    )
}

fn stamp(message: &Speech) -> Option<Time> {
    message.time.parse().ok()
}

fn minute(message: &Speech) -> String {
    stamp(message)
        .map(|t| t.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

fn after<'a>(messages: &'a [Speech], cursor: Option<&Cursor>) -> Result<&'a [Speech]> {
    let Some(cursor) = cursor else {
        return Ok(messages);
    };
    if let Some(last) = messages.iter().rposition(|m| m.id == cursor.last_id) {
        return Ok(&messages[last + 1..]);
    }
    // Compaction can discard the previous message ID.
    if cursor.last_time.is_empty() {
        return Err(Error::invalid(t!("saved.lost")));
    }
    Ok(messages
        .iter()
        .position(|m| m.time > cursor.last_time)
        .map_or(&[], |i| &messages[i..]))
}

fn build(
    log: &Log,
    chat: &Chat,
    cursor: Option<&Cursor>,
    urgent: bool,
) -> Result<Option<SavedAddInput>> {
    if !chat.messages.iter().any(|m| m.note.is_none() && !m.skip) {
        return Err(Error::invalid(t!("saved.empty_log")));
    }
    let new = after(&chat.messages, cursor)?;
    let note = new
        .iter()
        .rev()
        .find(|m| m.role == "User")
        .and_then(|m| m.note.as_deref())
        .unwrap_or("")
        .trim()
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let urgent = urgent || priority(&note);
    let messages: Vec<_> = new
        .iter()
        .filter(|m| {
            !m.skip
                && m.note
                    .as_ref()
                    .is_none_or(|s| !s.is_empty() && flat(s) != flat(&note))
        })
        .collect();
    if cursor.is_some() && messages.is_empty() && note.is_empty() && (!urgent || new.is_empty()) {
        return Ok(None);
    }
    let mut scrub = Scrub::new();
    if scrub.clean(&log.session) != log.session {
        return Err(Error::invalid(t!("saved.invalid")));
    }
    let note = scrub.clean(&note);
    let mut title = flat(&scrub.clean(&chat.title));
    if title.is_empty() {
        title = "untitled".into();
    }
    let folder: String = flat(&scrub.clean(&chat.folder))
        .chars()
        .take(4000)
        .collect();
    let mut body = Vec::new();
    let mut role = "";
    for m in &messages {
        if m.role != role {
            role = m.role;
            body.push(format!("## {role}, {}", minute(m)));
        }
        body.push(scrub.clean(&m.text));
    }
    let mut text = String::new();
    if !note.is_empty() {
        text += &format!("Note from the user: {note}\n\n");
    }
    text += &format!(
        "Chat: {}\nFrom: {}, session {}, folder {}\n",
        title.chars().take(500).collect::<String>(),
        log.app,
        log.session,
        if folder.is_empty() {
            "unknown"
        } else {
            &folder
        }
    );
    let first = messages.first().copied();
    let last = messages.last().copied();
    if let (Some(a), Some(b)) = (first, last) {
        text += &format!(
            "Covers: {} to {} UTC, {} messages\n",
            minute(a),
            minute(b),
            messages.len()
        );
    } else {
        text += "Covers: no new messages, only the note above\n";
    }
    let part = cursor.map_or(1, |c| c.part.saturating_add(1));
    if let Some(c) = cursor {
        text += &format!(
            "Part {part} of this chat. Previous part: {}\nThis part holds only what was said after it.\n",
            c.id
        );
    }
    text += &format!("Secrets removed: {}\n\n---\n\n", scrub.removed);
    text += &body.join("\n\n");
    text.push('\n');
    let started_at = first.and_then(stamp);
    let ended_at = last.and_then(stamp);
    Ok(Some(SavedAddInput {
        session: log.session.clone(),
        app: log.app.into(),
        part,
        title: title.chars().take(180).collect(),
        folder: (!folder.is_empty()).then_some(folder),
        started_at: started_at.filter(|start| ended_at.is_none_or(|end| *start <= end)),
        ended_at,
        note: (!note.is_empty()).then(|| note.chars().take(4000).collect()),
        urgent: Some(urgent),
        text,
    }))
}

// Scrubbing has already removed controls except tab, LF and CR. Even a part
// made entirely of quotes or newlines expands at most twofold in JSON. Leave
// room for metadata below both the 4 MiB HTTP and 2,000,000 character limits.
const CHUNK: usize = 1_990_000;
fn parts(mut input: SavedAddInput) -> impl Iterator<Item = Result<(u32, Vec<u8>, bool)>> {
    let text = std::mem::take(&mut input.text);
    let mut offset = 0;
    std::iter::from_fn(move || {
        if offset == text.len() {
            return None;
        }
        let end = text.floor_char_boundary((offset + CHUNK).min(text.len()));
        input.text.clear();
        if offset != 0 {
            input.part += 1;
            input.text = format!("Part {} of this chat (continued).\n\n", input.part);
        }
        input.text.push_str(&text[offset..end]);
        offset = end;
        Some(
            serde_json::to_vec(&input)
                .map(|body| (input.part, body, end == text.len()))
                .map_err(|_| Error::invalid(t!("saved.encode"))),
        )
    })
}

fn write(dir: Option<&Dir>, name: &str, state: &State) -> bool {
    dir.is_some_and(|d| own::write(d, name, &serde_json::to_vec(state).unwrap()).is_ok())
}

fn read(dir: &Dir, name: &str) -> Result<State> {
    match dir.read_private(name) {
        Err(e) if e.is_not_found() => Ok(State::default()),
        Ok(bytes) => {
            serde_json::from_slice(&bytes).map_err(|_| Error::invalid(t!("saved.state_error")))
        }
        Err(e) => Err(e),
    }
}

fn read_only(error: &Error) -> bool {
    use std::io::ErrorKind::*;
    matches!(error, Error::Io { source, .. } if matches!(source.kind(), ReadOnlyFilesystem | PermissionDenied | StorageFull))
}

async fn send(client: &Client, log: &Log, urgent: bool) -> Result<String> {
    let profile = client.profile();
    let identity = format!(
        "{}\n{}\n{}\n{}\n{}",
        profile.origin, profile.workspace_id, profile.actor_id, log.app, log.session
    );
    let key = crate::seat::digest(&identity);
    let name = format!("save-{key}.json");
    let dir = client.store().profile_dir(client.id())?;
    let lock = match profile::wait_lock(&dir, &format!("save-{key}.lock"), Duration::from_secs(10))
        .await
    {
        Ok(lock) => Some(lock),
        Err(e) if read_only(&e) => None,
        Err(e) => return Err(e),
    };
    let mut state = read(&dir, &name)?;
    let len = log.path.metadata().at(t!("saved.read_error"))?.len();
    let mut writable = lock.as_ref().map(|_| &dir);
    let mut saved = None;
    let mut changed = false;
    loop {
        let bytes = state.pending.as_ref().map_or(len, |p| p.bytes);
        let flag = state.pending.as_ref().map_or(urgent, |p| p.urgent);
        let chat = log.read(bytes)?;
        let input = build(log, &chat, state.cursor.as_ref(), flag).map(|input| {
            input.map(|input| {
                let digest = hex::encode(Sha256::digest(serde_json::to_vec(&input).unwrap()));
                (input, digest)
            })
        });
        if let Some(p) = &state.pending
            && !matches!(&input, Ok(Some((_, digest))) if *digest == p.digest)
        {
            // Compaction or new filters can make the original request impossible to replay.
            state.pending = None;
            changed = true;
            continue;
        }
        let Some((input, digest)) = input? else {
            if changed && !write(writable, &name, &state) {
                writable = None;
            }
            break;
        };
        if state.pending.is_none() {
            state.pending = Some(Pending {
                bytes,
                urgent: flag,
                digest,
                confirmed: 0,
            });
            if !write(writable, &name, &state) {
                writable = None;
            }
        }
        let confirmed = state.pending.as_ref().unwrap().confirmed;
        let mut receipt = None;
        saved = input.urgent;
        for part in parts(input).skip(confirmed) {
            let (part, body, last) = part?;
            let key = format!("saved-{}", hex::encode(Sha256::digest(&body)));
            let reply = client.call_op_body("saved.add", &body, Some(&key)).await?;
            let added: SavedReceipt = reply.parse()?;
            if reply.staged || added.url != format!("/wiki/saved/{}", added.id) {
                return Err(Error::invalid(t!("saved.bad_reply")));
            }
            let pending = state.pending.as_mut().unwrap();
            pending.confirmed += 1;
            receipt = Some((part, added.id));
            if !last && !write(writable, &name, &state) {
                writable = None;
            }
        }
        let Some((part, id)) = receipt else {
            state.pending = None;
            changed = true;
            continue;
        };
        let last = chat.messages.last().unwrap();
        state.cursor = Some(Cursor {
            last_id: last.id.clone(),
            last_time: last.time.clone(),
            part,
            id,
        });
        state.pending = None;
        if !write(writable, &name, &state) {
            writable = None;
        }
        if bytes >= len {
            break;
        }
    }
    let id = state.cursor.unwrap().id;
    let label = match saved {
        Some(true) => t!("saved.priority"),
        Some(false) => t!("saved.success"),
        None => t!("saved.repeat"),
    };
    let mut output = format!("{label}: {}/wiki/saved/{id}", profile.origin);
    if changed {
        output.push('\n');
        output += t!("saved.changed");
    }
    if (saved.is_some() || changed) && writable.is_none() {
        output.push('\n');
        output += t!("saved.read_only");
    }
    Ok(output)
}

pub async fn run(args: Args, open: impl FnOnce() -> Result<Client>) -> Result<()> {
    let result = tokio::time::timeout(Duration::from_secs(90), async {
        let log = log::find(args.session.as_deref())?;
        send(&open()?, &log, args.urgent).await
    })
    .await
    .unwrap_or_else(|_| Err(Error::invalid(t!("saved.timeout"))));
    match result {
        Ok(line) => commands::print_line(&line),
        Err(e) => Err(output::failure(e)),
    }
}
