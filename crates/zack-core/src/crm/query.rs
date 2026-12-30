//! The rules of a list as SQL. `zack_proto::rules` reads them once into a plan.
//!
//! ```ignore
//! let setup = Setup::load(tx, &viewer).await?;
//! let mut q = Query::new(CrmKind::Deal, input.rules.as_deref(), input.sort.as_deref(), input.text.as_deref(), &viewer, &setup)?;
//! let owner = q.bind(input.owner);
//! q.and(format!("({owner}::uuid IS NULL OR d.owner_id={owner})"));
//! let page = q.page(tx, "d.*", limit, cursors.read(input.cursor.as_deref())?).await?;
//! ```
//!
//! The aliases are `k` for contacts, `c` for companies and `d` for deals. What the
//! viewer may not see is already left out, archived records are not. `$1` to `$4` are the workspace,
//! the actor, the owning human and whether private records are readable, as in `access`.
use super::kin;
use crate::access::{Viewer, db, scope_tx, total, unjson, unwire, wrong};
use crate::{Tx, human_of};
use serde::{Deserialize, Serialize};
use sqlx::postgres::{PgArguments, PgRow};
use sqlx::{Arguments, Encode, Postgres, Row, Type};
use zack_proto::crm_fields::{Holds, Known, Points};
use zack_proto::rules::{Asks, LETTERS, Order, Plan, Range, Seen, Test, stages};
use zack_proto::{ErrorCode::*, *};

/// What a query has to know of the team and of whoever looks.
#[derive(Debug, Clone)]
pub struct Setup {
    pub fields: Vec<Field>,
    pub pipelines: Vec<Pipeline>,
    pub now: Time,
    /// The time zone of the person behind the viewer, as Postgres names it.
    pub zone: String,
    offset: chrono::FixedOffset,
}
/// The time zone of a person, as Postgres names it. People say where they are for their morning mail
/// or for Slack. `$1` is the workspace, `$2` the person.
pub(crate) const ZONE: &str =
    "coalesce((SELECT CASE WHEN digest_zone<>'UTC' THEN digest_zone ELSE slack_zone END
    FROM actors WHERE workspace_id=$1 AND id=$2),'UTC')";
