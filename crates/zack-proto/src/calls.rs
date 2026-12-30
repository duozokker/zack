//! A key that Zack uses itself: its host, where it goes in a request, and what a
//! release of it means in words.
use crate::{KeyName, types::ErrorCode};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE_NO_PAD},
};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use std::{collections::BTreeMap, fmt, str::FromStr};
use zeroize::Zeroizing;

/// An exact, public looking DNS name. No address, port, wildcard or trailing dot.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Host(String);
impl Host {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl FromStr for Host {
    type Err = ErrorCode;
    fn from_str(s: &str) -> Result<Self, ErrorCode> {
        let labels: Vec<&str> = s.split('.').collect();
        let label = |l: &&str| {
            (1..=63).contains(&l.len())
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        // Every spelling of an IPv4 address ends in a label that starts with a digit.
        let named = labels
            .last()
            .is_some_and(|l| l.starts_with(|c: char| c.is_ascii_lowercase()));
        if s.len() > 253 || labels.len() < 2 || !named || !labels.iter().all(label) {
            return Err(ErrorCode::InvalidInput);
        }
        Ok(Self(s.into()))
    }
}
impl fmt::Display for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Where the key goes in a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Bearer,
    /// The key is the user name, with an empty password.
    BasicUser,
    /// The key is the password of this user name.
    BasicPassword(String),
    /// The value of this header, in lower case.
    Header(String),
}
impl FromStr for Place {
    type Err = ErrorCode;
    fn from_str(s: &str) -> Result<Self, ErrorCode> {
        match s.split_once(':') {
            None if s == "bearer" => return Ok(Self::Bearer),
            None if s == "basic_user" => return Ok(Self::BasicUser),
            Some(("basic_password", user))
                if (1..=128).contains(&user.len())
                    && user.bytes().all(|b| b.is_ascii_graphic() && b != b':') =>
            {
                return Ok(Self::BasicPassword(user.into()));
            }
            Some(("header", name)) => {
                let name = name.to_ascii_lowercase();
                if name == "authorization" || caller_may_set(&name) {
                    return Ok(Self::Header(name));
                }
            }
            _ => {}
        }
        Err(ErrorCode::InvalidInput)
    }
}
impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bearer => f.write_str("bearer"),
            Self::BasicUser => f.write_str("basic_user"),
            Self::BasicPassword(user) => write!(f, "basic_password:{user}"),
            Self::Header(name) => write!(f, "header:{name}"),
        }
    }
}

macro_rules! text_wire {
    ($ty:ident, $pattern:literal) => {
        impl Serialize for $ty {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.collect_str(self)
            }
        }
        impl<'de> Deserialize<'de> for $ty {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                String::deserialize(d)?.parse().map_err(D::Error::custom)
            }
        }
        impl JsonSchema for $ty {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                stringify!($ty).into()
            }
            fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
                schemars::json_schema!({"type":"string","pattern":$pattern})
            }
        }
    };
}
text_wire!(Host, "^([a-z0-9-]+\\.)+[a-z][a-z0-9-]*$");
text_wire!(
    Place,
    "^(bearer|basic_user|basic_password:[!-9;-~]+|header:[A-Za-z0-9!#$%&'*+.^_`|~-]+)$"
);

