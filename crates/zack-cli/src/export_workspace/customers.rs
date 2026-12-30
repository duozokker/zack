//! Customers in an export: tables for a spreadsheet, with the heads that `zack crm import` knows, so
//! that they can come back, and a page about how the team sorts them.
use super::{Book, Data, hidden, plain, read, unreadable, word, write};
use crate::{client::Client, dir::Dir, error::Result};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use zack_proto::{
    Company, Contact, ContactNote, CrmKind, Deal, Field, FieldType, FieldValue, FieldValues, Id,
    List, Pipeline, csv, read_reply,
};

/// A list of notes cuts longer texts. Then the note itself has all of it.
const CUT: usize = 4000;

/// What was said with customers and came from another program. The other notes are in the replica.
pub(super) async fn fetch(client: &Client, data: &mut Data) -> Result<()> {
    let mut known: HashSet<Id> = data
        .each::<ContactNote>("contact_note")
        .map(|row| Ok(row?.0))
        .collect::<Result<_>>()?;
    // Nothing was said with whoever has no last time. A company also tells what its people said.
    let mut asks: Vec<Value> = vec![];
    let mut asked: HashSet<Id> = HashSet::new();
    for row in data.each::<Company>("company") {
        let (id, company) = row?;
        if company.last.is_some() {
            asked.insert(id);
            asks.push(json!({"company": id, "limit": 100}));
        }
    }
    for row in data.each::<Contact>("contact") {
        let (id, contact) = row?;
        let there = contact
            .companies
            .iter()
            .flatten()
            .any(|c| asked.contains(c));
        if contact.last.is_some() && !there {
            asks.push(json!({"contact": id, "limit": 100}));
        }
    }
    for row in data.each::<Deal>("deal") {
        let (id, deal) = row?;
        if deal.last.is_some() {
            asks.push(json!({"deal": id, "limit": 100}));
        }
    }
    for mut input in asks {
        loop {
            let list: List<Value> = read(client, "note.list", &input).await?;
            for item in list.items {
                let note: ContactNote = read_reply(&item).map_err(|_| unreadable())?;
                if !known.insert(note.id) {
                    continue;
                }
                let mut item = item;
                if note.text.chars().count() >= CUT {
                    let whole: List<Value> =
                        read(client, "note.list", &json!({"id": note.id})).await?;
                    item = whole.items.into_iter().next().ok_or_else(unreadable)?;
                }
                data.add(
                    &json!({"kind": "contact_note", "id": note.id, "rev": note.rev, "data": item}),
                )?;
            }
            let Some(cursor) = list.cursor else { break };
            input["cursor"] = cursor.into();
        }
    }
    Ok(())
}

/// A cell of a table. Nothing hidden gets into it, and lines stay lines.
fn cell(text: &str) -> String {
    text.chars()
        .filter(|c| matches!(c, '\n' | '\t') || !hidden(*c))
        .collect()
}
fn money(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let cents = cents.unsigned_abs();
    format!("{sign}{}.{:02}", cents / 100, cents % 100)
}
fn ids(all: &Option<Vec<Id>>) -> String {
    let all: Vec<String> = all.iter().flatten().map(Id::to_string).collect();
    all.join(";")
}
fn say<T: ToString>(value: &Option<T>) -> String {
    value.as_ref().map(T::to_string).unwrap_or_default()
}

