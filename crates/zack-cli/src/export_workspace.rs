//! `zack export <dir>`: everything this connection may read, as a folder that reads without Zack.
//!
//! The rows of `GET /api/v1/sync` go straight into `data/<kind>.json`, and so do what the list
//! leaves out, earlier versions of pages and the proof issues were closed on. The readable files are
//! written from there, so memory holds names and places and no texts. All of it goes into
//! `<dir>.unfinished`, which takes the name when it is complete.
use crate::{
    client::{self, Client},
    commands,
    dir::{Access, Dir},
    door::{Ours, own, take},
    error::{Context, Error, Result},
};
use pulldown_cmark::{Event, Options, Parser, Tag};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet, btree_map::Entry},
    fs::{DirBuilder, File},
    io::{Read, Seek, SeekFrom, Write},
    ops::Range,
    path::PathBuf,
};
use unicode_normalization::UnicodeNormalization;
use zack_proto::{
    Answer, Comment, Contact, ContactNote, Cycle, Edge, ErrorCode, Fact, Id, Issue, IssueDetail,
    List, Milestone, Page, PageVersion, Project, Proof, REPLICA_KINDS, Relation, Request,
    RequestBody, Scope, Status, Time, TimeEntry, Vouched, read_reply, sheet,
};

mod customers;

#[derive(clap::Args)]
pub struct Args {
    /// A new or empty folder.
    pub dir: PathBuf,
}

pub async fn run(client: &Client, args: Args) -> Result<()> {
    let path = std::path::absolute(&args.dir).at(args.dir.display())?;
    let name = args.dir.file_name().and_then(|name| name.to_str());
    let (Some(parent), Some(name)) = (path.parent(), name) else {
        return Err(Error::invalid(
            "Name a folder of its own, for example: zack export ./zack-backup",
        ));
    };
    let parent = Dir::export_root(parent)?;
    if parent.entry(name).is_ok() && !parent.child(name)?.names()?.is_empty() {
        let message = format!("{} is not empty.", args.dir.display());
        return Err(Error::invalid(message));
    }
    let unfinished = format!("{name}.unfinished");
    let at = parent.path().join(&unfinished);
    // Fails when it is there, so no two exports write into one folder. `private_child` closes it to
    // others before anything is in it.
    DirBuilder::new().create(&at).at(format!(
        "{} (left by an export that was cut off? Delete it)",
        at.display()
    ))?;
    let done = fill(client, parent.private_child(&unfinished)?).await;
    let done = done.and_then(|said| {
        own::rename(&parent, &unfinished, name).at(args.dir.display())?;
        Ok(said)
    });
    if done.is_err() {
        let _ = take(&at, Ours::Tree);
    }
    commands::print_line(&format!("{} in {}\n{MISSING}", done?, args.dir.display()))
}

const MISSING: &str = "Not in it: the log of changes, key values, linked files, archived issues and \
                       pages, other people's private things, and your private ones if zack connect \
                       did not allow them.";

/// A page of the list. Every field but the cursor is required: a reply that is not whole must
/// never end the list.
#[derive(Deserialize)]
struct Listing {
    more: bool,
    cursor: Option<String>,
    /// It is not from the copy that the page before was from.
    newer: Option<bool>,
    objects: Vec<Value>,
}
/// So often the list may change under an export before it gives up.
const STARTS: usize = 5;

/// Writes the whole export. Returns what is in it.
async fn fill(client: &Client, root: Dir) -> Result<String> {
    let mut data = Data {
        dir: root.private_child("data")?,
        kinds: BTreeMap::new(),
    };
    let mut starts = 1;
    while !list(client, &mut data).await? {
        if starts == STARTS {
            return Err(Error::Network(
                "Another program with this sign-in keeps loading everything. Nothing was exported. Try again when it is done.".into(),
            ));
        }
        starts += 1;
        data.empty()?;
    }
    customers::fetch(client, &mut data).await?;
    let counts = Book::default().write(client, &mut data, &root).await?;
    data.close()?;
    Ok(counts)
}

/// Reads the list to its end. `false`: the server went on in a newer copy or has none any more, so
/// what is there now does not fit together. Only the changes would settle that, and an export reads
/// none.
async fn list(client: &Client, data: &mut Data) -> Result<bool> {
    let first = "/api/v1/sync?since=0&limit=200";
    let mut target = first.to_owned();
    loop {
        let page = match client.get(&target).await {
            Err(e) if target != first && e.api_code() == Some(ErrorCode::CursorExpired) => {
                return Ok(false);
            }
            page => page?,
        };
        let page: Listing = serde_json::from_slice(&page).map_err(|_| unreadable())?;
        if page.newer == Some(true) {
            return Ok(false);
        }
        for row in &page.objects {
            data.add(row)?;
        }
        if !page.more {
            return Ok(true);
        }
        let cursor = page.cursor.ok_or_else(unreadable)?;
        let cursor = client::form(&[("cursor", &cursor)]);
        let next = format!("{first}&{}", String::from_utf8_lossy(&cursor));
        // The same place again would never end.
        if next == target {
            return Err(unreadable());
        }
        target = next;
    }
}

/// The answer of a read operation.
async fn read<T: Answer>(client: &Client, op: &str, input: &Value) -> Result<T> {
    let data = client.call_op(op, input, None).await?.body["data"].take();
    read_reply(&data).map_err(|_| unreadable())
}

