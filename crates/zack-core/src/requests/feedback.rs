//! A report about Zack itself, for whoever looks after this server.
//!
//! It is a card in that person's Inbox and nothing else, so only they, whoever sent it and the
//! people behind those agents can read it. It holds nobody up. The answer comes back as one more
//! card for the person who sent it, and as one line in `prime` for their agent.
use super::*;
use crate::{
    Output, Principal,
    access::{refuse, refuse_for},
    company_visible, contact_visible,
};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Mutex, PoisonError},
};
use zack_proto::feedback::{
    EACH_DAY, SHORTER, STEPS, TOO_LONG, comparable, details, outgoing, reportable,
};
use zack_proto::parts::Part;

/// A fix can take a while, and the answer comes after it.
const OPEN_FOR: chrono::TimeDelta = chrono::TimeDelta::days(180);
/// So many days a card about an answer waits to be read.
const TOLD_FOR: chrono::TimeDelta = chrono::TimeDelta::days(30);
/// What the line of `prime` begins with. Released clients pass on lines that they do not know.
const LINE: &str = "ANSWERED feedback ";

/// The last operations of every installation by name, with what became of them. Only in memory, and
/// nothing of what was in them.
#[derive(Default)]
pub struct Recent(Mutex<HashMap<Id, VecDeque<FeedbackStep>>>);
impl Recent {
    /// How many installations it remembers.
    const MOST: usize = 2_000;

    /// What goes on by itself says nothing about a problem as long as it works.
    pub fn note(&self, connection: Id, op: &str, outcome: Result<(), ErrorCode>, at: Time) {
        let by_itself = matches!(op, "session.beat" | "request.wait") && outcome.is_ok();
        if by_itself || op == "feedback.send" || !reportable(op) {
            return;
        }
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if all.len() >= Self::MOST && !all.contains_key(&connection) {
            let last = |steps: &VecDeque<FeedbackStep>| steps.back().map(|s| s.at);
            let oldest = all.iter().min_by_key(|(_, steps)| last(steps));
            if let Some(oldest) = oldest.map(|(id, _)| *id) {
                all.remove(&oldest);
            }
        }
        let steps = all.entry(connection).or_default();
        steps.push_back(FeedbackStep {
            op: op.into(),
            outcome: outcome.map_or_else(|code| wire(&code), |()| "ok".into()),
            at,
        });
        while steps.len() > STEPS {
            steps.pop_front();
        }
    }
    /// The newest first.
    pub fn of(&self, connection: Id) -> Vec<FeedbackStep> {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let steps = all.get(&connection).into_iter().flatten();
        steps.rev().cloned().collect()
    }
}
fn server(core: &Core) -> FeedbackServer {
    FeedbackServer {
        version: env!("CARGO_PKG_VERSION").into(),
        commit: core.commit.clone(),
    }
}

/// Who looks after this server: its first owner. Of several it is one who did not write the report.
/// While no owner is there, it is the first admin.
async fn keeper(tx: &mut Tx<'_>, viewer: &Viewer) -> Result<(Id, String), ErrorCode> {
    sqlx::query_as(
        "SELECT id,name FROM actors WHERE workspace_id=$1 AND kind='human' AND role IN ('owner','admin')
           AND enabled AND archived_at IS NULL ORDER BY role<>'owner',role='owner' AND id=$2,created_at,id LIMIT 1",
    )
    .bind(viewer.workspace)
    .bind(viewer.owner)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(Unavailable)
}
/// What somebody sees before they send something.
pub async fn info(core: &Core, tx: &mut Tx<'_>, p: Principal) -> Result<FeedbackInfo, ErrorCode> {
    let viewer = Viewer::load(tx, p).await?;
    let (to, name) = keeper(tx, &viewer).await?;
    Ok(FeedbackInfo {
        to,
        name,
        you: to == viewer.owner,
        server: server(core),
        recent: core.recent.of(p.connection),
    })
}