type Column<'a, T> = (&'a str, Box<dyn Fn(&T) -> String + 'a>);
/// The columns of one kind with those of its own fields. A column without any value stays out.
fn table<T>(
    rows: &[T],
    columns: Vec<Column<T>>,
    own: &[&Field],
    book: &Book,
    fields: fn(&T) -> &Option<FieldValues>,
) -> String {
    let mut heads: Vec<String> = columns.iter().map(|(head, _)| (*head).to_owned()).collect();
    for field in own {
        // Two fields can have one name, and a name can be the one of a column of every record.
        let twice = heads.iter().any(|h| h.eq_ignore_ascii_case(&field.name));
        heads.push(if twice {
            format!("{} ({})", field.name, field.key)
        } else {
            field.name.clone()
        });
    }
    let line = |row: &T| -> Vec<String> {
        let own = own.iter().map(|field| {
            let value = fields(row).as_ref().and_then(|all| all.get(&field.key));
            value.map(|v| own_value(field, v, book)).unwrap_or_default()
        });
        let known = columns.iter().map(|(_, get)| get(row));
        known.chain(own).map(|text| cell(&text)).collect()
    };
    let lines: Vec<Vec<String>> = rows.iter().map(line).collect();
    let full: Vec<usize> = (0..heads.len())
        .filter(|n| *n == 0 || lines.iter().any(|line| !line[*n].is_empty()))
        .collect();
    let mut text = csv::line(full.iter().map(|n| &*heads[*n]));
    for line in &lines {
        text.push_str(&csv::line(full.iter().map(|n| &*line[*n])));
    }
    text
}
fn own_value(field: &Field, value: &FieldValue, book: &Book) -> String {
    let option = |key: &str| {
        let known = field.options.iter().flatten().find(|o| &*o.key == key);
        known.map_or_else(|| key.to_owned(), |o| o.name.to_string())
    };
    match value {
        FieldValue::Yesno(yes) => if *yes { "Yes" } else { "No" }.into(),
        FieldValue::Number(n) if field.r#type == FieldType::Money => money(*n as i64),
        FieldValue::Number(n) => n.to_string(),
        FieldValue::Text(text) => match field.r#type {
            FieldType::Choice => option(text),
            FieldType::Person => text
                .parse()
                .map_or_else(|_| text.to_string(), |id| book.person(id)),
            _ => text.to_string(),
        },
        FieldValue::Many(all) => all
            .iter()
            .map(|key| option(key))
            .collect::<Vec<_>>()
            .join(";"),
    }
}

/// Where to look up a fact's source by its Record ID, if this export contains it.
pub(super) fn table_of(data: &Data, kind: &str, id: Id) -> Option<&'static str> {
    if !data.kinds.get(kind)?.rows.contains_key(&id) {
        return None;
    }
    match kind {
        "contact" => Some("customers/contacts.csv"),
        "company" => Some("customers/companies.csv"),
        "deal" => Some("customers/deals.csv"),
        "contact_note" => Some("customers/activities.csv"),
        _ => None,
    }
}