/// Every version of a page that may be read, newest first. They go into `data/` on the way.
async fn versions(client: &Client, data: &mut Data, page: Id) -> Result<Vec<PageVersion>> {
    let (mut all, mut input) = (vec![], json!({ "page": page }));
    loop {
        let list: List<Value> = read(client, "page.history", &input).await?;
        for item in &list.items {
            data.append("page_version", item)?;
            all.push(read_reply(item).map_err(|_| unreadable())?);
        }
        let Some(cursor) = list.cursor else {
            return Ok(all);
        };
        input["cursor"] = cursor.into();
    }
}

/// What an issue was handed in, finished or canceled on. `Some(None)`: the issue has changed since
/// the list was read, so what it says now is not about what is exported.
type Closing = Option<Option<Vouched>>;
async fn proof(client: &Client, data: &mut Data, id: Id) -> Result<Closing> {
    let issue: Issue = data.get("issue", id)?;
    if let Status::Triage | Status::Backlog | Status::Todo | Status::InProgress = issue.status {
        return Ok(None);
    }
    let input = json!({ "ref": format!("Z-{}", issue.number), "limit": 1 });
    let now: IssueDetail = read(client, "issue.get", &input).await?;
    if now.rev != issue.rev {
        return Ok(Some(None));
    }
    if let Some(proof) = &now.proof {
        data.append("proof", &json!({ "issue": id, "proof": proof }))?;
    }
    Ok(now.proof.map(Some))
}

fn unreadable() -> Error {
    Error::Network("The server sent a reply that is not whole or that this zack cannot read. Nothing was exported.".into())
}

// ---- The rows ----

/// `data/<kind>.json`, written as the rows arrive and read back by their place in it.
struct Data {
    dir: Dir,
    kinds: BTreeMap<String, Kind>,
}
struct Kind {
    file: File,
    end: u64,
    rows: BTreeMap<Id, (u64, usize)>,
}
impl Data {
    fn kind(&mut self, kind: &str) -> Result<&mut Kind> {
        Ok(match self.kinds.entry(kind.to_owned()) {
            Entry::Occupied(known) => known.into_mut(),
            // `private_file` takes a name and no path, whatever a server calls a kind.
            Entry::Vacant(new) => new.insert(Kind {
                file: self
                    .dir
                    .private_file(format!("{kind}.json"), Access::Lock)?,
                end: 0,
                rows: BTreeMap::new(),
            }),
        })
    }
    fn add(&mut self, row: &Value) -> Result<()> {
        let id = row["id"].as_str().and_then(|id| id.parse().ok());
        let (Some(kind), Some(id)) = (row["kind"].as_str(), id) else {
            return Err(unreadable());
        };
        let at = self.append(kind, row)?;
        self.kind(kind)?.rows.insert(id, at);
        Ok(())
    }
    /// One more row of a kind. Returns where it stands.
    fn append(&mut self, kind: &str, row: &Value) -> Result<(u64, usize)> {
        let line = row.to_string();
        let kind = self.kind(kind)?;
        let before = if kind.end == 0 { "[\n" } else { ",\n" };
        write!(kind.file, "{before}{line}").at("data")?;
        let at = (kind.end + 2, line.len());
        kind.end += 2 + line.len() as u64;
        Ok(at)
    }
    /// Forgets every row.
    fn empty(&mut self) -> Result<()> {
        for kind in self.kinds.values_mut() {
            kind.file.set_len(0).at("data")?;
            kind.file.rewind().at("data")?;
            (kind.end, kind.rows) = (0, BTreeMap::new());
        }
        Ok(())
    }
    fn close(&mut self) -> Result<()> {
        for kind in REPLICA_KINDS.split_whitespace() {
            self.kind(kind)?;
        }
        for kind in self.kinds.values_mut() {
            let end = if kind.end == 0 { "[]" } else { "\n]" };
            writeln!(kind.file, "{end}")
                .and_then(|()| kind.file.sync_all())
                .at("data")?;
        }
        Ok(())
    }
    fn get<T: Answer>(&self, kind: &str, id: Id) -> Result<T> {
        let kind = &self.kinds[kind];
        let (at, len) = kind.rows[&id];
        let mut line = vec![0; len];
        // Further rows go to the end again.
        let mut file = &kind.file;
        file.seek(SeekFrom::Start(at))
            .and_then(|_| file.read_exact(&mut line))
            .and_then(|()| file.seek(SeekFrom::End(0)))
            .at("data")?;
        let row: Value = serde_json::from_slice(&line).map_err(|_| unreadable())?;
        read_reply(&row["data"]).map_err(|_| unreadable())
    }
    fn each<'a, T: Answer + 'a>(
        &'a self,
        kind: &'a str,
    ) -> impl Iterator<Item = Result<(Id, T)>> + 'a {
        let ids = self.kinds.get(kind).map(|kind| kind.rows.keys());
        ids.into_iter()
            .flatten()
            .map(move |id| Ok((*id, self.get(kind, *id)?)))
    }
}

// ---- The readable files ----

const README: &str = "README.md";
/// The lists a file can have, in this order.
const SECTIONS: &str =
    "Projects Sub-issues Relations Milestones Cycles Issues Questions Contacts Pages";