/// The one host a key is for. Part of the key version and of its encryption binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyUse {
    pub host: Host,
    pub place: Place,
}
/// Shorter values cannot be taken out of an answer without damaging it.
const SHORTEST: usize = 8;
/// No service takes much longer headers, and every form of the key is held for the search.
const LONGEST: usize = 4096;
impl KeyUse {
    /// Whether this value fits into its place and can be found again in an answer.
    pub fn accepts(&self, value: &str) -> bool {
        let fits = match self.place {
            Place::BasicUser => !value.contains(':') && !value.chars().any(char::is_control),
            Place::BasicPassword(_) => !value.chars().any(char::is_control),
            Place::Bearer => value.bytes().all(|b| b.is_ascii_graphic()),
            Place::Header(_) => {
                value.bytes().all(|b| (b' '..=b'~').contains(&b)) && value.trim() == value
            }
        };
        fits && (SHORTEST..=LONGEST).contains(&value.len())
    }
    /// The header Zack adds, and its value.
    pub fn header(&self, value: &str) -> (&str, Zeroizing<String>) {
        let basic = |user: &str, password: &str| {
            let pair = Zeroizing::new(format!("{user}:{password}"));
            let text = Zeroizing::new(STANDARD.encode(pair.as_bytes()));
            Zeroizing::new(format!("Basic {}", *text))
        };
        match &self.place {
            Place::Bearer => ("authorization", Zeroizing::new(format!("Bearer {value}"))),
            Place::BasicUser => ("authorization", basic(value, "")),
            Place::BasicPassword(user) => ("authorization", basic(user, value)),
            Place::Header(name) => (name.as_str(), Zeroizing::new(value.to_owned())),
        }
    }
    /// Every form in which a service may repeat the key. The scrubber finds each in any case.
    pub fn forms(&self, value: &str) -> Vec<Zeroizing<Vec<u8>>> {
        let mut plain = vec![Zeroizing::new(value.to_owned())];
        // `Token abc` or `id=1, key="abc"`: a service would repeat one part alone.
        if let Place::Header(_) = self.place {
            let parts = value.split([' ', ',', ';', ':', '=', '"']);
            let parts = parts.filter(|part| part.len() >= SHORTEST);
            plain.extend(parts.map(|part| Zeroizing::new(part.to_owned())));
        }
        let (_, sent) = self.header(value);
        if let Some(pair) = sent.strip_prefix("Basic ") {
            let both = [pair, pair.trim_end_matches('=')];
            plain.extend(both.map(|text| Zeroizing::new(text.to_owned())));
        }
        // The other alphabet of Base64.
        for n in 0..plain.len() {
            let text = plain[n].replace('+', "-").replace('/', "_");
            plain.push(Zeroizing::new(text));
        }
        let mut forms: Vec<Zeroizing<Vec<u8>>> = Vec::new();
        for text in &plain {
            let mut add = |form: String| forms.push(Zeroizing::new(form.into_bytes()));
            add(text.to_string());
            for keep in ["-._~", "-._~!*'()", "-._*", "", "-._~!*'();/?:@&=+$,#"] {
                let form = escaped(text, |c| {
                    let mut room = [0; 4];
                    let bytes = c.encode_utf8(&mut room).bytes();
                    (!keep.contains(c)).then(|| bytes.map(|b| format!("%{b:02x}")).collect())
                });
                // A form post writes a space as a plus sign.
                add(form.replace("%20", "+"));
                add(form.to_string());
            }
            let unicode = |c: char| format!("\\u{:04x}", u32::from(c));
            // JSON: the plain way, and the signs that common writers put as a number.
            for signs in ["", "<>&", "<>&'", "<>&'=", "<>&'+`\""] {
                let form = escaped(text, |c| match c {
                    _ if signs.contains(c) => Some(unicode(c)),
                    '"' | '\\' => Some(format!("\\{c}")),
                    _ => None,
                });
                add(form.replace('/', "\\/"));
                add(form.to_string());
            }
            // Some write every sign as a number, or all but the harmless ones.
            for keep in ["", "-._~"] {
                let mut numbers = |how: &dyn Fn(char) -> String| {
                    let form = escaped(text, |c| (!keep.contains(c)).then(|| how(c)));
                    add(form.to_string());
                };
                numbers(&unicode);
                numbers(&|c| format!("&#{};", u32::from(c)));
                numbers(&|c| format!("&#x{:x};", u32::from(c)));
            }
            // Pages write quotes and slashes in several ways.
            for own in [
                &[][..],
                &[('"', "&quot;")],
                &[('"', "&quot;"), ('\'', "&#39;")],
                &[('"', "&quot;"), ('\'', "&#039;")],
                &[('"', "&quot;"), ('\'', "&#x27;")],
                &[('"', "&quot;"), ('\'', "&apos;")],
                &[('"', "&quot;"), ('\'', "&#x27;"), ('/', "&#x2f;")],
                &[('"', "&#34;"), ('\'', "&#39;"), ('+', "&#43;")],
                &[
                    ('"', "&quot;"),
                    ('\'', "&#39;"),
                    ('/', "&#x2f;"),
                    ('=', "&#x3d;"),
                    ('`', "&#x60;"),
                ],
            ] {
                let named = [('&', "&amp;"), ('<', "&lt;"), ('>', "&gt;")];
                let form = escaped(text, |c| {
                    let mut all = named.iter().chain(own);
                    all.find(|(sign, _)| *sign == c)
                        .map(|(_, name)| (*name).to_owned())
                });
                add(form.to_string());
            }
            // Base64 of any text around the key. The characters at both ends also
            // depend on their neighbours, so they stay.
            for before in 0..3 {
                let mut padded = Zeroizing::new(vec![0; before]);
                padded.extend_from_slice(text.as_bytes());
                for engine in [STANDARD_NO_PAD, URL_SAFE_NO_PAD] {
                    let text = Zeroizing::new(engine.encode(&padded));
                    add(text[(8 * before).div_ceil(6)..8 * padded.len() / 6].to_owned());
                }
            }
        }
        forms.sort_by(|a, b| a.as_slice().cmp(b.as_slice()));
        forms.dedup();
        forms
    }
}
/// Replaces signs, and leaves letters and digits alone.
fn escaped(text: &str, how: impl Fn(char) -> Option<String>) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(text.len() * 8));
    for c in text.chars() {
        match how(c).filter(|_| !c.is_ascii_alphanumeric()) {
            Some(form) => out.push_str(&form),
            None => out.push(c),
        }
    }
    out
}

