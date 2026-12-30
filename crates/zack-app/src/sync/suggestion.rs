//! A change that somebody suggests to this person, as a card in the Inbox: what, why, and every value
//! before and after. `zack_proto::card` puts it into words and decides what the card may offer.
use super::*;
use crate::model::Suggested;
use zack_proto::card::{self, Base, Named, drawn};

type Rows<'a> = BTreeMap<&'a str, Vec<&'a Row>>;

/// None if there is nothing left to decide, or if somebody else decides.
pub(super) fn card(
    r: &Row,
    by: &Rows,
    me: Option<Id>,
    person: impl Fn(&Value) -> String,
) -> Option<Ask> {
    let d = &r.data;
    let due = d["expires_at"]
        .as_str()
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok());
    if d["state"] != "pending"
        || due.is_some_and(|t| t <= Utc::now())
        || d["reviewer"] != json!(me?)
    {
        return None;
    }
    let (op, input) = (d["op"].as_str()?, &d["input"]);
    let (kind, fields) = match op {
        "issue.create" => ("issue", &input["fields"]),
        "issue.update" => ("issue", &input["patch"]),
        "issue.transition" => ("issue", input),
        "project.save" => ("project", input),
        "label.save" => ("label", input),
        _ => ("page", input),
    };
    // A draft and a first version replace nothing.
    let fresh = matches!(input["expected"].as_str(), None | Some("0"));
    let now = by
        .get(kind)
        .into_iter()
        .flatten()
        .find(|x| input["id"] == x.id.as_str());
    let old = now.filter(|_| !fresh).map(|x| &x.data);
    let title = |v: &Value| {
        v["title"]
            .as_str()
            .or(v["name"].as_str())
            .map(drawn)
            .unwrap_or_default()
    };
    let (new, was) = (title(fields), old.map(title).unwrap_or_default());
    let q = match op {
        "issue.create" => t!("suggestion.create_the_issue", new = new),
        "issue.transition" if old.is_none() => t!("suggestion.cancel_an_issue").into(),
        "issue.update" if old.is_none() => t!("suggestion.change_an_issue").into(),
        "issue.transition" if input["status"] == "canceled" => t!("suggestion.cancel", was = was),
        "issue.update" | "issue.transition" => t!("suggestion.change", was = was),
        "project.save" => t!("suggestion.save_the_project", new = new),
        "label.save" => t!("suggestion.save_the_label", new = new),
        _ if fresh => t!("suggestion.publish_the_page", new = new),
        _ => t!(
            "suggestion.change_the_page",
            page = if was.is_empty() { new } else { was }
        ),
    };

    let base = match now {
        _ if fresh => Base::Same,
        None => Base::Unseen,
        Some(x) if input["expected"] != x.rev.as_str() => Base::Moved,
        Some(_) => Base::Same,
    };
    let mut card = card::suggestion(op, input, old, base, &names(by));
    for (field, part) in [
        (t!("suggestion.reason"), "note"),
        (t!("wiki.quote"), "quote"),
    ] {
        card.note(field, d["evidence"][part].as_str().unwrap_or_default());
    }
    let page = format!("/approve/{}", r.id);
    let suggested = Suggested::new(card, page);
    let number = now
        .filter(|_| kind == "issue")
        .and_then(|x| x.data["number"].as_u64());
    Some(Ask {
        files: vec![],
        id: r.id.clone(),
        issue: number.map(|n| format!("Z-{n}")).unwrap_or_default(),
        kind: AskKind::Proposal,
        from: person(&d["author"]),
        to: person(&d["reviewer"]),
        asked: person(&d["reviewer"]),
        at: String::new(),
        q,
        cx: String::new(),
        key: String::new(),
        collection: String::new(),
        opts: suggested.options(),
        suggested: Some(suggested),
        keys: vec![],
        facts: vec![],
        pick: Default::default(),
        minutes: None,
        remote: Some(Remote {
            id: r.id.clone(),
            rev: r.rev.clone(),
        }),
        target: None,
    })
}
/// Everything an id in a suggestion can mean, with what tells two of one name apart.
fn names(by: &Rows) -> Vec<Named> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let of = |kind: &'static str| by.get(kind).into_iter().flatten().map(move |r| (kind, *r));
    let slug = |id: &Value| {
        let project = of("project").find(|(_, p)| *id == p.id.as_str());
        project.map_or_else(String::new, |(_, p)| text(&p.data["slug"]))
    };
    ["actor", "project", "label", "milestone", "cycle", "issue"]
        .into_iter()
        .flat_map(of)
        .map(|(kind, r)| {
            let d = &r.data;
            let (name, handle) = match kind {
                "actor" => (text(&d["name"]), text(&d["handle"])),
                "project" => (text(&d["name"]), text(&d["slug"])),
                "milestone" | "cycle" => (text(&d["name"]), slug(&d["project"])),
                "issue" => (
                    format!(
                        "{} {}",
                        card::issue_key(d).unwrap_or_default(),
                        text(&d["title"])
                    ),
                    String::new(),
                ),
                _ => (text(&d["name"]), String::new()),
            };
            Named {
                kind: kind.into(),
                id: r.id.clone(),
                name,
                handle,
            }
        })
        .collect()
}
/// What a person calls the object behind an id, if they can see it.
pub(super) fn named(by: &Rows, id: &str) -> Option<String> {
    let kinds = [
        "actor",
        "project",
        "label",
        "milestone",
        "cycle",
        "issue",
        "page",
    ];
    let row = kinds
        .iter()
        .filter_map(|k| by.get(k))
        .flatten()
        .find(|r| r.id == id)?;
    let d = &row.data;
    let name = d["name"].as_str().or(d["title"].as_str())?;
    Some(match card::issue_key(d) {
        Some(key) => format!("{key} {name}"),
        None => name.into(),
    })
}