/// What the files say about each other. No issue text, comment or page is held here.
#[derive(Default)]
struct Book {
    /// People, labels, milestones and cycles.
    names: HashMap<Id, String>,
    /// Every way a text writes a reference, to the name and the place of what it means.
    refs: HashMap<String, (String, String)>,
    /// The lists in a project's, an issue's or, under `Id::nil()`, the first file, by heading.
    lists: HashMap<(Id, &'static str), String>,
    /// File names that are taken.
    used: HashSet<String>,
    comments: HashMap<Id, Vec<(Time, Id)>>,
}
impl Book {
    async fn write(mut self, client: &Client, data: &mut Data, root: &Dir) -> Result<String> {
        for kind in ["actor", "label", "milestone", "cycle"] {
            for row in data.each::<Value>(kind) {
                let (id, row) = row?;
                let name = row["name"].as_str().unwrap_or_default();
                self.names.insert(id, plain(name));
            }
        }
        let projects = self.projects(data)?;
        let issues = self.issues(data)?;
        let pages = self.pages(data)?;
        self.rest(data)?;
        for (id, place) in &issues {
            let proof = proof(client, data, *id).await?;
            write(root, place, &self.issue(data, *id, place, proof)?)?;
        }
        for (id, place) in &pages {
            let versions = versions(client, data, *id).await?;
            write(root, place, &self.page(data, *id, place, &versions)?)?;
        }
        for (id, place) in &projects {
            write(root, place, &self.project(data, *id, place)?)?;
        }
        write(root, "memory/facts.md", &self.facts(data)?)?;
        let times = self.times(data)?;
        if times.lines().count() > 1 {
            write(root, "time.csv", &times)?;
        }
        let customers = customers::folder(&self, data, root)?;
        let mut counts = vec![
            count(issues.len(), "issue"),
            count(projects.len(), "project"),
            count(pages.len(), "page"),
        ];
        counts.extend(customers.clone());
        let counts = counts.join(", ");
        let mut text = format!("# Zack export\n\n{counts}.\n");
        self.sections(&mut text, Id::nil());
        text.push_str(&format!(
            "\n[Facts](memory/facts.md){} · `data/` holds the same and more, one file per kind, each \
             row as the server sends it.\n\n{MISSING}\n",
            if customers.is_some() { " · [Customers](customers/README.md)" } else { "" }
        ));
        write(root, README, &text)?;
        Ok(counts)
    }

    fn list(&mut self, owner: Id, heading: &'static str, line: String) {
        let list = self.lists.entry((owner, heading)).or_default();
        list.push_str(&format!("- {line}\n"));
    }
    fn sections(&self, text: &mut String, owner: Id) {
        for heading in SECTIONS.split(' ') {
            if let Some(lines) = self.lists.get(&(owner, heading)) {
                text.push_str(&format!("\n## {heading}\n\n{lines}"));
            }
        }
    }
    /// The link to what a reference means, when that is in the export.
    fn to(&self, from: &str, reference: &str) -> Option<String> {
        let (label, place) = self.refs.get(reference)?;
        Some(link(label, from, place))
    }
    fn refer(&mut self, keys: impl IntoIterator<Item = String>, label: &str, place: &str) {
        for key in keys {
            self.refs
                .entry(key)
                .or_insert_with(|| (label.into(), place.into()));
        }
    }
    fn person(&self, id: Id) -> String {
        self.names.get(&id).map_or("Someone", |name| name).into()
    }
    /// The project or issue a thing is listed under, and the file that lists it.
    fn owner(&self, kind: &str, id: Option<Id>) -> (Id, String) {
        id.and_then(|id| Some((id, self.refs.get(&format!("{kind}:{id}"))?.1.clone())))
            .unwrap_or((Id::nil(), README.into()))
    }

    fn projects(&mut self, data: &Data) -> Result<Vec<(Id, String)>> {
        let mut places = vec![];
        for row in data.each::<Project>("project") {
            let (id, row) = row?;
            let dir = unique(&mut self.used, "projects/", &row.slug, "");
            let place = format!("{dir}/{README}");
            let name = plain(&row.name);
            let keys = [format!("project:{id}"), format!("project:{}", row.slug)];
            self.refer(keys, &name, &place);
            self.list(Id::nil(), "Projects", link(&name, README, &place));
            places.push((id, place));
        }
        Ok(places)
    }

    fn issues(&mut self, data: &Data) -> Result<Vec<(Id, String)>> {
        let mut found = vec![];
        for row in data.each::<Issue>("issue") {
            let (id, mut issue) = row?;
            (issue.body, issue.stand) = (None, None);
            found.push((id, issue));
        }
        found.sort_by_key(|(_, issue)| issue.number);
        let mut places = vec![];
        for (id, issue) in &found {
            let (_, index) = self.owner("project", issue.project);
            let folder = index.strip_suffix(README).filter(|f| !f.is_empty());
            let folder = folder.unwrap_or("issues/");
            // Numbers are unique, so these names are too.
            let number = issue.number;
            let file = format!("Z-{number} {}", clean(&issue.title));
            let place = format!("{folder}{}.md", file.trim_end());
            let label = format!("Z-{number} {}", plain(&issue.title));
            let keys = [
                format!("Z-{number}"),
                format!("ZCK-{number}"),
                format!("issue:{id}"),
            ];
            self.refer(keys, &label, &place);
            places.push((*id, place));
        }
        // Only now is every parent known by its place.
        for (id, issue) in found {
            let key = format!("issue:{id}");
            let (owner, index) = self.owner("project", issue.project);
            let state = word(&issue.status).replace("In progress", "Working");
            if let Some(line) = self.to(&index, &key) {
                self.list(owner, "Issues", format!("{line} · {state}"));
            }
            if let Some(parent) = issue.parent
                && let Some((_, above)) = self.refs.get(&format!("issue:{parent}"))
                && let Some(line) = self.to(above, &key)
            {
                self.list(parent, "Sub-issues", format!("{line} · {state}"));
            }
        }
        Ok(places)
    }