/// Both transports answer it beside the operations.
pub const KEY_CALL: &str = "key.call";
/// One request to the host of the key. Zack adds the key. `url` is a path there, `body_base64` is for bytes. In a shell: `zack keys call collection/NAME GET /path`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyCallInput {
    pub r#ref: KeyName,
    #[schemars(regex(pattern = "^(GET|HEAD|POST|PUT|PATCH|DELETE|OPTIONS)$"))]
    pub method: String,
    #[schemars(length(min = 1, max = 8192))]
    pub url: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub body_base64: Option<String>,
}
/// The answer of the service as one value. The key is taken out of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyCallOutput {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub body_base64: Option<String>,
}
impl KeyCallOutput {
    /// A larger body does not fit into one value.
    pub const LARGEST: usize = 1024 * 1024;
    pub fn new(status: u16, headers: Vec<(String, String)>, body: Vec<u8>) -> Self {
        let (body, body_base64) = match String::from_utf8(body) {
            Ok(text) => (Some(text), None),
            Err(error) => (None, Some(STANDARD.encode(error.as_bytes()))),
        };
        Self {
            status,
            headers,
            body,
            body_base64,
        }
    }
}

/// Request headers a caller of `key.call` may choose. The others say who is asking,
/// where the message ends or which part of the answer comes back.
pub fn caller_may_set(name: &str) -> bool {
    const REFUSED: &[&str] = &[
        "accept-encoding",
        "authorization",
        "connection",
        "content-encoding",
        "content-length",
        "cookie",
        "expect",
        "forwarded",
        "host",
        "http2-settings",
        "if-range",
        "keep-alive",
        "range",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
        "via",
        "x-real-ip",
    ];
    let name = name.to_ascii_lowercase();
    !name.is_empty()
        && name.len() <= 100
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
        && !REFUSED.contains(&name.as_str())
        && !["proxy-", "x-forwarded-", "x-zack-"]
            .iter()
            .any(|p| name.starts_with(p))
}

/// What approving means for one key, the same words on every card. The host is there when Zack makes
/// the calls.
pub fn release_says(who: &str, host: Option<&Host>) -> String {
    match host {
        Some(host) => format!("{who} can call {host} without seeing the key."),
        None => format!("{who} receives the key."),
    }
}