/// In which zone the days of whoever asks begin. A window that is told so finds the same records by
/// "today" as [`Query`].
pub async fn zone(pool: &sqlx::PgPool, who: &zack_proto::AuthContext) -> Result<String, ErrorCode> {
    let mut tx = pool.begin().await.map_err(db)?;
    scope_tx(&mut tx, who.workspace, Some(who.actor)).await?;
    // An agent has the days of the person it works for.
    let person = "SELECT coalesce(owner_id,id) FROM actors WHERE workspace_id=$1 AND id=$2";
    let person: Option<Id> = sqlx::query_scalar(person)
        .bind(who.workspace)
        .bind(who.actor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
    let zone = sqlx::query_scalar(&format!("SELECT {ZONE}"))
        .bind(who.workspace)
        .bind(person)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
    tx.commit().await.map_err(db)?;
    Ok(zone)
}
impl Setup {
    pub async fn load(tx: &mut Tx<'_>, viewer: &Viewer) -> Result<Self, ErrorCode> {
        let clock = sqlx::query(&format!(
            "SELECT now,zone,extract(epoch FROM (now AT TIME ZONE zone)-(now AT TIME ZONE 'UTC'))::int AS ahead
             FROM (SELECT clock_timestamp() AS now,{ZONE} AS zone) o",
        ))
        .bind(viewer.workspace)
        .bind(viewer.owner)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
        let fields =
            sqlx::query("SELECT * FROM crm_fields WHERE workspace_id=$1 ORDER BY position,id")
                .bind(viewer.workspace)
                .fetch_all(&mut **tx)
                .await
                .map_err(db)?;
        let pipelines =
            sqlx::query("SELECT * FROM crm_pipelines WHERE workspace_id=$1 ORDER BY position,id")
                .bind(viewer.workspace)
                .fetch_all(&mut **tx)
                .await
                .map_err(db)?;
        Ok(Self {
            fields: fields.iter().map(field).collect::<Result<_, _>>()?,
            pipelines: pipelines.iter().map(pipeline).collect::<Result<_, _>>()?,
            now: clock.get("now"),
            zone: clock.get("zone"),
            offset: chrono::FixedOffset::east_opt(clock.get("ahead")).ok_or(Unavailable)?,
        })
    }
}
pub(crate) fn field(row: &PgRow) -> Result<Field, ErrorCode> {
    let options: Vec<FieldOption> = unjson(row.get("options"))?;
    Ok(Field {
        id: row.get("id"),
        rev: Rev::new(row.get("rev"))?,
        of: unwire(row.get("of"))?,
        key: row.get("key"),
        name: row.get("name"),
        r#type: unwire(row.get("type"))?,
        options: (!options.is_empty()).then_some(options),
        position: row.get("position"),
        archived: row.get::<Option<Time>, _>("archived_at").is_some(),
    })
}
pub(crate) fn pipeline(row: &PgRow) -> Result<Pipeline, ErrorCode> {
    Ok(Pipeline {
        id: row.get("id"),
        rev: Rev::new(row.get("rev"))?,
        name: row.get("name"),
        position: row.get("position"),
        stages: unjson(row.get("stages"))?,
        archived: row.get::<Option<Time>, _>("archived_at").is_some(),
    })
}

/// Where a page ended: what the last record is sorted by, and its id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place(Vec<Option<String>>, Id);
pub struct Page {
    pub rows: Vec<PgRow>,
    /// Over all pages.
    pub total: u32,
    /// Where the next one goes on, if there is one.
    pub next: Option<Place>,
}
impl Page {
    pub fn ids(&self) -> impl Iterator<Item = Id> {
        self.rows.iter().map(|r| r.get("id"))
    }
}

struct Sorted {
    sql: String,
    down: bool,
    /// Its type, for what a cursor brings back.
    cast: &'static str,
}
pub struct Query<'a> {
    table: &'static str,
    /// The name of the table in every statement.
    pub alias: &'static str,
    /// What is counted in other tables, once for all records: for each record alone, 50,000 contacts
    /// would take minutes.
    joins: Vec<(&'static str, String)>,
    wheres: Vec<String>,
    order: Vec<Sorted>,
    args: PgArguments,
    kind: CrmKind,
    setup: &'a Setup,
}
/// Row filter for a table of customers and for issues, as `contact_visible` and `issue_visible` have it.
pub(super) fn visible(alias: &str) -> String {
    let human = human_of!("o.workspace_id", "o.creator_id").replace("o.", &format!("{alias}."));
    format!("({alias}.scope='workspace' OR ($4 AND ({alias}.creator_id=$2 OR $3={human})))")
}
/// Small letters without the marks on them, as `rules::fold` writes them. Most texts are plain ones,
/// and for those the long way would be eight times the work.
fn fold(text: &str) -> String {
    let (from, to) = LETTERS;
    let small = "regexp_replace(normalize(lower(x),NFD),'[\\u0300-\\u036f]','','g')";
    format!(
        "(SELECT CASE WHEN octet_length(x)=length(x) THEN lower(x) ELSE replace(translate({small},'{from}','{to}'),'ß','ss') END FROM (SELECT {text} AS x) f)"
    )
}
/// `%` and `_` of a text are letters like all others.
fn literal(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

impl<'a> Query<'a> {
    /// Refuses what cannot be read and names `rules` or `sort`.
    pub fn new(
        kind: CrmKind,
        rules: Option<&[Rule]>,
        sort: Option<&[Sort]>,
        text: Option<&str>,
        viewer: &Viewer,
        setup: &'a Setup,
    ) -> Result<Self, ErrorCode> {
        let seen = Seen {
            // The owner of a customer or a deal is a person, so for an agent it is the one behind it.
            me: viewer.owner,
            now: setup.now,
            // Right for today. Where other days begin is a question for Postgres.
            zone: &setup.offset,
            fields: &setup.fields,
        };
        let plan =
            Plan::new(kind, rules.unwrap_or_default(), text, &seen).map_err(|_| wrong("rules"))?;
        let order = Order::new(kind, sort, &setup.fields).map_err(|_| wrong("sort"))?;
        let (table, alias) = match kind {
            CrmKind::Contact => ("contacts", "k"),
            CrmKind::Company => ("companies", "c"),
            CrmKind::Deal => ("deals", "d"),
            // A task is an issue, and those have their own list.
            CrmKind::Task => return Err(wrong("of")),
        };
        let mut q = Self {
            table,
            alias,
            joins: vec![],
            wheres: vec![format!("{alias}.workspace_id=$1"), visible(alias)],
            order: vec![],
            args: PgArguments::default(),
            kind,
            setup,
        };
        q.bind(viewer.workspace);
        q.bind(viewer.actor);
        q.bind(viewer.owner);
        q.bind(viewer.delegated);
        // Postgres has to know the type of each, also where a statement does not use it.
        q.and("($2::uuid,$3::uuid,$4::boolean) IS NOT NULL");
        q.words(&plan);
        for test in &plan.all {
            let test = q.test(test);
            q.and(test);
        }
        for (field, down) in order.by {
            let (sql, cast) = q.sorted(field);
            q.order.push(Sorted { sql, down, cast });
        }
        Ok(q)
    }
    /// One more value. What comes back is its place in the statement, like `$5`.
    pub fn bind<T>(&mut self, value: T) -> String
    where
        T: for<'q> Encode<'q, Postgres> + Type<Postgres>,
    {
        self.args
            .add(value)
            .expect("ids, texts and numbers can be written");
        format!("${}", self.args.len())
    }
    /// One more condition.
    pub fn and(&mut self, condition: impl Into<String>) {
        self.wheres.push(condition.into());
    }
    /// They have not heard from us for so many days, or never.
    pub fn quiet(&mut self, days: u32) {
        let (at, now, hours) = (self.happened("contacted"), self.setup.now, days as i32 * 24);
        let (now, hours) = (self.bind(now), self.bind(hours));
        self.and(format!(
            "coalesce({at}<={now}::timestamptz-make_interval(hours=>{hours}::int),true)"
        ));
    }
    fn from(&self) -> String {
        let (table, a) = (self.table, self.alias);
        let joins = self.joins.iter();
        let joins =
            joins.map(|(name, sql)| format!(" LEFT JOIN ({sql}) {name} ON {name}.whose={a}.id"));
        format!("{table} {a}{}", joins.collect::<String>())
    }
    /// `SELECT {columns} FROM … WHERE … {rest}` over everything that fits, without an order.
    pub async fn all(
        &self,
        tx: &mut Tx<'_>,
        columns: &str,
        rest: &str,
    ) -> Result<Vec<PgRow>, ErrorCode> {
        let (from, wheres) = (self.from(), self.wheres.join(" AND "));
        let sql = format!("SELECT {columns} FROM {from} WHERE {wheres} {rest}");
        self.rows(tx, &sql, self.args.clone()).await
    }
    /// What is counted for each customer comes as one pile for all of them. Right after an import
    /// Postgres takes it for a few rows, and would read all of it again for every customer.
    async fn rows(
        &self,
        tx: &mut Tx<'_>,
        sql: &str,
        args: PgArguments,
    ) -> Result<Vec<PgRow>, ErrorCode> {
        let set = async |tx: &mut Tx<'_>, sql: &str| match self.joins.is_empty() {
            true => Ok(()),
            false => sqlx::query(sql)
                .execute(&mut **tx)
                .await
                .map(|_| ())
                .map_err(db),
        };
        set(tx, "SET LOCAL enable_nestloop TO off").await?;
        let rows = sqlx::query_with(sql, args)
            .fetch_all(&mut **tx)
            .await
            .map_err(db)?;
        set(tx, "SET LOCAL enable_nestloop TO DEFAULT").await?;
        Ok(rows)
    }
    /// The records after `after`, in their order.
    pub async fn page(
        &self,
        tx: &mut Tx<'_>,
        columns: &str,
        limit: i64,
        after: Option<Place>,
    ) -> Result<Page, ErrorCode> {
        let (table, a, from) = (self.table, self.alias, self.from());
        let wheres = self.wheres.join(" AND ");
        let mut args = self.args.clone();
        let mut bind = |value: Option<String>| {
            args.add(value).map_err(|_| Unavailable)?;
            Ok::<_, ErrorCode>(format!("${}::text", args.len()))
        };
        let (mut keys, mut order) = (String::new(), String::new());
        let (mut shown, mut same) = (String::new(), String::new());
        let mut later: Vec<String> = vec![];
        if after
            .as_ref()
            .is_some_and(|p| p.0.len() != self.order.len())
        {
            return Err(CursorExpired);
        }
        for (n, by) in self.order.iter().enumerate() {
            keys += &format!(",{} AS sort_{n}", by.sql);
            shown += &format!(",page.sort_{n}::text AS sort_{n}");
            let (way, beyond) = if by.down { ("DESC", "<") } else { ("ASC", ">") };
            order += &format!("page.sort_{n} {way} NULLS LAST,");
            let Some(Place(values, _)) = &after else {
                continue;
            };
            match &values[n] {
                // Nothing comes after nothing.
                None => same += &format!("page.sort_{n} IS NULL AND "),
                Some(value) => {
                    let value = format!("{}::{}", bind(Some(value.clone()))?, by.cast);
                    later.push(format!(
                        "({same}(page.sort_{n}{beyond}{value} OR page.sort_{n} IS NULL))"
                    ));
                    same += &format!("page.sort_{n}={value} AND ");
                }
            }
        }
        let after = match &after {
            None => "true".into(),
            Some(Place(_, id)) => {
                later.push(format!(
                    "({same}page.id>{}::uuid)",
                    bind(Some(id.to_string()))?
                ));
                later.join(" OR ")
            }
        };
        let most = bind(Some((limit + 1).to_string()))?;
        let sql = format!(
            "WITH page AS MATERIALIZED (SELECT {a}.id{keys},count(*) OVER () AS total FROM {from} WHERE {wheres}),
                  part AS (SELECT * FROM page WHERE {after} ORDER BY {order}page.id LIMIT {most}::bigint)
             SELECT {columns},page.id,page.total{shown} FROM part page JOIN {table} {a} ON {a}.workspace_id=$1 AND {a}.id=page.id
             ORDER BY {order}page.id"
        );
        let mut rows = self.rows(tx, &sql, args).await?;
        let total = total(&rows)?;
        let more = rows.len() as i64 > limit;
        rows.truncate(limit as usize);
        let next = rows.last().filter(|_| more).map(|last| {
            let keys = 0..self.order.len();
            let keys = keys.map(|n| last.get(format!("sort_{n}").as_str()));
            Place(keys.collect(), last.get("id"))
        });
        Ok(Page { rows, total, next })
    }

    /// The value of a field, null where it is empty. Lists can be empty as well.
    fn value(&mut self, field: Known<'_>) -> String {
        let a = self.alias;
        let builtin = match field {
            Known::Own(field) => return self.own(field),
            Known::Builtin(b) => b,
        };
        let name = builtin.name;
        match name {
            "owner" | "project" | "creator" | "pipeline" | "stage" => {
                format!("{a}.{name}_id")
            }
            "last" | "contacted" => self.happened(name),
            "created" | "closed" => format!("{a}.{name}_at"),
            "stage_days" => {
                let now = self.bind(self.setup.now);
                format!(
                    "greatest(floor(extract(epoch FROM {now}::timestamptz-{a}.stage_since)/86400),0)::float8"
                )
            }
            "next_task" => self.next_task(),
            "contacts" if self.kind == CrmKind::Company => {
                let sql = format!(
                    "SELECT whose,count(*)::float8 AS value FROM contacts k,unnest(k.companies) whose
                     WHERE k.workspace_id=$1 AND k.companies<>'{{}}' AND k.archived_at IS NULL AND {} GROUP BY whose",
                    visible("k")
                );
                format!("coalesce({},0)", self.join("contacts_of", sql))
            }
            "open" | "won" => {
                let sql = format!(
                    "SELECT whose,max(cents)::float8 AS value FROM (SELECT whose,sum(d.cents) AS cents FROM deals d,unnest(d.companies) whose
                       WHERE d.workspace_id=$1 AND d.companies<>'{{}}' AND d.state='{name}' AND d.archived_at IS NULL AND {} GROUP BY whose,d.currency) s GROUP BY whose",
                    visible("d")
                );
                self.join(if name == "open" { "open_of" } else { "won_of" }, sql)
            }
            _ => match builtin.holds {
                Holds::Number | Holds::Money => format!("{a}.{name}::float8"),
                Holds::Text | Holds::Long | Holds::Mail | Holds::Phone | Holds::Link => {
                    format!("nullif({a}.{name},'')")
                }
                _ => format!("{a}.{name}"),
            },
        }
    }
    /// `sql` names a record in `whose` and has something for it in `value`.
    fn join(&mut self, name: &'static str, sql: String) -> String {
        if !self.joins.iter().any(|(known, _)| *known == name) {
            self.joins.push((name, sql));
        }
        format!("{name}.value")
    }
    /// When it was last, or when they heard from us, with all that belongs to a customer.
    fn happened(&mut self, name: &str) -> String {
        let a = self.alias;
        if self.kind == CrmKind::Deal {
            return format!("{a}.{name}_at");
        }
        self.join("kin", kin::dates(self.kind));
        format!("greatest({a}.{name}_at,kin.{name})")
    }
    /// The names of the firms or of the people of a deal.
    fn customer(&mut self, name: &'static str, table: &str) -> String {
        let sql = format!(
            "SELECT o.id AS whose,string_agg(r.name,E'\\n') AS value FROM deals o,unnest(o.{table}) one JOIN {table} r ON r.workspace_id=$1 AND r.id=one
             WHERE o.workspace_id=$1 AND o.{table}<>'{{}}' AND {} GROUP BY o.id",
            visible("r")
        );
        self.join(name, sql)
    }
    fn next_task(&mut self) -> String {
        self.join("next_task_of", kin::due(self.kind))
    }
    /// A value that does not fit the type is none, as in `rules`.
    fn own(&mut self, field: &Field) -> String {
        let key = self.bind(field.key.clone());
        let a = self.alias;
        let (raw, text) = (
            format!("{a}.fields->{key}::text"),
            format!("{a}.fields->>{key}::text"),
        );
        let is = |kind: &str, sql: &str| {
            format!("(CASE WHEN jsonb_typeof({raw})='{kind}' THEN {sql} END)")
        };
        let shaped = |shape: &str, cast: &str| {
            format!(
                "(CASE WHEN ({text}) ~ '^{shape}$' AND pg_input_is_valid({text},'{cast}') THEN ({text})::{cast} END)"
            )
        };
        const DAY: &str = "[0-9]{4}-[0-9]{2}-[0-9]{2}";
        match field.r#type {
            FieldType::Yesno => is("boolean", &format!("({text})::boolean")),
            FieldType::Number | FieldType::Money | FieldType::Percent => {
                is("number", &format!("({text})::float8"))
            }
            FieldType::Date => shaped(DAY, "date"),
            FieldType::Moment => shaped(
                &format!("{DAY}T([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]Z"),
                "timestamptz",
            ),
            FieldType::Person => shaped("[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}", "uuid"),
            FieldType::Choices => is(
                "array",
                &format!("ARRAY(SELECT jsonb_array_elements_text({raw}))"),
            ),
            _ => is("string", &format!("nullif({text},'')")),
        }
    }

    fn words(&mut self, plan: &Plan<'_>) {
        if plan.words.is_empty() {
            return;
        }
        let mut texts: Vec<String> = plan
            .searched
            .iter()
            .map(|field| match field.holds() {
                Holds::Texts => format!("array_to_string({},E'\\n')", self.value(*field)),
                _ => self.value(*field),
            })
            .collect();
        // Whoever looks for a deal knows its customer, and not always what the deal is called.
        if self.kind == CrmKind::Deal {
            texts.push(self.customer("firms_of", "companies"));
            texts.push(self.customer("people_of", "contacts"));
        }
        let all: Vec<String> = plan
            .words
            .iter()
            .map(|w| format!("%{}%", literal(w)))
            .collect();
        let all = self.bind(all);
        // A function takes a hundred values at most, and a team can have more fields of its own.
        let said = texts.iter().map(|t| format!("({t})::text"));
        let said = said.collect::<Vec<_>>().join(",");
        let said = fold(&format!("array_to_string(ARRAY[{said}],E'\\n')"));
        self.and(format!("{said} LIKE ALL({all}::text[])"));
    }
    /// Never null where `or_empty` would be true.
    fn test(&mut self, test: &Test<'_>) -> String {
        let value = self.value(test.field);
        let list = matches!(
            test.field.holds(),
            Holds::Texts | Holds::Choices | Holds::Many(_)
        );
        let there = match list {
            true => format!("coalesce(cardinality({value}),0)>0"),
            false => format!("({value}) IS NOT NULL"),
        };
        let asked = match &test.asks {
            Asks::Empty => return format!("NOT ({there})"),
            Asks::Filled if test.or_empty => return "true".into(),
            Asks::Filled => return there,
            asks => self.asked(&value, test.field.holds(), list, asks),
        };
        match test.or_empty {
            true => format!("({asked} OR NOT ({there}))"),
            false => format!("({there} AND {asked})"),
        }
    }
    fn asked(&mut self, value: &str, holds: Holds, list: bool, asks: &Asks) -> String {
        let turned = |not: bool, sql: String| if not { format!("NOT {sql}") } else { sql };
        let mut texts = |not: bool, how: &str, any: Vec<String>| {
            let any = self.bind(any);
            turned(
                not,
                match list {
                    true => format!(
                        "EXISTS(SELECT FROM unnest({value}) e WHERE {} {how} ANY({any}::text[]))",
                        fold("e")
                    ),
                    false => format!("({} {how} ANY({any}::text[]))", fold(value)),
                },
            )
        };
        match asks {
            Asks::Same { not, any } => return texts(*not, "=", any.clone()),
            Asks::Contains(any) => {
                let any = any.iter().map(|t| format!("%{}%", literal(t)));
                return texts(false, "LIKE", any.collect());
            }
            _ => {}
        }
        match asks {
            Asks::Number { not, any } => {
                let any = self.bind(any.clone());
                turned(*not, format!("({value}=ANY({any}::float8[]))"))
            }
            Asks::More(than) => format!("{value}>{}::float8", self.bind(*than)),
            Asks::Less(than) => format!("{value}<{}::float8", self.bind(*than)),
            Asks::Yesno(yes) => format!("{value}={}::boolean", self.bind(*yes)),
            Asks::Keys { not, any } => {
                let any = self.bind(any.clone());
                turned(*not, among(value, list, &any, "text"))
            }
            Asks::Ids { not, any } => {
                let any = self.bind(any.clone());
                turned(*not, among(value, list, &any, "uuid"))
            }
            Asks::Days { not, days } => {
                let within = self.within(value, holds == Holds::Moment, *days);
                turned(*not, format!("({within})"))
            }
            Asks::Empty | Asks::Filled | Asks::Same { .. } | Asks::Contains(_) => {
                unreachable!("answered before")
            }
        }
    }
    fn within(&mut self, value: &str, moment: bool, days: Range) -> String {
        let mut bounds = vec![];
        for (sign, day) in [(">=", days.from), ("<", days.to)] {
            let Some(day) = day else { continue };
            let day = self.bind(day);
            bounds.push(match moment {
                false => format!("{value}{sign}{day}::date"),
                true => {
                    let zone = self.bind(self.setup.zone.clone());
                    format!("{value}{sign}({day}::date::timestamp AT TIME ZONE {zone}::text)")
                }
            });
        }
        bounds.join(" AND ")
    }
    fn sorted(&mut self, field: Known<'_>) -> (String, &'static str) {
        let value = self.value(field);
        let place = |list: &str, of: &str| {
            (
                format!("array_position({list}::{of}[],{value})::float8"),
                "float8",
            )
        };
        let name = |what: Points, id: String| {
            let table = match what {
                Points::Person => "actors",
                Points::Company => "companies",
                Points::Contact => "contacts",
                Points::Deal => "deals",
                Points::Project => "projects",
                Points::Pipeline => "crm_pipelines",
                Points::Label | Points::Stage => "labels",
            };
            format!(
                "(SELECT nullif({},'') FROM {table} t WHERE t.workspace_id=$1 AND t.id={id})",
                fold("t.name")
            )
        };
        let text = |sql: String| (format!("({sql}) COLLATE \"C\""), "text");
        match field.holds() {
            Holds::Number | Holds::Money | Holds::Percent => (value, "float8"),
            Holds::Date => (value, "date"),
            Holds::Moment => (value, "timestamptz"),
            Holds::Yesno => (value, "boolean"),
            Holds::Choice | Holds::Choices => {
                let keys: Vec<String> = field.options().into_iter().map(Into::into).collect();
                let keys = self.bind(keys);
                place(&keys, "text")
            }
            Holds::One(Points::Stage) => {
                let ids: Vec<Id> = stages(&self.setup.pipelines).map(|s| s.id).collect();
                let ids = self.bind(ids);
                place(&ids, "uuid")
            }
            Holds::One(what) => text(name(what, value)),
            Holds::Many(what) => {
                let first = name(what, format!("({value})[1]"));
                text(match (self.kind, what) {
                    // Contacts from before there were companies only have what somebody wrote.
                    (CrmKind::Contact, Points::Company) => {
                        format!("coalesce({first},nullif({},''))", fold("k.company"))
                    }
                    _ => first,
                })
            }
            _ => text(fold(&value)),
        }
    }
}
fn among(value: &str, list: bool, any: &str, of: &str) -> String {
    match list {
        true => format!("({value} && {any}::{of}[])"),
        false => format!("({value}=ANY({any}::{of}[]))"),
    }
}