    fn pages(&mut self, data: &Data) -> Result<Vec<(Id, String)>> {
        let mut found = vec![];
        for row in data.each::<Page>("page") {
            let (id, mut page) = row?;
            page.markdown = String::new();
            found.push((id, page));
        }
        // A shared page keeps its name, and its references, when a private one has the same.
        found.sort_by_key(|(id, page)| (page.slug.clone(), page.scope == Scope::Private, *id));
        let mut places = vec![];
        for (id, page) in found {
            let slug = &page.slug;
            let (above, last) = slug.rsplit_once('/').unwrap_or(("", slug));
            let above = above.split('/').map(|part| clean(part) + "/");
            let folder: String = above.filter(|part| part.len() > 1).collect();
            let place = unique(&mut self.used, &format!("wiki/{folder}"), last, ".md");
            let name = plain(&page.title);
            let (owner, index) = self.owner("project", page.project);
            let of = index
                .strip_prefix("projects/")
                .and_then(|path| path.split('/').next())
                .map(|project| format!("{project}:{slug}"));
            let keys = [
                id.to_string(),
                format!("page:{id}"),
                slug.clone(),
                format!("wiki:{slug}"),
            ];
            self.refer(keys.into_iter().chain(of), &name, &place);
            self.list(Id::nil(), "Pages", link(&name, README, &place));
            if !owner.is_nil() {
                self.list(owner, "Pages", link(&name, &index, &place));
            }
            places.push((id, place));
        }
        Ok(places)
    }

    /// Comments, relations, milestones, cycles, questions and contacts.
    fn rest(&mut self, data: &Data) -> Result<()> {
        for row in data.each::<Comment>("comment") {
            let (id, comment) = row?;
            let (_, place) = self.owner("issue", Some(comment.issue));
            let label = format!("a comment by {}", self.person(comment.author));
            self.refer([format!("comment:{id}")], &label, &place);
            let list = self.comments.entry(comment.issue).or_default();
            list.push((comment.at, id));
        }
        self.comments.values_mut().for_each(|list| list.sort());
        for row in data.each::<Edge>("issue_relation") {
            let (_, edge) = row?;
            let (there, back) = match edge.relation {
                Relation::Blocks => ("Blocks", "Blocked by"),
                Relation::Duplicate => ("Duplicate of", "Has duplicate"),
                Relation::Relates => ("Related to", "Related to"),
            };
            for (at, how, other) in [(edge.from, there, edge.to), (edge.to, back, edge.from)] {
                if !edge.removed
                    && let Some((_, place)) = self.refs.get(&format!("issue:{at}"))
                    && let Some(line) = self.to(place, &format!("issue:{other}"))
                {
                    self.list(at, "Relations", format!("{how} {line}"));
                }
            }
        }
        for row in data.each::<Milestone>("milestone") {
            let (_, m) = row?;
            let due = m.due_on.map_or_else(String::new, |d| format!(" · due {d}"));
            self.list(m.project, "Milestones", format!("{}{due}", plain(&m.name)));
        }
        for row in data.each::<Cycle>("cycle") {
            let (_, c) = row?;
            let line = format!("{} · {} to {}", plain(&c.name), c.start, c.end);
            self.list(self.owner("project", c.project).0, "Cycles", line);
        }
        self.requests(data)?;
        self.contacts(data)
    }

    /// Worked time as one table for a spreadsheet, the same one the app writes. Money is in it for whom
    /// the server sends it.
    fn times(&self, data: &Data) -> Result<String> {
        let projects = data.each::<Project>("project");
        let projects: HashMap<Id, Project> = projects.collect::<Result<_>>()?;
        let issues = data.each::<Issue>("issue");
        let issues: HashMap<Id, Issue> = issues.collect::<Result<_>>()?;
        let entries = data.each::<TimeEntry>("time_entry");
        let mut entries = entries.collect::<Result<Vec<_>>>()?;
        entries.sort_by_cached_key(|(_, e)| (e.day, self.person(e.person).to_lowercase(), e.start));
        let money = entries.iter().any(|(_, e)| e.rate_cents.is_some());
        let rows = entries.into_iter().map(|(_, e)| {
            let issue = e.issue.and_then(|id| issues.get(&id));
            let project = e.project.and_then(|id| projects.get(&id));
            sheet::Hours {
                settled: sheet::Settled::of(&e),
                day: e.day,
                person: self.person(e.person),
                author: self.person(e.author),
                agent: e.agent,
                project: project.map(|p| p.name.clone()).unwrap_or_default(),
                issue: issue.map(|i| format!("Z-{}", i.number)).unwrap_or_default(),
                title: issue.map(|i| i.title.clone()).unwrap_or_default(),
                note: e.note.unwrap_or_default(),
                start: e.start,
                end: e.end,
                offsets: [e.offset, e.end_offset.unwrap_or(e.offset)],
                billable: e.billable,
                rate: e.rate_cents.zip(e.currency),
            }
        });
        Ok(sheet::table(rows, chrono::Utc::now(), money))
    }