pub(crate) async fn send(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: FeedbackSendInput,
) -> Result<FeedbackSendOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    if !viewer.human && !input.agreed {
        return Err(refuse(
            InvalidInput,
            "Your person has to agree to this text first.".into(),
            "Show them the text. Send it with agreed true once they say yes.",
        ));
    }
    let text = outgoing(&input.text).map_err(|code| refuse(code, TOO_LONG.into(), SHORTER))?;
    if !text.chars().any(char::is_alphanumeric) {
        return Err(refuse(
            InvalidInput,
            "This report says nothing.".into(),
            "Write what happened and what should have happened.",
        ));
    }
    let now = now(tx).await?;
    const DAY: chrono::TimeDelta = chrono::TimeDelta::days(1);
    // The first one of a full day. When it is a day old, there is room again.
    let first: Option<Time> = sqlx::query_scalar(concat!(
        "SELECT r.created_at FROM requests r WHERE r.workspace_id=$1 AND r.created_at>$2
           AND r.body->>'feedback' IN ('bug','idea','other') AND ",
        human_of!("r.workspace_id", "r.requester_id"),
        "=$3 ORDER BY r.created_at DESC OFFSET $4 LIMIT 1"
    ))
    .bind(viewer.workspace)
    .bind(now - DAY)
    .bind(viewer.owner)
    .bind(EACH_DAY - 1)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    if let Some(first) = first {
        let wait = (first + DAY - now).to_std().unwrap_or_default();
        let hours = wait.as_secs().div_ceil(3600).max(1);
        return Err(refuse_for(
            Some(wait),
            RateLimited,
            format!(
                "One person and their agents can send {EACH_DAY} reports a day. Try again in {hours} h."
            ),
            "Send the next one then, or put more into one report.",
        ));
    }
    // It is not taken out without a word: what was shown is what is stored.
    if let Some(name) = named(tx, &viewer, &text).await? {
        return Err(refuse(
            InvalidInput,
            format!("The text has the name \"{name}\" in it. Leave it out and send again."),
            "Say what happened without the name, and show your person the new text.",
        ));
    }
    let (to, name) = keeper(tx, &viewer).await?;
    if input.to.is_some_and(|shown| shown != to) {
        return Err(refuse(
            TargetMismatch,
            format!("Reports go to {name} now. Look at it again and send it."),
            "Tell your person who gets it, and send it with that name or without to.",
        ));
    }
    let ctx = machine::Ctx {
        target_human: true,
        ..context(viewer.context(now, true, Rev::ZERO, Rev::ZERO))
    };
    let event = machine::Event::Open {
        kind: RequestKind::Ask,
        target: Some(to),
        deadline: Some(now + OPEN_FOR),
        fallback: false,
        form: None,
    };
    let (next, _) = machine::step(None, event, ctx)?;
    let recent = call.core.recent.of(call.auth.connection);
    let detail = details(input.about.as_ref(), &server(call.core), recent);
    let new = New {
        id: input.id,
        kind: next.kind,
        target: next.target,
        issue: None,
        body: json(&body(text, detail, input.kind.into()))?,
        deadline: next.deadline,
    };
    let r = insert(tx, &viewer, new, next.state).await?;
    opened(tx, call, "feedback.send", &r, to).await?;
    project(tx, &viewer, &r).await
}
/// The first name in this text of a person here, a contact or a company that the sender can read. A
/// name has two words or more, and the text has all of them: one word alone can mean anything.
///
/// It reads every name that the sender can, since no index has them in the form in which they are
/// compared. Nobody gets here whose day is full.
async fn named(tx: &mut Tx<'_>, viewer: &Viewer, text: &str) -> Result<Option<String>, ErrorCode> {
    let said = Said::new(text);
    let customers = !crate::parts::off(tx, viewer.workspace)
        .await?
        .contains(&Part::Contacts);
    let names: Vec<String> = sqlx::query_scalar(concat!(
        "SELECT a.name FROM actors a WHERE a.workspace_id=$1 AND a.kind='human' AND a.archived_at IS NULL
         UNION ALL
         SELECT k.name FROM contacts k WHERE $5 AND k.workspace_id=$1 AND k.archived_at IS NULL AND ",
        contact_visible!(),
        " UNION ALL
         SELECT c.name FROM companies c WHERE $5 AND c.workspace_id=$1 AND c.archived_at IS NULL AND ",
        company_visible!()
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(customers)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    Ok(names.into_iter().find(|name| said.names(name)))
}
/// A text in the form in which names are compared, and where each of its words begins.
struct Said {
    text: String,
    words: HashMap<String, Vec<usize>>,
}
impl Said {
    fn new(text: &str) -> Self {
        let text = comparable(text);
        let mut words: HashMap<String, Vec<usize>> = HashMap::new();
        let mut from = None;
        for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
            match (from, letter(c)) {
                (None, true) => from = Some(at),
                (Some(start), false) => {
                    words.entry(text[start..at].into()).or_default().push(start);
                    from = None;
                }
                _ => {}
            }
        }
        Self { text, words }
    }
    /// Whether all of this name stands there, and not as a part of longer words.
    fn names(&self, name: &str) -> bool {
        let name = comparable(name);
        // `Moe & Partner Inc.` is meant without its last sign too.
        let name = name.trim_matches(|c| !letter(c));
        let first = name.split(|c| !letter(c)).next().unwrap_or_default();
        let Some(at) = self.words.get(first).filter(|_| name.contains(' ')) else {
            return false;
        };
        at.iter().any(|at| {
            let rest = self.text[*at..].strip_prefix(name);
            rest.is_some_and(|rest| !rest.starts_with(letter))
        })
    }
}
/// An accent can be a sign of its own behind its letter.
fn letter(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '\u{300}'..='\u{36f}')
}

/// A program that does not know feedback shows it as a notice.
fn body(question: String, detail: String, told: Told) -> RequestBody {
    RequestBody::Ask {
        question,
        detail: Some(detail),
        options: None,
        recommended: None,
        fallback: None,
        notice: true,
        several: false,
        open: vec![],
        call: None,
        mention: None,
        at_least: None,
        at_most: None,
        feedback: Some(told),
    }
}