/// The desktop uses this to recognize servers from before 1.0.0.
pub const DEC_2026: &str = "2026-12";
/// The header with which a client names the additions it knows, and a server the ones it has.
pub const KNOWS: &str = "x-zack-knows";
/// The header with which a server says beside a page of the replica in which time zone it counts the
/// days of whoever asks: the one in their profile, like `Europe/Berlin`. A window reads "today" in a
/// view the same way.
pub const ZONE: &str = "x-zack-zone";
/// Companies, deals and customer notes.
pub const CRM: &str = "crm";
/// Page checks and fact citations.
pub const PAGE_REVIEW: &str = "page-review";
/// The newest addition, for the CLI's update hint.
pub const NEWEST: &str = PAGE_REVIEW;
/// Where fields are left out: how the operations begin that answer with them, or `row.` and a kind
/// of record. A field is its name, or `parent.name` where the name alone means something else too. The
/// parent of what a suggestion holds in `input` is its operation, as in `project.save.color`.
type Fields = (&'static [&'static str], &'static [&'static str]);
/// Fields that came after the first release, by the version that brought them. Older clients refuse
/// a field they do not know. `old_clients.rs` turns red for a new field that is not here.
const ADDITIONS: &[(&str, &[Fields])] = &[
    (
        "key-call",
        &[
            // The outcome of a request carries its keys.
            (
                &["key.", "request.", "row.key_collection", "row.request"],
                &[
                    "use", "show", "calls", "says", "waiting", "late_at", "notice", "several",
                ],
            ),
            (
                &["directory", "session.", "row.actor", "row.agent_session"],
                &["client", "receipts", "undecided", "since"],
            ),
            (
                &["issue.", "row.issue"],
                &["archived", "blocked", "ready", "proof"],
            ),
            (
                &["page.save", "proposal.", "row.proposal"],
                &["patch.archived", "page.save.archived"],
            ),
            (&["view.", "row.saved_view"], &["filter.ready"]),
            (&["inbox."], &["items.waiting"]),
            (&["prime"], &["lines"]),
            (&["search"], &["hint", "found_by"]),
        ],
    ),
    (
        DEC_2026,
        &[
            (
                &["directory", "session.", "row.actor", "row.agent_session"],
                &["admin", "t3", "halted"],
            ),
            (&["prime"], &["rules"]),
            (
                &["project.", "row.project"],
                &["color", "sources", "milestones.archived", "cycles.archived"],
            ),
            (
                &["milestone.", "cycle.", "row.milestone", "row.cycle"],
                &["archived"],
            ),
            (
                &["view.", "row.saved_view"],
                &[
                    "icon",
                    "display",
                    "archived",
                    "projects",
                    "assignees",
                    "due",
                ],
            ),
            (
                &[
                    "issue.",
                    "page.save",
                    "proposal.",
                    "row.issue",
                    "row.proposal",
                ],
                &["position", "project.save.color"],
            ),
            (&["issue.get"], &["files"]),
            (
                &["issue.get"],
                &["prs.issue", "prs.draft", "prs.checks", "prs.review"],
            ),
            (&["row.pr_link"], &["issue", "draft", "checks", "review"]),
            (
                &["key.", "request.", "row.key_collection", "row.request"],
                &[
                    "two_yeses",
                    "yeses",
                    "ending",
                    "files",
                    "body.detail",
                    "body.open",
                    "body.call",
                    "body.mention",
                    "body.at_least",
                    "body.at_most",
                ],
            ),
        ],
    ),
    (
        "contact-details",
        &[(&["contact.", "row.contact"], &["role", "website"])],
    ),
    (
        CRM,
        &[
            (
                &["contact.", "row.contact"],
                &[
                    "emails",
                    "mobile",
                    "companies",
                    "labels",
                    "linkedin",
                    "address",
                    "zip",
                    "city",
                    "country",
                    "no_mail",
                    "fields",
                    "source",
                    "last",
                    "contacted",
                    "created",
                    "next_task",
                ],
            ),
            (
                &["contact.", "note.", "row.contact_note"],
                &[
                    "about",
                    "title",
                    "outcome",
                    "direction",
                    "minutes",
                    "from",
                    "to",
                    "pinned",
                    "source",
                ],
            ),
            (
                &[
                    "issue.",
                    "proposal.",
                    "page.save",
                    "row.issue",
                    "row.proposal",
                ],
                &["about", "task", "due_time"],
            ),
            (
                &["view.", "row.saved_view"],
                &["customers", "filter.customer", "filter.customers"],
            ),
        ],
    ),
    (
        "feedback",
        &[(
            &["key.", "request.", "row.key_collection", "row.request"],
            &["body.feedback"],
        )],
    ),
    (
        PAGE_REVIEW,
        &[
            (
                &["page.get", "page.history", "page.save", "row.page"],
                &["review"],
            ),
            (&["fact.", "row.fact"], &["source", "quote"]),
        ],
    ),
];
/// What this version knows, for that header.
pub fn knows() -> String {
    let names: Vec<_> = ADDITIONS.iter().map(|(name, ..)| *name).collect();
    names.join(",")
}
/// Whether that header names this addition.
pub fn names(known: &str, addition: &str) -> bool {
    known.split(',').any(|known| known.trim() == addition)
}
/// The fields that somebody who knows only this much does not get from this place.
pub fn unknown_fields(place: &str, known: &str) -> Vec<&'static str> {
    let fits = |start: &&str| match start.strip_prefix("row.") {
        // `issue` is not `issue_relation`.
        Some(_) => place == *start,
        None => place.starts_with(start),
    };
    ADDITIONS
        .iter()
        .filter(|(name, _)| !names(known, name))
        .flat_map(|(_, all)| *all)
        .filter(|(places, _)| places.iter().any(fits))
        .flat_map(|(_, fields)| fields.iter().copied())
        .collect()
}
/// Whether such a field is the one with this name in the record that `parent` holds.
pub fn is_field(field: &str, parent: &str, name: &str) -> bool {
    match field.rsplit_once('.') {
        Some((of, field)) => (of, field) == (parent, name),
        None => field == name,
    }
}
/// Whether a program from before the CRM can read this record at all. For it every contact has a
/// project, and a note is about a contact and is a note or a meeting.
fn crm_only(kind: &str) -> bool {
    matches!(
        kind,
        "company" | "deal" | "crm_pipeline" | "crm_field" | "crm_settings"
    )
}
fn was_there(kind: &str, data: &serde_json::Value) -> bool {
    match kind {
        "contact" => data["project"].is_string(),
        "contact_note" => {
            data["contact"].is_string() && matches!(data["kind"].as_str(), Some("note" | "meeting"))
        }
        // It shows customers and no issues.
        "saved_view" => data["customers"].is_null(),
        _ => !crm_only(kind),
    }
}
/// Leaves out of an answer what its reader did not name. `place` is the operation, or `row.` and
/// the kind of the record.
pub fn leave_out(place: &str, known: &str, answer: &mut serde_json::Value) {
    if place == "search"
        && !names(known, CRM)
        && let Some(hits) = answer.get_mut("items").and_then(|v| v.as_array_mut())
    {
        hits.retain(|hit| {
            [&hit["source"]["ref"], &hit["source_ref"]].iter().all(|r| {
                r.as_str()
                    .and_then(|s| s.split_once(':'))
                    .is_none_or(|(kind, _)| !crm_only(kind) && kind != "contact_note")
            })
        });
    }
    let items = answer.get_mut("items").and_then(|i| i.as_array_mut());
    if let Some(items) = items.filter(|_| place == "contact.list" && !names(known, CRM)) {
        items.retain(|item| was_there("contact", &item["contact"]));
        for notes in items
            .iter_mut()
            .filter_map(|i| i.pointer_mut("/notes/items"))
        {
            let notes = notes.as_array_mut().into_iter();
            notes.for_each(|all| all.retain(|note| was_there("contact_note", note)));
        }
    }
    fn strip(value: &mut serde_json::Value, parent: &str, fields: &[&str]) {
        match value {
            serde_json::Value::Object(all) => {
                all.retain(|name, _| !fields.iter().any(|f| is_field(f, parent, name)));
                let op = all.get("op").and_then(|op| op.as_str()).map(str::to_owned);
                for (name, v) in all {
                    let of = op.as_deref().filter(|_| name == "input");
                    strip(v, of.unwrap_or(name), fields);
                }
            }
            serde_json::Value::Array(all) => {
                all.iter_mut().for_each(|v| strip(v, parent, fields));
            }
            _ => {}
        }
    }
    let fields = unknown_fields(place, known);
    if !fields.is_empty() {
        strip(answer, "", &fields);
    }
    if (place.starts_with("view.") || place == "row.saved_view") && !names(known, CRM) {
        without_customer(answer);
    }
}
/// A view grouped by customer is one without groups for a program that does not know the word. It
/// could not read the view at all otherwise.
fn without_customer(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(all) => {
            if let Some(display) = all.get_mut("display").and_then(|d| d.as_object_mut()) {
                display.retain(|_, by| *by != "customer");
            }
            all.values_mut().for_each(without_customer);
        }
        serde_json::Value::Array(all) => all.iter_mut().for_each(without_customer),
        _ => {}
    }
}
/// The same for every record of a sync page.
pub fn leave_out_of_page(known: &str, page: &mut serde_json::Value) {
    use serde_json::Value;
    let row = |row: &mut Value| {
        let place = format!("row.{}", row["kind"].as_str().unwrap_or_default());
        if let Some(data) = row.get_mut("data") {
            leave_out(&place, known, data);
        }
    };
    let old = !names(known, CRM);
    let fits = |row: &Value| was_there(row["kind"].as_str().unwrap_or_default(), &row["data"]);
    if let Some(all) = page.get_mut("objects").and_then(Value::as_array_mut) {
        all.retain(|row| !old || fits(row));
        all.iter_mut().for_each(row);
    }
    let frames = page.get_mut("frames").and_then(Value::as_array_mut);
    for frame in frames.into_iter().flatten() {
        let changes = frame.get_mut("changes").and_then(Value::as_array_mut);
        let Some(changes) = changes else { continue };
        if old {
            changes.retain(|c| {
                let kind = c.get("row").unwrap_or(c)["kind"]
                    .as_str()
                    .unwrap_or_default();
                !crm_only(kind)
            });
        }
        for change in changes {
            // It may have been readable before.
            if old && change.get("row").is_some_and(|row| !fits(row)) {
                let gone = &change["row"];
                *change = serde_json::json!({"type": "remove", "kind": gone["kind"],
                    "id": gone["id"], "rev": gone["rev"]});
            }
            change.get_mut("row").into_iter().for_each(row);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scrub::Scrubber;
    use serde_json::json;

    fn using(place: &str) -> KeyUse {
        KeyUse {
            host: "api.stripe.com".parse().unwrap(),
            place: place.parse().unwrap(),
        }
    }

    #[test]
    fn an_older_wiki_keeps_proof_quotes_and_gets_no_review_fields() {
        let older = "key-call,2026-12";
        let mut answer = json!({"items":[{"review":{"fixed":true},"evidence":{"quote":"Here"}}]});
        leave_out("page.history", older, &mut answer);
        assert_eq!(answer, json!({"items":[{"evidence":{"quote":"Here"}}]}));
        let mut snapshot = json!({"objects":[
            {"kind":"page","data":{"review":{"due":true}}},
            {"kind":"fact","data":{"source":"Guide","quote":"Here","source_ref":"wiki:guide"}}
        ]});
        let mut current = snapshot.clone();
        leave_out_of_page(&knows(), &mut current);
        assert_eq!(current, snapshot);
        leave_out_of_page(older, &mut snapshot);
        assert_eq!(snapshot["objects"][0]["data"], json!({}));
        assert_eq!(
            snapshot["objects"][1]["data"],
            json!({"source_ref":"wiki:guide"})
        );
    }

    #[test]
    fn a_host_is_an_exact_name_and_never_an_address() {
        for ok in ["api.stripe.com", "a.b", "xn--bcher-kva.example", "0.a1"] {
            assert!(ok.parse::<Host>().is_ok(), "{ok}");
        }
        for bad in [
            "",
            "localhost",
            "Api.stripe.com",
            "api.stripe.com.",
            ".stripe.com",
            "*.stripe.com",
            "api.stripe.com:443",
            "api.stripe.com/x",
            "u@stripe.com",
            "127.0.0.1",
            "127.1",
            "0x7f.0x1",
            "1.2.3.0x4",
            "[::1]",
            "a..b",
            "-a.com",
            "a-.com",
            "bücher.example",
            "api.stripe.com\r\n",
        ] {
            assert!(bad.parse::<Host>().is_err(), "{bad}");
        }
    }

    #[test]
    fn a_place_keeps_one_spelling() {
        for text in [
            "bearer",
            "basic_user",
            "basic_password:me@x",
            "header:x-api-key",
            "header:authorization",
        ] {
            assert_eq!(text.parse::<Place>().unwrap().to_string(), text);
        }
        assert_eq!(
            "header:X-Api-Key".parse::<Place>().unwrap().to_string(),
            "header:x-api-key"
        );
        for bad in [
            "",
            "Bearer",
            "basic_password",
            "basic_password:",
            "basic_password:a:b",
            "header:",
            "header:a b",
            "header:Host",
            "header:Connection",
            "header:Proxy-Authorization",
            "header:X-Forwarded-For",
            "query:key",
        ] {
            assert!(bad.parse::<Place>().is_err(), "{bad}");
        }
    }

    #[test]
    fn a_value_that_would_break_out_of_its_header_is_refused() {
        for place in ["bearer", "basic_user", "basic_password:u", "header:x-key"] {
            let using = using(place);
            assert!(using.accepts("sk_live_12345678"), "{place}");
            for bad in ["short", "sk_live_123\r\nHost: evil", "sk_live_123\n", ""] {
                assert!(!using.accepts(bad), "{place} {bad:?}");
            }
        }
        assert!(!using("basic_user").accepts("name:password"));
        assert!(using("header:x-key").accepts("Token abcdefgh"));
        assert!(!using("bearer").accepts("abc defghi"));
    }

    #[test]
    fn headers_follow_the_rfc() {
        let value = "Aladdin-open?>~";
        let sent = |place: &str| using(place).header(value).1.to_string();
        assert_eq!(sent("bearer"), "Bearer Aladdin-open?>~");
        // Checked with `printf 'Aladdin-open?>~:' | base64` and with `me:` in front.
        assert_eq!(sent("basic_user"), "Basic QWxhZGRpbi1vcGVuPz5+Og==");
        assert_eq!(sent("basic_password:me"), "Basic bWU6QWxhZGRpbi1vcGVuPz5+");
        assert_eq!(using("header:X-Key").header(value).0, "x-key");
    }

    #[test]
    fn the_caller_sets_no_header_that_decides_who_where_or_how_much() {
        for ok in ["content-type", "Idempotency-Key", "Stripe-Version"] {
            assert!(caller_may_set(ok), "{ok}");
        }
        for bad in [
            "Host",
            "Authorization",
            "Cookie",
            "Connection",
            "Transfer-Encoding",
            "Content-Length",
            "Upgrade",
            "Range",
            "Accept-Encoding",
            "Proxy-Authorization",
            "X-Forwarded-Host",
            "a b",
            "a\r\nb",
            "",
        ] {
            assert!(!caller_may_set(bad), "{bad}");
        }
    }

    #[test]
    fn an_older_client_gets_the_answer_it_knows() {
        let new = json!({ "id": "1", "show": true, "says": ["x"], "leases": [
            { "rev": "2", "calls": { "count": 1 } }], "keys": [{ "use": { "host": "a.b" } }] });
        let old = json!({ "id": "1", "leases": [{ "rev": "2" }], "keys": [{}] });
        for (op, known, answer) in [
            ("key.list", "", &old),
            ("request.wait", "", &old),
            ("key.list", "something, else", &old),
            ("key.list", "else, key-call", &new),
            ("key.list", &knows(), &new),
            ("page.get", "", &new),
        ] {
            let mut sent = new.clone();
            leave_out(op, known, &mut sent);
            assert_eq!(&sent, answer, "{op} {known}");
        }
    }

    /// Texts that somebody else would write around or instead of the key.
    #[test]
    fn a_repeated_key_is_found_in_every_form() {
        let value = "k&y<'9\"/+=x_Z~ 7`end";
        let clean = |place: &str, value: &str, text: &str| {
            Scrubber::any_case(using(place).forms(value)).text(text.as_bytes())
        };
        for text in [
            "k&y<'9\"/+=x_Z~ 7`end",
            "K&Y<'9\"/+=X_Z~ 7`END",
            "k%26y%3C%279%22%2F%2B%3Dx_Z~%207%60end",
            "k%26y%3c'9%22%2f%2b%3dx_Z~%207%60end",
            "k%26y%3C%279%22%2F%2B%3Dx_Z%7E+7%60end",
            "k&y%3C'9%22/+=x_Z~%207%60end",
            "k&y<'9\\\"/+=x_Z~ 7`end",
            "k&y<'9\\\"\\/+=x_Z~ 7`end",
            "k\\u0026y\\u003C'9\\\"/+=x_Z~ 7`end",
            "k\\u0026y\\u003c\\u00279\\\"/+\\u003dx_Z~ 7`end",
            "k\\u0026y\\u003C\\u00279\\u0022/\\u002B=x_Z~ 7\\u0060end",
            "k&amp;y&lt;'9\"/+=x_Z~ 7`end",
            "k&amp;y&lt;&#39;9&quot;/+=x_Z~ 7`end",
            "k&amp;y&lt;&#039;9&quot;/+=x_Z~ 7`end",
            "k&amp;y&lt;&#x27;9&quot;/+=x_Z~ 7`end",
            "k&amp;y&lt;&apos;9&quot;/+=x_Z~ 7`end",
            "k&amp;y&lt;&#x27;9&quot;&#x2F;+=x_Z~ 7`end",
            "k&amp;y&lt;&#39;9&#34;/&#43;=x_Z~ 7`end",
            "k&amp;y&lt;&#39;9&quot;&#x2F;+&#x3D;x_Z~ 7&#x60;end",
        ] {
            assert_eq!(clean("basic_user", value, text), "[REDACTED]", "{text}");
        }
        // The pair of a Basic login is as good as the key, in all of these forms too.
        let pair = "azo/Pz8+fn5+YWJjZDo=";
        assert_eq!(*using("basic_user").header("k:").1, "Basic azo6".to_owned());
        let secret = String::from_utf8(STANDARD.decode(pair).unwrap()).unwrap();
        let secret = secret.strip_suffix(':').unwrap();
        for text in [
            pair,
            "azo/Pz8+fn5+YWJjZDo",
            "azo_Pz8-fn5-YWJjZDo",
            "azo_Pz8-fn5-YWJjZDo%3D",
            "azo\\/Pz8+fn5+YWJjZDo=",
            "azo%2FPz8%2Bfn5%2BYWJjZDo%3D",
            "azo%2fPz8%2bfn5%2bYWJjZDo%3d",
            "azo&#x2F;Pz8+fn5+YWJjZDo=",
            "azo/Pz8\\u002bfn5\\u002bYWJjZDo=",
            "azo/Pz8+fn5+YWJjZDo\\u003d",
        ] {
            let left = clean("basic_user", secret, text);
            assert!(left.starts_with("[REDACTED]") && left.len() <= 13, "{left}");
        }
        // One word of a header that has several.
        let value = "ID=abcdefgh, Key=\"ijklmnop\" qrstuvwx";
        for word in ["abcdefgh", "ijklmnop", "qrstuvwx", "IJKLMNOP"] {
            assert_eq!(clean("header:x-key", value, word), "[REDACTED]");
        }
    }

    #[test]
    fn a_long_answer_is_searched_in_one_pass() {
        let key = "a".repeat(LONGEST);
        let text = "a".repeat(LONGEST - 1) + "b";
        let text = text.repeat(1024);
        let started = std::time::Instant::now();
        let mut scrubber = Scrubber::any_case(using("bearer").forms(&key));
        for chunk in text.as_bytes().chunks(1000) {
            scrubber.push(chunk);
        }
        // Comparing at every byte takes minutes for these 4 MiB.
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }

    #[test]
    fn an_agent_reads_little_to_make_a_call() {
        let call = crate::described().find(|op| op.name == KEY_CALL).unwrap();
        let input = serde_json::to_string(&call.input(true)).unwrap();
        assert!(input.len() < 1_000, "{} {input}", input.len());
    }
}