    /// Questions and their answers, under their issue or in the first file.
    fn requests(&mut self, data: &Data) -> Result<()> {
        for row in data.each::<Request>("request") {
            let (_, request) = row?;
            let (owner, from) = self.owner("issue", request.issue);
            let asked = match request.body {
                RequestBody::Ask { question, .. } => question,
                RequestBody::Handoff { need, .. } => need,
                RequestBody::Takeover { instruction, .. } => instruction,
                _ => request.card.map(|card| card.summary).unwrap_or_default(),
            };
            let to = request.to.map_or_else(String::new, |to| self.person(to));
            let mut entry = format!(
                "**{}**, {} · {} → {to}\n{}",
                word(&request.kind),
                word(&request.state),
                self.person(request.from),
                self.markdown(&from, &asked)
            );
            if let Some(outcome) = request.outcome {
                let text = outcome.text.map(|t| self.markdown(&from, &t));
                entry.extend(text.map(|text| format!("\nAnswer: {text}")));
                entry.extend(outcome.evidence.map(|p| self.evidence(&from, &p)));
            }
            self.list(owner, "Questions", entry.trim_end().replace('\n', "\n  "));
        }
        Ok(())
    }

    /// Contacts with their notes, under their project. All of them are in `customers/`.
    fn contacts(&mut self, data: &Data) -> Result<()> {
        let notes = data.each::<ContactNote>("contact_note");
        let mut notes = notes.collect::<Result<Vec<_>>>()?;
        notes.sort_by_key(|(id, note)| (note.at, *id));
        let mut said: HashMap<Id, Vec<ContactNote>> = HashMap::new();
        for (_, note) in notes {
            if let Some(contact) = note.contact {
                said.entry(contact).or_default().push(note);
            }
        }
        for row in data.each::<Contact>("contact") {
            let (id, contact) = row?;
            // Everybody is in `customers/`. Here are those who belong to a project.
            if contact.project.is_none() {
                continue;
            }
            let (owner, from) = self.owner("project", contact.project);
            let head = [
                Some(contact.name),
                contact.role,
                contact.company,
                contact.website,
                contact.email,
                contact.phone,
                Some(word(&contact.stage)),
                contact.owner.map(|owner| self.person(owner)),
            ];
            let head: Vec<String> = head.into_iter().flatten().map(|v| plain(&v)).collect();
            let mut entry = format!("**{}**", head.join(" · "));
            let next = contact.next.map(|next| format!("issue:{next}"));
            let next = next.and_then(|next| self.to(&from, &next));
            entry.extend(next.map(|next| format!(" · next: {next}")));
            for note in said.get(&id).into_iter().flatten() {
                let with = plain(&note.attendees.join(", "));
                let text = self.markdown(&from, &note.text);
                entry.push_str(&format!(
                    "\n- {} · {} · {} {with}\n  {}",
                    minute(&note.at),
                    word(&note.kind),
                    self.person(note.author),
                    text.replace('\n', "\n  ")
                ));
            }
            self.list(owner, "Contacts", entry.replace('\n', "\n  "));
        }
        Ok(())
    }

    /// Text written in Zack, with its references turned into links between these files.
    fn markdown(&self, from: &str, text: &str) -> String {
        let text = rewrite(text, |inner| {
            let (name, label) = match inner.split_once('|') {
                Some((name, label)) => (name, Some(label)),
                None => (inner, None),
            };
            // Tables escape the separator as `\|`.
            let (found, place) = self.refs.get(name.trim_end_matches('\\').trim())?;
            let label = label.map_or_else(|| found.clone(), plain);
            Some(link(&label, from, place))
        });
        text.trim_end().to_owned()
    }
    fn source(&self, from: &str, of: &impl ToString) -> String {
        let of = of.to_string();
        self.to(from, &of).unwrap_or_else(|| plain(&of))
    }

    /// A proof as a quote: what it says, where that stands, and the words.
    fn evidence(&self, from: &str, proof: &Proof) -> String {
        let source = self.source(from, &proof.source_ref);
        let quote = proof.quote.as_deref();
        let quote = quote.map_or_else(String::new, |q| format!("> \"{}\"\n", plain(q)));
        format!("\n> Evidence: {} ({source})\n{quote}", plain(&proof.note))
    }