impl Record {
    fn told(&self) -> Option<Told> {
        unjson(self.body["feedback"].clone()).ok()
    }
    /// It says something and takes an answer all the same.
    pub(super) fn is_report(&self) -> bool {
        self.told().is_some_and(|told| told != Told::Answer)
    }
    /// Whoever wrote it need not hear that it was read.
    pub(super) fn read_quietly(&self) -> bool {
        self.text("mention").is_some() || self.told() == Some(Told::Answer)
    }
}
/// Puts the answer before the person who sent the report, or whose agent did.
pub(super) async fn answer_back(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    frame: &mut Frame,
    r: &Record,
    text: &str,
) -> Result<(), ErrorCode> {
    let to = r.requester_owner;
    let there: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM actors WHERE workspace_id=$1 AND id=$2 AND enabled AND archived_at IS NULL)",
    )
    .bind(viewer.workspace)
    .bind(to)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    if to == viewer.actor || !there {
        return Ok(());
    }
    let report = r.text("question").unwrap_or_default().to_owned();
    let new = New {
        id: Id::now_v7(),
        kind: RequestKind::Ask,
        target: Some(to),
        issue: None,
        body: json(&body(text.into(), report, Told::Answer))?,
        deadline: Some(now(tx).await? + TOLD_FOR),
    };
    let card = insert(tx, viewer, new, RequestState::Pending).await?;
    announced(frame, "request.answer", &card, to)
}

/// The answers for this installation that it has not heard yet, as lines for `prime`.
pub(crate) async fn lines(tx: &mut Tx<'_>, viewer: &Viewer) -> Result<Vec<String>, ErrorCode> {
    let found: Vec<(Id, String)> = sqlx::query_as(
        "SELECT id,outcome->>'text' FROM requests WHERE workspace_id=$1 AND requester_connection_id=$2
           AND requester_id=$3 AND state='answered' AND read_at IS NULL AND archived_at IS NULL
           AND body->>'feedback' IN ('bug','idea','other') AND outcome->>'text' IS NOT NULL
         ORDER BY updated_at,id LIMIT 2",
    )
    .bind(viewer.workspace)
    .bind(viewer.connection)
    .bind(viewer.actor)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let line = |(id, text): (Id, String)| format!("{LINE}{id} {}", crate::sync::title(&text));
    Ok(found.into_iter().map(line).collect())
}
/// Takes the answers in this brief for the call that brings them, and leaves out what another call at
/// the same moment has taken. If that cannot be noted, this call says nothing and a later one does.
///
/// If the reply gets lost on its way, the answer is told all the same: a call of `prime` has no receipt
/// unless a session of `zack` is behind it, and the person has the card in any case.
pub(crate) async fn claim(core: &Core, p: Principal, brief: &mut Output) {
    let Output::Public(brief) = brief else { return };
    // An index would put a field there that nobody asked for.
    let Some(lines) = brief.get_mut("lines").and_then(|l| l.as_array_mut()) else {
        return;
    };
    let answer = |line: &serde_json::Value| -> Option<Id> {
        let id = line.as_str()?.strip_prefix(LINE)?.split(' ').next()?;
        id.parse().ok()
    };
    let ids: Vec<Id> = lines.iter().filter_map(answer).collect();
    if ids.is_empty() {
        return;
    }
    let mine = async {
        let mut tx = core.pool.begin().await.map_err(db)?;
        crate::access::scope_tx(&mut tx, p.workspace, Some(p.actor)).await?;
        let mine: Vec<Id> = sqlx::query_scalar(
            "UPDATE requests SET read_at=clock_timestamp() WHERE workspace_id=$1 AND id=ANY($2)
               AND requester_connection_id=$3 AND read_at IS NULL RETURNING id",
        )
        .bind(p.workspace)
        .bind(&ids)
        .bind(p.connection)
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok::<_, ErrorCode>(mine)
    };
    let mine = mine.await.unwrap_or_else(|code| {
        tracing::warn!(
            ?code,
            "an answer to feedback has to wait for the next prime"
        );
        vec![]
    });
    lines.retain(|line| answer(line).is_none_or(|id| mine.contains(&id)));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What cannot be noted as told is not told, so nobody hears it twice.
    #[tokio::test]
    async fn an_answer_that_nobody_can_note_waits() {
        let url = "postgres://nobody@127.0.0.1:1/nothing";
        let pool = sqlx::PgPool::connect_lazy(url).unwrap();
        pool.close().await;
        let core = Core::new(pool, None);
        let p = Principal {
            workspace: Id::nil(),
            actor: Id::nil(),
            connection: Id::nil(),
            private: false,
        };
        let line = format!("{LINE}{} \"Fixed\"", Id::nil());
        let brief = serde_json::json!({ "lines": ["READY Z-1", line], "open": [] });
        let mut brief = Output::Public(brief);
        claim(&core, p, &mut brief).await;
        let Output::Public(brief) = brief else {
            panic!("a public brief");
        };
        let left = serde_json::json!({ "lines": ["READY Z-1"], "open": [] });
        assert_eq!(brief, left);
    }
}