/// Writes `customers/` and says what is in it. Nothing if there is nobody.
pub(super) fn folder(book: &Book, data: &Data, root: &Dir) -> Result<Option<String>> {
    let companies: Vec<Company> = data
        .each("company")
        .map(|r| Ok(r?.1))
        .collect::<Result<_>>()?;
    let contacts: Vec<Contact> = data
        .each("contact")
        .map(|r| Ok(r?.1))
        .collect::<Result<_>>()?;
    let deals: Vec<Deal> = data.each("deal").map(|r| Ok(r?.1)).collect::<Result<_>>()?;
    let mut notes: Vec<ContactNote> = data
        .each("contact_note")
        .map(|r| Ok(r?.1))
        .collect::<Result<_>>()?;
    let fields: Vec<Field> = data
        .each("crm_field")
        .map(|r| Ok(r?.1))
        .collect::<Result<_>>()?;
    let pipelines: Vec<Pipeline> = data
        .each("crm_pipeline")
        .map(|r| Ok(r?.1))
        .collect::<Result<_>>()?;
    if companies.is_empty() && contacts.is_empty() && deals.is_empty() {
        return Ok(None);
    }
    notes.sort_by_key(|n| (n.at, n.id));
    let own = |of: CrmKind| -> Vec<&Field> {
        let mut own: Vec<&Field> = fields.iter().filter(|f| f.of == of).collect();
        own.sort_by(|a, b| a.position.total_cmp(&b.position).then(a.key.cmp(&b.key)));
        own
    };
    let person = |id: &Option<Id>| id.map(|id| book.person(id)).unwrap_or_default();
    let labels = |all: &Option<Vec<Id>>| {
        let all: Vec<&str> = all
            .iter()
            .flatten()
            .filter_map(|l| book.names.get(l))
            .map(String::as_str)
            .collect();
        all.join(";")
    };
    let firms: HashMap<Id, &str> = companies.iter().map(|c| (c.id, &*c.name)).collect();
    let people: HashMap<Id, &str> = contacts.iter().map(|c| (c.id, &*c.name)).collect();
    let sales: HashMap<Id, &str> = deals.iter().map(|d| (d.id, &*d.name)).collect();
    let named = |of: &HashMap<Id, &str>, all: &Option<Vec<Id>>| {
        let all: Vec<&str> = all
            .iter()
            .flatten()
            .filter_map(|id| of.get(id).copied())
            .collect();
        all.join(";")
    };
    let first = |of: &HashMap<Id, &str>, all: &Option<Vec<Id>>| {
        all.iter()
            .flatten()
            .next()
            .and_then(|id| of.get(id))
            .map(|n| (*n).to_owned())
    };
    let list =
        |all: &Option<Vec<String>>| all.iter().flatten().cloned().collect::<Vec<_>>().join(";");

    let columns: Vec<Column<Company>> = vec![
        ("Record ID", Box::new(|c| c.id.to_string())),
        ("Company name", Box::new(|c| c.name.clone())),
        ("Company Domain Name", Box::new(|c| say(&c.domain))),
        ("Additional domains", Box::new(|c| list(&c.domains))),
        ("Phone Number", Box::new(|c| say(&c.phone))),
        ("Website URL", Box::new(|c| say(&c.website))),
        ("Street Address", Box::new(|c| say(&c.address))),
        ("Postal Code", Box::new(|c| say(&c.zip))),
        ("City", Box::new(|c| say(&c.city))),
        ("Country/Region", Box::new(|c| say(&c.country))),
        ("Description", Box::new(|c| say(&c.about))),
        ("Company owner", Box::new(|c| person(&c.owner))),
        ("Labels", Box::new(|c| labels(&c.labels))),
        ("Create Date", Box::new(|c| c.created.to_rfc3339())),
    ];
    write(
        root,
        "customers/companies.csv",
        &table(&companies, columns, &own(CrmKind::Company), book, |c| {
            &c.fields
        }),
    )?;

    let columns: Vec<Column<Contact>> = vec![
        ("Record ID", Box::new(|c| c.id.to_string())),
        ("Full name", Box::new(|c| c.name.clone())),
        ("Email", Box::new(|c| say(&c.email))),
        ("Additional email addresses", Box::new(|c| list(&c.emails))),
        ("Phone Number", Box::new(|c| say(&c.phone))),
        ("Mobile Phone Number", Box::new(|c| say(&c.mobile))),
        ("Job Title", Box::new(|c| say(&c.role))),
        (
            "Company name",
            Box::new(|c| {
                first(&firms, &c.companies)
                    .or(c.company.clone())
                    .unwrap_or_default()
            }),
        ),
        ("Associated Company IDs", Box::new(|c| ids(&c.companies))),
        ("Website URL", Box::new(|c| say(&c.website))),
        ("LinkedIn URL", Box::new(|c| say(&c.linkedin))),
        ("Street Address", Box::new(|c| say(&c.address))),
        ("Postal Code", Box::new(|c| say(&c.zip))),
        ("City", Box::new(|c| say(&c.city))),
        ("Country/Region", Box::new(|c| say(&c.country))),
        ("Contact owner", Box::new(|c| person(&c.owner))),
        (
            "Unsubscribed from all email",
            Box::new(|c| {
                if c.no_mail == Some(true) {
                    "Yes".into()
                } else {
                    String::new()
                }
            }),
        ),
        ("Labels", Box::new(|c| labels(&c.labels))),
        (
            "Create Date",
            Box::new(|c| c.created.map(|t| t.to_rfc3339()).unwrap_or_default()),
        ),
    ];
    write(
        root,
        "customers/contacts.csv",
        &table(&contacts, columns, &own(CrmKind::Contact), book, |c| {
            &c.fields
        }),
    )?;

    let stages: HashMap<Id, (&str, &str)> = pipelines
        .iter()
        .flat_map(|p| p.stages.iter().map(move |s| (s.id, (&*p.name, &*s.name))))
        .collect();
    let columns: Vec<Column<Deal>> = vec![
        ("Record ID", Box::new(|d| d.id.to_string())),
        ("Deal Name", Box::new(|d| d.name.clone())),
        (
            "Amount",
            Box::new(|d| d.cents.map(money).unwrap_or_default()),
        ),
        (
            "Currency",
            Box::new(|d| {
                if d.cents.is_some() {
                    d.currency.clone()
                } else {
                    String::new()
                }
            }),
        ),
        (
            "Pipeline",
            Box::new(|d| stages.get(&d.stage).map_or("", |s| s.0).into()),
        ),
        (
            "Deal Stage",
            Box::new(|d| stages.get(&d.stage).map_or("", |s| s.1).into()),
        ),
        (
            "Close Date",
            Box::new(|d| {
                d.closed
                    .map(|t| t.to_rfc3339())
                    .or(d.close_on.map(|d| d.to_string()))
                    .unwrap_or_default()
            }),
        ),
        ("Deal owner", Box::new(|d| person(&d.owner))),
        (
            "Associated Company",
            Box::new(|d| named(&firms, &d.companies)),
        ),
        ("Associated Company IDs", Box::new(|d| ids(&d.companies))),
        ("Contacts", Box::new(|d| named(&people, &d.contacts))),
        ("Associated Contact IDs", Box::new(|d| ids(&d.contacts))),
        ("Next step", Box::new(|d| say(&d.next))),
        ("Deal Description", Box::new(|d| say(&d.about))),
        ("Closed Lost Reason", Box::new(|d| say(&d.reason))),
        ("Labels", Box::new(|d| labels(&d.labels))),
        ("Create Date", Box::new(|d| d.created.to_rfc3339())),
    ];
    write(
        root,
        "customers/deals.csv",
        &table(&deals, columns, &own(CrmKind::Deal), book, |d| &d.fields),
    )?;

    let about = |n: &ContactNote| n.about.clone().unwrap_or_default();
    let columns: Vec<Column<ContactNote>> = vec![
        ("Record ID", Box::new(|n| n.id.to_string())),
        ("Activity type", Box::new(|n| word(&n.kind))),
        ("Activity date", Box::new(|n| n.at.to_rfc3339())),
        ("Activity assigned to", Box::new(|n| book.person(n.author))),
        (
            "Contacts",
            Box::new(|n| named(&people, &about(n).contacts.or(n.contact.map(|c| vec![c])))),
        ),
        (
            "Companies",
            Box::new(|n| named(&firms, &about(n).companies)),
        ),
        ("Deals", Box::new(|n| named(&sales, &about(n).deals))),
        ("Title", Box::new(|n| say(&n.title))),
        ("Note body", Box::new(|n| n.text.clone())),
        ("Outcome", Box::new(|n| say(&n.outcome))),
        (
            "Direction",
            Box::new(|n| n.direction.map(|d| word(&d)).unwrap_or_default()),
        ),
        ("Minutes", Box::new(|n| say(&n.minutes))),
        ("From", Box::new(|n| say(&n.from))),
        ("To", Box::new(|n| list(&n.to))),
        ("Attendees", Box::new(|n| n.attendees.join(";"))),
        (
            "Associated Contact IDs",
            Box::new(|n| ids(&about(n).contacts.or(n.contact.map(|c| vec![c])))),
        ),
        (
            "Associated Company IDs",
            Box::new(|n| ids(&about(n).companies)),
        ),
        ("Associated Deal IDs", Box::new(|n| ids(&about(n).deals))),
    ];
    write(
        root,
        "customers/activities.csv",
        &table(&notes, columns, &[], book, |_| &None),
    )?;
    write(root, "customers/README.md", &setup(&fields, &pipelines))?;
    let counts = [
        (companies.len(), "company", "companies"),
        (contacts.len(), "contact", "contacts"),
        (deals.len(), "deal", "deals"),
        (notes.len(), "activity", "activities"),
    ];
    let counts = counts.iter().filter(|(n, ..)| *n > 0);
    let counts: Vec<String> = counts
        .map(|(n, one, many)| format!("{n} {}", if *n == 1 { one } else { many }))
        .collect();
    Ok(Some(counts.join(", ")))
}