    fn issue(&self, data: &Data, id: Id, from: &str, proof: Closing) -> Result<String> {
        let issue: Issue = data.get("issue", id)?;
        let name = |id| self.names.get(&id).cloned();
        let linked = |kind, id| self.to(from, &format!("{kind}:{id}"));
        let labels = issue.labels.into_iter().flatten().filter_map(name);
        let mut labels: Vec<String> = labels.collect();
        labels.sort();
        let mut text = format!("# Z-{} {}\n", issue.number, plain(&issue.title));
        let status = word(&issue.status).replace("In progress", "Working");
        let priority = issue.priority.map(|p| word(&p)).filter(|p| p != "None");
        let private = issue.scope == Some(Scope::Private);
        fields(
            &mut text,
            [
                ("Status", Some(status)),
                ("Priority", priority),
                ("Person", issue.assignee.map(|a| self.person(a))),
                ("Project", issue.project.and_then(|p| linked("project", p))),
                ("Labels", (!labels.is_empty()).then(|| labels.join(", "))),
                ("Due", issue.due_on.map(|d| d.to_string())),
                ("Milestone", issue.milestone.and_then(name)),
                ("Cycle", issue.cycle.and_then(name)),
                ("Parent", issue.parent.and_then(|p| linked("issue", p))),
                ("Private", private.then(|| "only you".into())),
            ],
        );
        if let Some(body) = issue.body.filter(|b| !b.trim().is_empty()) {
            text.push_str(&format!("\n{}\n", self.markdown(from, &body)));
        }
        if let Some(s) = issue.stand {
            text.push_str("\n## Where it stands\n");
            let names = ["Goal", "Done", "Next", "Where", "Open"];
            let said = [s.goal, s.done, s.next, s.r#where, s.open].map(|v| plain(&v));
            let line = |n: usize| (names[n], Some(said[n].clone()).filter(|v| !v.is_empty()));
            fields(&mut text, std::array::from_fn::<_, 5, _>(line));
        }
        if let Some(None) = proof {
            text.push_str("\n## Proof\n\nChanged while this was exported.\n");
        }
        if let Some(Some(p)) = proof {
            let who = p.who.map_or_else(|| word(&p.by), |who| self.person(who));
            let (note, source) = (plain(&p.note), self.source(from, &p.source_ref));
            let quote = plain(&p.quote.or(p.cites).unwrap_or_default());
            text.push_str(&format!(
                "\n## Proof\n\n{who}: {note} ({source})\n> {quote}\n"
            ));
        }
        self.sections(&mut text, id);
        for (n, (_, comment)) in self.comments.get(&id).into_iter().flatten().enumerate() {
            if n == 0 {
                text.push_str("\n## Comments\n");
            }
            let comment: Comment = data.get("comment", *comment)?;
            text.push_str(&format!(
                "\n### {} · {}\n\n{}\n",
                self.person(comment.author),
                minute(&comment.at),
                self.markdown(from, &comment.body)
            ));
            text.extend(comment.evidence.map(|p| self.evidence(from, &p)));
        }
        Ok(text)
    }

    /// The page as it was written, so that its front matter and headings stay what they are.
    fn page(&self, data: &Data, id: Id, from: &str, versions: &[PageVersion]) -> Result<String> {
        let page: Page = data.get("page", id)?;
        let mut text = String::new();
        if !page.markdown.starts_with('#') && !page.markdown.starts_with("---") {
            text = format!("# {}\n\n", plain(&page.title));
        }
        let project = page
            .project
            .and_then(|p| self.to(from, &format!("project:{p}")));
        let foot = [
            project,
            Some(minute(&page.updated_at)),
            Some(self.person(page.author)),
            (page.scope == Scope::Private).then(|| "private".into()),
            page.review.as_ref().map(|r| self.review(r)),
        ];
        let foot: Vec<String> = foot.into_iter().flatten().collect();
        let body = self.markdown(from, &page.markdown);
        text.push_str(&format!("{body}\n\n---\n{}\n", foot.join(" · ")));
        // What the page said before, and what was decided with each text.
        let earlier = |v: &&PageVersion| v.rev != page.rev || v.evidence.is_some();
        for (n, version) in versions.iter().filter(earlier).enumerate() {
            if n == 0 {
                text.push_str("\n## Versions\n");
            }
            let (at, by) = (minute(&version.at), self.person(version.author));
            text.push_str(&format!("\n### {at} · {by} · {}\n", plain(&version.title)));
            if version.rev != page.rev
                && let Some(review) = &version.review
            {
                text.push_str(&format!("\n{}\n", self.review(review)));
            }
            text.extend(version.evidence.as_ref().map(|p| self.evidence(from, p)));
            if version.rev != page.rev {
                text.push_str(&format!("\n{}\n", self.markdown(from, &version.markdown)));
            }
        }
        Ok(text)
    }

    fn review(&self, review: &zack_proto::PageReview) -> String {
        let mut state = match (review.checked_at, review.checked_by) {
            (Some(at), Some(by)) => format!("Last checked {} by {}", minute(&at), self.person(by)),
            _ => "Not checked".to_owned(),
        };
        if review.fixed {
            state.push_str(" · Fixed");
        }
        if review.due {
            state.push_str(" · Due for review");
        }
        state
    }

    fn project(&self, data: &Data, id: Id, from: &str) -> Result<String> {
        let project: Project = data.get("project", id)?;
        let mut text = format!("# {}\n", plain(&project.name));
        if let Some(goal) = &project.goal {
            text.push_str(&format!("\n{}\n", self.markdown(from, goal)));
        }
        fields(
            &mut text,
            [
                ("Lead", project.lead_id.map(|l| self.person(l))),
                ("Start", project.start_date.map(|d| d.to_string())),
                ("Target", project.target_date.map(|d| d.to_string())),
                ("Archived", project.archived.then(|| "yes".into())),
            ],
        );
        self.sections(&mut text, id);
        Ok(text)
    }

    fn facts(&self, data: &Data) -> Result<String> {
        let mut pages: BTreeMap<Id, Vec<Fact>> = BTreeMap::new();
        for row in data.each::<Fact>("fact") {
            let (_, fact) = row?;
            pages.entry(fact.page).or_default().push(fact);
        }
        let from = "memory/facts.md";
        let mut text = "# Facts\n".to_owned();
        for (page, mut facts) in pages {
            let heading = self.to(from, &format!("page:{page}"));
            text.push_str(&format!("\n## {}\n\n", heading.unwrap_or_default()));
            facts.sort_by_key(|fact| (fact.valid_from, fact.id));
            for fact in facts {
                let author = self.person(fact.author);
                let kind = word(&fact.kind);
                let since = fact.valid_from.date_naive();
                text.push_str(&format!("- **{kind}** · {author} · {since}"));
                if fact.superseded_by.is_some() {
                    text.push_str(" · replaced by a newer fact");
                }
                if let Some(until) = fact.valid_until {
                    text.push_str(&format!(" · valid until {}", until.date_naive()));
                }
                for line in self.markdown(from, &fact.text).lines() {
                    text.push_str(&format!("\n  {line}"));
                }
                let reference = fact.source_ref.to_string();
                let source = match (&fact.source, self.refs.get(&reference)) {
                    (Some(label), Some((_, place))) => link(&plain(label), from, place),
                    (Some(label), None) => {
                        let mut name = plain(label);
                        if let zack_proto::Ref::Object { kind, id } = &fact.source_ref
                            && let Some(path) = customers::table_of(data, kind, *id)
                        {
                            name = link(&name, from, path);
                        }
                        format!("{name} ({})", plain(&reference))
                    }
                    (None, _) => self.source(from, &reference),
                };
                text.push_str(&format!("\n  Source: {source}\n"));
                if let Some(quote) = &fact.quote {
                    text.push_str(&format!("  Quote: \"{}\"\n", plain(quote)));
                }
            }
        }
        Ok(text)
    }
}

// ---- Words and links ----

/// The short list at the head of a file.
fn fields<const N: usize>(text: &mut String, fields: [(&str, Option<String>); N]) {
    let lines = fields.into_iter();
    let lines: String = lines
        .filter_map(|(name, value)| Some(format!("- {name}: {}\n", value?)))
        .collect();
    if !lines.is_empty() {
        text.push_str(&format!("\n{lines}"));
    }
}
fn count(n: usize, what: &str) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("{n} {what}{s}")
}
/// A value of the contract as a word to read.
fn word(value: &impl Serialize) -> String {
    let value = serde_json::to_value(value).unwrap_or_default();
    let word = value.as_str().unwrap_or_default().replace('_', " ");
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}
fn minute(time: &Time) -> String {
    time.format("%Y-%m-%d %H:%M").to_string()
}
/// Controls, line separators and marks that turn the reading direction.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200c}' | '\u{200e}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{ffff}')
}
/// One line that cannot open a link or a tag.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | '[' | ']' | '<') {
            out.push('\\');
        }
        out.push(if hidden(c) { ' ' } else { c });
    }
    out.trim().to_owned()
}
/// A relative link. The names in it hold nothing that needs encoding but spaces.
fn link(label: &str, from: &str, to: &str) -> String {
    let mut from: Vec<&str> = from.split('/').collect();
    from.pop();
    let to: Vec<&str> = to.split('/').collect();
    let pairs = from.iter().zip(&to[..to.len() - 1]);
    let shared = pairs.take_while(|(a, b)| a == b).count();
    let up = "../".repeat(from.len() - shared);
    let down = to[shared..].join("/").replace(' ', "%20");
    format!("[{label}]({up}{down})")
}