/// What stands behind a finished or canceled issue. The source is named as a person knows it.
pub(super) fn proof(rows: &[Arc<Row>], v: &Value) -> Option<Proof> {
    let mut by: Rows = BTreeMap::new();
    for r in rows {
        by.entry(r.kind.as_str()).or_default().push(r);
    }
    let cited = v["source_ref"].as_str()?;
    let find = |kind: &str, f: &dyn Fn(&Row) -> bool| {
        by.get(kind).into_iter().flatten().copied().find(|r| f(r))
    };
    let (kind, key) = cited.split_once(':').unwrap_or(("issue", cited));
    let source = match kind {
        "pr_link" => {
            find(kind, &|r| r.id == key).map(|r| t!("github.pull", number = r.data["number"]))
        }
        "comment" => find(kind, &|r| r.id == key).map(|r| {
            let d = &r.data;
            let on = d["issue"].as_str().and_then(|i| named(&by, i));
            let who = d["author"].as_str().and_then(|a| named(&by, a));
            let who = who.unwrap_or_else(|| t!("suggestion.somebody").into());
            let on = on.map(|i| t!("suggestion.on", i = i)).unwrap_or_default();
            t!("suggestion.comment_by", who = who, on = on)
        }),
        "wiki" => find("page", &|r| r.data["slug"] == key).and_then(|r| named(&by, &r.id)),
        "issue" => find(kind, &|r| {
            let n = zack_proto::Ref::typed_issue(key).map(u64::from);
            r.id == key
                || (n.is_some() && r.data["number"].as_u64() == n)
                || r.data["aliases"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|k| k == key)
        })
        .and_then(|r| named(&by, &r.id)),
        _ => named(&by, key),
    };
    let note = v["note"].as_str().unwrap_or_default();
    Some(Proof {
        note: if matches!(kind, "pr_link" | "connector") {
            zack_i18n::github::proof(note).into_owned()
        } else {
            note.into()
        },
        quote: v["quote"].as_str().unwrap_or_default().into(),
        by: {
            let who = v["who"].as_str().and_then(|id| named(&by, id));
            let cites = v["cites"]
                .as_str()
                .map(|c| t!("suggestion.citing", c = zack_i18n::cited(&drawn(c))));
            match (v["by"].as_str(), who) {
                (Some("pull_request"), _) => t!("suggestion.the_pull_request_was_merged").into(),
                (_, Some(who)) => who + &cites.unwrap_or_default(),
                (Some("person"), None) => t!("suggestion.a_person").into(),
                _ => t!("suggestion.an_agent").into(),
            }
        },
        source: source.unwrap_or_else(|| cited.into()),
    })
}