/// Pipelines and own fields, for somebody who sets this up elsewhere.
fn setup(fields: &[Field], pipelines: &[Pipeline]) -> String {
    let mut text = String::from(
        "# Customers\n\nThe tables open in any spreadsheet. `zack crm import` takes them back into a Zack.\n",
    );
    let gone = |archived: bool| if archived { " · archived" } else { "" };
    for pipeline in pipelines {
        text.push_str(&format!(
            "\n## Pipeline {}{}\n\n",
            plain(&pipeline.name),
            gone(pipeline.archived)
        ));
        for (n, stage) in pipeline.stages.iter().enumerate() {
            text.push_str(&format!(
                "{}. {} · {}\n",
                n + 1,
                plain(&stage.name),
                word(&stage.kind)
            ));
        }
    }
    let of = |kind: CrmKind| word(&kind);
    if !fields.is_empty() {
        text.push_str("\n## Own fields\n\n");
        for field in fields {
            text.push_str(&format!(
                "- {} · {} · {} · `{}`{}",
                of(field.of),
                plain(&field.name),
                word(&field.r#type),
                field.key,
                gone(field.archived)
            ));
            let options: Vec<String> = field
                .options
                .iter()
                .flatten()
                .map(|o| plain(&o.name))
                .collect();
            if !options.is_empty() {
                text.push_str(&format!(": {}", options.join(", ")));
            }
            text.push('\n');
        }
    }
    text.push_str("\nThe same with everything else is in `data/`, as the server sends it. What was changed in the past is not in it.\n");
    text
}