/// Puts in what `link` returns for every `[[…]]` and `{Z-n}` of the running text: not in code,
/// raw HTML or a link of any kind.
fn rewrite(text: &str, link: impl Fn(&str) -> Option<String>) -> String {
    let parser = Parser::new_ext(text, Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES);
    let definitions = parser.reference_definitions().iter();
    let mut closed: Vec<Range<usize>> = definitions.map(|(_, d)| d.span.clone()).collect();
    for (event, range) in parser.into_offset_iter() {
        if matches!(
            event,
            Event::Code(_)
                | Event::Html(_)
                | Event::InlineHtml(_)
                | Event::Start(
                    Tag::CodeBlock(_) | Tag::HtmlBlock | Tag::Link { .. } | Tag::Image { .. }
                )
        ) {
            closed.push(range);
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for (at, _) in text.match_indices(['[', '{']) {
        let Some((inner, len)) = reference(&text[at..]).filter(|_| at >= done) else {
            continue;
        };
        let before = &text[..at];
        let escaped = (before.len() - before.trim_end_matches('\\').len()) % 2 == 1;
        // A bare address is a link to many readers, though not to the parser.
        let word = before.rsplit(char::is_whitespace).next();
        let inside = closed.iter().any(|c| c.start < at + len && at < c.end);
        if escaped || inside || word.is_some_and(|w| w.contains("://")) {
            continue;
        }
        if let Some(replaced) = link(inner) {
            out.push_str(&text[done..at]);
            out.push_str(&replaced);
            done = at + len;
        }
    }
    out.push_str(&text[done..]);
    out
}
/// The inside of `[[…]]` or `{Z-n}` at the start of `text`, and its whole length.
fn reference(text: &str) -> Option<(&str, usize)> {
    if let Some(body) = text.strip_prefix("[[") {
        let (inner, _) = body.split_once("]]")?;
        return (!inner.contains(['[', '\n'])).then_some((inner, inner.len() + 4));
    }
    let (inner, _) = text.strip_prefix('{')?.split_once('}')?;
    inner.starts_with("Z-").then_some((inner, inner.len() + 2))
}

// ---- File names ----

/// A title as a part of a file name that every system takes: no separators, nothing Windows
/// refuses, no dots, nothing invisible. Letters of any script and emoji stay. Short enough that
/// a number and `.md` still fit into 80 characters and into what file systems count in bytes.
fn clean(title: &str) -> String {
    let mut out = String::new();
    // macOS takes the composed and the decomposed form of a name for the same.
    for c in title.nfc().collect::<String>().to_lowercase().chars() {
        let gap = c.is_whitespace() || hidden(c) || (c.is_ascii() && !c.is_ascii_alphanumeric());
        let c = if gap { '-' } else { c };
        if out.chars().count() == 64 || out.len() + c.len_utf8() > 180 {
            break;
        }
        if c != '-' || !(out.is_empty() || out.ends_with('-')) {
            out.push(c);
        }
    }
    out.trim_end_matches('-').to_owned()
}
/// A path no other file has, even where case does not count, and not one that Windows keeps for
/// a device.
fn unique(used: &mut HashSet<String>, folder: &str, title: &str, end: &str) -> String {
    let mut name = clean(title);
    let port = matches!(name.trim_end_matches(char::is_numeric), "com" | "lpt");
    let device = ["con", "prn", "aux", "nul", "conin", "conout"].contains(&name.as_str());
    if name.is_empty() {
        name = "untitled".into();
    } else if device || port && name.chars().count() == 4 {
        name.push('_');
    }
    let mut path = format!("{folder}{name}{end}");
    let mut n = 1;
    // Upper then lower case folds what lower case alone does not, such as `ß`.
    while !used.insert(path.to_uppercase().to_lowercase()) {
        n += 1;
        path = format!("{folder}{name}-{n}{end}");
    }
    path
}

fn write(root: &Dir, place: &str, text: &str) -> Result<()> {
    let (mut dir, mut name) = (root.clone(), place);
    while let Some((folder, rest)) = name.split_once('/') {
        (dir, name) = (dir.private_child(folder)?, rest);
    }
    let mut file = dir.private_file(name, Access::New)?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .at(place)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_inside_and_work_everywhere() {
        for (title, name) in [
            ("../../x", "x"),
            ("a/b\\c", "a-b-c"),
            ("  Fix: the <printer>?! ", "fix-the-printer"),
            ("Über Maße", "über-maße"),
            ("Cafe\u{301}", "café"),
            ("🚀🚀", "🚀🚀"),
            ("abc \u{202e}txt.exe", "abc-txt-exe"),
            ("שלום עולם", "שלום-עולם"),
            ("...", ""),
            ("\0\n", ""),
        ] {
            assert_eq!(clean(title), name, "{title:?}");
        }
        for title in ["x".repeat(300), "🚀".repeat(300), "ß ".repeat(300)] {
            let name = clean(&title);
            assert!(name.chars().count() <= 64 && name.len() <= 180);
        }
        let mut used = HashSet::new();
        for (title, path) in [
            ("CON", "con_"),
            ("com1", "com1_"),
            ("lpt²", "lpt²_"),
            ("console", "console"),
            ("Straße", "straße"),
            ("strasse", "strasse-2"),
            ("?", "untitled"),
            ("", "untitled-2"),
        ] {
            assert_eq!(unique(&mut used, "", title, ""), path, "{title:?}");
        }
    }

    #[test]
    fn links_change_outside_code_only() {
        let link = |inner: &str| (inner != "gone").then(|| format!("<{inner}>"));
        for (text, expected) in [
            ("see [[a|b]] and {Z-12}.", "see <a|b> and <Z-12>."),
            ("`[[a]]` ``{Z-1} ` `` [[b]]", "`[[a]]` ``{Z-1} ` `` <b>"),
            ("\\[[a]] [[gone]] {x}", "\\[[a]] [[gone]] {x}"),
            (
                "[ext](https://example.com/{Z-2}) <https://example.com/{Z-2}>",
                "[ext](https://example.com/{Z-2}) <https://example.com/{Z-2}>",
            ),
            (
                "https://example.com/{Z-2} ![i]({Z-2}.png) [see [[a]]](x)",
                "https://example.com/{Z-2} ![i]({Z-2}.png) [see [[a]]](x)",
            ),
            (
                "<a href=\"{Z-2}\">{Z-3}</a>\n\n[r]: /u/{Z-2}",
                "<a href=\"{Z-2}\"><Z-3></a>\n\n[r]: /u/{Z-2}",
            ),
            ("| [[a\\|b]] |\n|---|", "| <a\\|b> |\n|---|"),
            ("```\n[[a]]\n```\n[[b]]", "```\n[[a]]\n```\n<b>"),
            ("lone ` [[a]] ü[[", "lone ` <a> ü[["),
        ] {
            assert_eq!(rewrite(text, link), expected, "{text:?}");
        }
    }
}
