//! The demo workspace of `design/approved.html`. Every name, number and key reference is invented.
use crate::model::*;
use crate::theme::Bead;
use chrono::{TimeDelta, Utc};
use zack_proto::access::{Access, Receiver, Stands, Thing, Way, What};
use zack_proto::{Id, Level};

mod crm;
pub(crate) mod time;

fn s(x: &str) -> String {
    x.into()
}
fn list(x: &[&str]) -> Vec<String> {
    x.iter().map(|x| s(x)).collect()
}
fn who(id: &str, name: &str, human: bool, short: &str) -> Who {
    Who {
        id: s(id),
        name: s(name),
        human,
        boss: if human { String::new() } else { s("leo") },
        short: s(short),
        gone: false,
        client: String::new(),
        admin: id == "leo",
        remote: None,
    }
}
fn ms(name: &str, date: &str, day: i32) -> Milestone {
    Milestone {
        id: format!("m-{}", name.to_lowercase().replace(' ', "-")),
        remote: None,
        name: s(name),
        date: s(date),
        day,
    }
}
fn agent(id: &str, state: AgentState, on: &str, machine: &str, wake: &str, access: &str) -> Agent {
    Agent {
        id: s(id),
        state,
        halted: None,
        on: s(on),
        machine: s(machine),
        wake: s(wake),
        access: s(access),
        target: None,
        session: Some(s(id)),
        heard: None,
        t3: None,
        moved: None,
        seen: None,
    }
}
fn view(name: &str, icon: &str, filter: Filter) -> SavedView {
    SavedView {
        id: s(name),
        name: s(name),
        icon: s(icon),
        private: false,
        owner: s("leo"),
        filter,
        shape: Shape::default(),
        kept: None,
        remote: None,
    }
}
fn stand(by: &str, at: &str, done: &str, next: &str, needs: &str) -> Option<Stand> {
    Some(Stand {
        by: s(by),
        at: s(at),
        done: s(done),
        next: s(next),
        needs: s(needs),
        ..Stand::default()
    })
}
fn opt(label: &str, note: &str, on: bool) -> Opt {
    Opt {
        label: s(label),
        sends: None,
        note: s(note),
        on,
        does: Does::Answer,
    }
}
fn quiet(id: &str, issue: &str, from: &str, at: &str, q: &str, text: &str) -> Quiet {
    Quiet {
        id: s(id),
        issue: s(issue),
        from: s(from),
        at: s(at),
        q: s(q),
        text: s(text),
        went: String::new(),
        line: String::new(),
        receipt: Receipt::None,
        made: None,
    }
}
fn fact(date: &str, text: &str, source: &str, superseded: Option<&str>) -> Fact {
    Fact {
        date: s(date),
        text: s(text),
        source: s(source),
        superseded: superseded.map(s),
    }
}
fn did(who: &str, text: &str, at: &str, undo: Option<Change>) -> Activity {
    Activity {
        who: s(who),
        text: s(text),
        at: s(at),
        undo,
        ..Activity::default()
    }
}
fn said(who: &str, text: &str, at: &str) -> Activity {
    Activity {
        who: s(who),
        text: s(text),
        at: s(at),
        say: true,
        ..Activity::default()
    }
}
#[allow(clippy::too_many_arguments)]
fn issue(
    id: &str,
    title: &str,
    stored: Stored,
    project: &str,
    prio: u8,
    who: &str,
    up: &str,
    desc: &str,
) -> Issue {
    Issue {
        project: s(project),
        prio,
        who: s(who),
        up: s(up),
        desc: s(desc),
        ..Issue::new(id, title, stored)
    }
}

/// The highest number given out so far. Approving the first draft makes Z-63.
pub const LAST_NUMBER: u32 = 62;

/// Who may use what in the sample workspace. Every name is invented.
pub fn access() -> Access {
    let now = Utc::now();
    let id = |n: u128| Id::from_u128(n);
    let ago = |minutes: i64| now - TimeDelta::minutes(minutes);
    // Half a minute more, so that the number stays the same for a while.
    let end = |minutes: i64| Some(now + TimeDelta::seconds(minutes * 60 + 30));
    let own = |agents| Receiver::Person {
        id: id(1),
        name: s("Leo"),
        agents,
        me: true,
    };
    let me = || own(true);
    let person = |n, name: &str| Receiver::Person {
        id: id(n),
        name: s(name),
        agents: false,
        me: false,
    };
    let agent = |n, name: &str| Receiver::Agent {
        id: id(n),
        name: s(name),
        of: s("Leo"),
    };
    let way = |n, to, level, until| Way {
        id: id(n),
        to,
        level,
        part: None,
        since: ago(20),
        until,
        issue: None,
        issue_key: None,
        used: None,
        ends: true,
        ending: false,
    };
    let thing = |kind, n, name: &str, about: &str, state, ways| Thing {
        kind,
        id: id(n),
        name: s(name),
        about: s(about),
        at: None,
        sealed: vec![],
        state,
        page: None,
        removable: kind == What::Machine,
        ways,
    };
    let own = |n| way(n, own(false), Level::Work, None);
    let agents = |n| {
        way(
            Thing::agents_way(id(n)).as_u128(),
            Receiver::Agents,
            Level::Work,
            None,
        )
    };
    let computer = |n, name: &str, about: &str, state, ways| Thing {
        at: Some(s(name)),
        ..thing(What::Machine, n, name, about, state, ways)
    };
    use Level::{Look, Work};
    Access {
        things: vec![
            computer(
                100,
                "MacBook Pro",
                "macOS",
                Stands::On,
                vec![own(100), way(120, person(3, "Jonas"), Look, end(95))],
            ),
            computer(
                110,
                t!("demo.mac_studio"),
                "macOS",
                Stands::On,
                vec![own(110), agents(110)],
            ),
            computer(
                102,
                "hetzner-01",
                "Linux, as administrator",
                Stands::Off,
                vec![own(102)],
            ),
            Thing {
                page: Some(s("/tools/railway")),
                ..thing(
                    What::Service,
                    200,
                    "Railway",
                    t!("demo.runs_the_shop"),
                    Stands::On,
                    vec![
                        way(220, Receiver::Admins, Look, None),
                        Way {
                            part: Some(s("staging")),
                            issue: Some(42),
                            issue_key: None,
                            used: Some(ago(3)),
                            ..way(221, agent(5, "codex-hetzner"), Work, end(47))
                        },
                    ],
                )
            },
            Thing {
                page: Some(s("/tools/github")),
                ..thing(
                    What::Service,
                    201,
                    "GitHub",
                    t!("demo.code_and_pull_requests"),
                    Stands::On,
                    vec![way(222, Receiver::Everyone, Work, None)],
                )
            },
            thing(
                What::Shelf,
                300,
                t!("demo.contracts"),
                t!("demo.on_the_mac_studio"),
                Stands::On,
                vec![way(320, person(2, "Mara"), Look, end(3 * 24 * 60))],
            ),
            Thing {
                page: Some(s("/help/400")),
                ..thing(
                    What::Visit,
                    400,
                    t!("demo.bakery_winkler"),
                    "",
                    Stands::On,
                    vec![way(400, me(), Look, end(25))],
                )
            },
        ],
    }
}
/// How a grant is called on the page Access.
pub fn key_id(lease: &str) -> Id {
    let made = |all: u128, b: u8| all.wrapping_mul(257).wrapping_add(b.into());
    let named = || Id::from_u128(lease.bytes().fold(1, made));
    lease.parse().unwrap_or_else(|_| named())
}
/// The keys that are open in the sample. Elsewhere the server says it.
pub fn keys(db: &Db) -> Vec<Thing> {
    let now = db.now();
    let open = db.leases.iter().filter(|l| l.open(now)).map(|l| {
        let id = key_id(&l.id);
        let left = TimeDelta::seconds(l.left(now) * 60 + 30);
        let way = Way {
            id,
            to: Receiver::Agent {
                id: key_id(&l.who),
                name: l.who.clone(),
                of: s("Leo"),
            },
            level: Level::Work,
            part: None,
            since: now,
            until: l.until.or(Some(now + left)),
            issue: None,
            issue_key: None,
            used: None,
            ends: true,
            ending: false,
        };
        let names = l
            .key
            .split(", ")
            .map(|k| format!("{}/{k}", l.from.to_lowercase()));
        Thing {
            kind: What::Key,
            id,
            name: names.collect::<Vec<_>>().join(", "),
            about: String::new(),
            at: Some(l.machine.clone()),
            sealed: vec![],
            state: Stands::On,
            page: None,
            removable: false,
            ways: vec![way],
        }
    });
    open.collect()
}
pub fn db() -> Db {
    let mut db = Db {
        archived: vec![].into(),
        off: vec![],
        older: false,
        additions: zack_proto::knows(),
        crm: false,
        days: DaysOf::default(),
        companies: vec![].into(),
        deals: vec![].into(),
        notes: crm::pilot().into_iter().map(Arc::new).collect(),
        pipelines: vec![].into(),
        fields: vec![].into(),
        crm_settings: vec![].into(),
        customers_away: vec![].into(),
        looked: Looked::default(),
        work: vec![].into(),
        worth: vec![].into(),
        closed: vec![].into(),
        me: s("leo"),
        who: people().into(),
        projects: projects().into(),
        agents: agents().into(),
        issues: issues().into_iter().map(Arc::new).collect(),
        inbox: inbox().into(),
        snoozed: vec![].into(),
        elsewhere: vec![].into(),
        quiet: vec![
            quiet(
                "q1",
                "Z-43",
                "claude-macbook",
                "3h",
                t!("demo.finished_store_webhook_events_before"),
                t!("demo.pr_316_is_merged_events"),
            ),
            quiet(
                "q2",
                "Z-59",
                "jonas",
                "3h",
                t!("demo.jonas_commented_on_the_price"),
                t!("demo.yearly_prices_go_in_a"),
            ),
            quiet(
                "q3",
                "Z-53",
                "opencode-studio",
                "5h",
                t!("demo.cold_start_is_down_to"),
                t!("demo.down_from_910_ms_schema"),
            ),
            quiet(
                "q4",
                "Z-50",
                "mara",
                "1d",
                t!("demo.mara_assigned_you_backups_to"),
                t!("demo.no_date_set"),
            ),
        ]
        .into(),
        vault: vec![
            Collection {
                name: s(t!("demo.payments")),
                open_to: vec![s("leo"), s("claude-macbook"), s("codex-hetzner")],
                last: s("claude-macbook"),
                keys: vec![
                    (
                        s("STRIPE_RESTRICTED_KEY"),
                        s(t!("demo.live_webhooks_and_charges_read")),
                    ),
                    (s("STRIPE_TEST_KEY"), s(t!("demo.test_mode"))),
                    (s("LEDGER_SIGNING_KEY"), s(t!("demo.signs_exports"))),
                ],
            },
            Collection {
                name: s(t!("demo.deploy")),
                open_to: vec![s("leo"), s("opencode-studio"), s("hermes-fra")],
                last: s("opencode-studio"),
                keys: vec![
                    (s("CLOUDFLARE_API_TOKEN"), s(t!("demo.pages_edit"))),
                    (s("NEON_BRANCH_KEY"), s(t!("demo.branches_create"))),
                    (s("SENTRY_AUTH_TOKEN"), s(t!("demo.releases_write"))),
                    (s("GITHUB_APP_KEY"), s(t!("demo.checks_write"))),
                ],
            },
            Collection {
                name: s(t!("demo.mail")),
                open_to: vec![s("mara")],
                last: s(""),
                keys: vec![(s("POSTMARK_SERVER_TOKEN"), s(t!("demo.send_only")))],
            },
        ]
        .into(),
        leases: vec![
            Lease {
                id: s("l1"),
                key: s("GITHUB_APP_KEY"),
                who: s("opencode-studio"),
                machine: s(t!("demo.mac_studio")),
                min: 134,
                from: s(t!("demo.deploy")),
                given: Some(480),
                ..Lease::default()
            },
            Lease {
                id: s("l2"),
                key: s("STRIPE_TEST_KEY"),
                who: s("claude-macbook"),
                machine: s(t!("demo.macbook_pro")),
                min: 47,
                from: s(t!("demo.payments")),
                given: Some(60),
                ..Lease::default()
            },
        ]
        .into(),
        handed: vec![],
        leases_read: true,
        label_ids: Default::default(),
        views: vec![
            view(
                t!("demo.agent_drafts"),
                "bolt",
                Filter {
                    draft: true,
                    ..Filter::default()
                },
            ),
            view(
                t!("demo.checkout_agents"),
                "project",
                Filter {
                    project: vec![s("checkout")],
                    agent: Some(true),
                    ..Filter::default()
                },
            ),
            view(
                t!("demo.high_and_urgent"),
                "signal",
                Filter {
                    prio: Filter::HIGH.into(),
                    ..Filter::default()
                },
            ),
        ]
        .into(),
        pages: pages().into_iter().map(Arc::new).collect(),
        contacts: contacts().into_iter().map(Arc::new).collect(),
        timeline: Timeline {
            start: chrono::NaiveDate::from_ymd_opt(2026, 11, 1).unwrap_or_default(),
            today: 56,
        },
        labels: LABELS
            .map(|name| Label {
                id: s(name),
                name: s(name),
                remote: None,
            })
            .to_vec()
            .into(),
        cycles: vec![
            cycle(
                "c-26",
                t!("demo.cycle_26"),
                t!("demo.dec_7_to_dec_20"),
                [36, 49],
            ),
            cycle(
                "c-27",
                t!("demo.cycle_27"),
                t!("demo.dec_21_to_jan_3"),
                [50, 63],
            ),
            cycle(
                "c-28",
                t!("linear-lists.cycle_28"),
                t!("linear-edit.jan_4_to_jan_17"),
                [64, 77],
            ),
        ]
        .into(),
        // Filled by `derive`.
        cycle: None,
        in_cycle: Default::default(),
        clock: Clock::default(),
    };
    for i in db.issues.iter_mut().map(Arc::make_mut) {
        i.creator = s(if i.draft { &i.who } else { "leo" });
        i.sided = i.side == Side::Sales;
        i.cycle = match i.id.as_str() {
            _ if i.draft => String::new(),
            "Z-57" | "Z-62" => String::new(),
            "Z-35" | "Z-36" => s("c-26"),
            _ => s("c-27"),
        };
    }
    for (above, below) in [("Z-42", "Z-43"), ("Z-42", "Z-48")] {
        if let Some(i) = db.issue_mut(below) {
            i.parent = s(above);
        }
    }
    for (id, milestone) in [
        ("Z-42", "m-webhooks-verified"),
        ("Z-58", "m-pilot-with-3-shops"),
        ("Z-40", "m-undo-an-import"),
        ("Z-55", "m-offline-edits"),
    ] {
        if let Some(i) = db.issue_mut(id) {
            i.milestone = s(milestone);
        }
    }
    let today = db.timeline.date(db.timeline.today);
    time::fill(&mut db, zack_proto::phrase::monday(today));
    if let Some(i) = db.issue_mut("Z-58") {
        i.due = Some(Due {
            label: s("Dec 30"),
            day: 59,
        });
    }
    crm::fill(&mut db);
    db.derive();
    db
}

/// The shops of the pilot. Every address ends in a domain that belongs to nobody.
fn contacts() -> Vec<Contact> {
    let one = |id: &str, name: &str, company: &str, owner: &str| Contact {
        project: s("checkout"),
        company: s(company),
        email: format!("{id}@example.com"),
        owner: s(owner),
        creator: s("leo"),
        ..Contact::new(id, name)
    };
    let (vogt, keller) = (t!("demo.vogt_flowers"), t!("demo.keller_coffee_gmbh"));
    let (marin, ott, roth) = (
        t!("demo.marin_books"),
        t!("demo.ott_bikes"),
        t!("demo.roth_sons"),
    );
    vec![
        Contact {
            phone: s("+49 30 5550 142"),
            ..one("lena", t!("demo.lena_vogt"), vogt, "mara")
        },
        one("tom", t!("demo.tom_keller"), keller, "jonas"),
        one("sofia", t!("demo.sofia_marin"), marin, "leo"),
        one("studio", t!("demo.studio_falk"), "", ""),
        one("paul", t!("demo.paul_ott"), ott, "leo"),
        one("nina", t!("demo.nina_roth"), roth, "mara"),
    ]
}

fn people() -> Vec<Who> {
    vec![
        who("leo", t!("demo.leo"), true, "L"),
        who("mara", t!("demo.mara"), true, "M"),
        who("jonas", t!("demo.jonas"), true, "J"),
        who("aylin", t!("demo.aylin"), true, "A"),
        who("claude-macbook", "claude-macbook", false, "cl"),
        who("codex-hetzner", "codex-hetzner", false, "cx"),
        who("hermes-fra", "hermes-fra", false, "he"),
        who("codex-mini", "codex-mini", false, "mi"),
        who("opencode-studio", "opencode-studio", false, "oc"),
        Who {
            boss: s("mara"),
            ..who("claude-mara", "claude-mara", false, "ma")
        },
    ]
}

const LABELS: [&str; 11] = [
    "backend", "ci", "data", "design", "launch", "perf", "pilot", "security", "support", "sync",
    "website",
];
fn cycle(id: &str, name: &str, dates: &str, [from, to]: [i32; 2]) -> Cycle {
    Cycle {
        id: s(id),
        project: String::new(),
        from,
        to,
        remote: None,
        name: s(name),
        dates: s(dates),
    }
}

fn projects() -> Vec<Project> {
    vec![
        Project {
            prefix: None,
            id: s("checkout"),
            name: s(t!("demo.checkout")),
            bead: Bead::Tide,
            health: Health::Risk,
            lead: s("jonas"),
            target: s("Jan 30"),
            goal: s(t!("demo.take_card_payments_in_germany")),
            product: true,
            from: 9,
            to: Some(90),
            ms: vec![
                ms(t!("demo.webhooks_verified"), "Dec 30", 59),
                ms(t!("demo.pilot_with_3_shops"), "Jan 14", 74),
                ms(t!("demo.launch"), "Jan 30", 90),
            ],
            tier: s("produkt"),
            started: true,
            undated: vec![],
            remote: None,
        },
        Project {
            prefix: None,
            id: s("importer"),
            name: s(t!("demo.importer")),
            bead: Bead::Moss,
            health: Health::On,
            lead: s("aylin"),
            target: s("Jan 9"),
            goal: s(t!("demo.bring_contacts_over_from_any")),
            product: false,
            from: 0,
            to: Some(69),
            ms: vec![
                ms(t!("demo.50_000_rows"), "Dec 18", 47),
                ms(t!("demo.undo_an_import"), "Jan 9", 69),
            ],
            tier: s("firma"),
            started: true,
            undated: vec![],
            remote: None,
        },
        Project {
            prefix: None,
            id: s("mobile"),
            name: s(t!("demo.mobile_app")),
            bead: Bead::Plum,
            health: Health::On,
            lead: s("mara"),
            target: s("Mar 13"),
            goal: s(t!("demo.answer_blockers_from_the_phone")),
            product: false,
            from: 44,
            to: Some(132),
            ms: vec![
                ms(t!("demo.offline_edits"), "Jan 23", 83),
                ms(t!("demo.testflight"), "Feb 20", 111),
            ],
            tier: s("firma"),
            started: true,
            undated: vec![],
            remote: None,
        },
        Project {
            prefix: None,
            id: s("infra"),
            name: s(t!("demo.infra")),
            bead: Bead::Slate,
            health: Health::Off,
            lead: s("leo"),
            target: s("Dec 19"),
            goal: s(t!("demo.previews_for_every_pull_request")),
            product: false,
            from: 14,
            to: Some(48),
            ms: vec![ms(t!("demo.previews"), "Dec 19", 48)],
            tier: s("firma"),
            started: true,
            undated: vec![],
            remote: None,
        },
    ]
}

fn agents() -> Vec<Agent> {
    vec![
        agent(
            "codex-hetzner",
            AgentState::Waiting,
            "Z-42",
            "hetzner-01",
            t!("demo.instantly"),
            t!("demo.issues_payments"),
        ),
        agent(
            "codex-mini",
            AgentState::Waiting,
            "Z-38",
            t!("demo.mac_mini"),
            t!("demo.instantly"),
            t!("demo.issues_wiki"),
        ),
        agent(
            "hermes-fra",
            AgentState::Waiting,
            "Z-49",
            "vps-fra-2",
            t!("demo.every_5_minutes"),
            t!("demo.issues_deploy"),
        ),
        agent(
            "claude-macbook",
            AgentState::HandingOff,
            "Z-42",
            t!("demo.macbook_pro"),
            t!("demo.instantly"),
            t!("demo.issues_wiki_payments"),
        ),
        agent(
            "opencode-studio",
            AgentState::Working,
            "Z-53",
            t!("demo.mac_studio"),
            t!("demo.instantly"),
            t!("demo.issues"),
        ),
        agent(
            "claude-mara",
            AgentState::Working,
            "Z-45",
            t!("demo.macbook_air"),
            t!("demo.on_assignment"),
            t!("demo.issues_wiki"),
        ),
    ]
}

fn issues() -> Vec<Issue> {
    vec![
        Issue {
            labels: list(&["backend"]),
            pr: Some((318, PrState::Draft)),
            subs: list(&["Z-43", "Z-48"]),
            blocks: list(&["Z-44", "Z-46"]),
            stand: stand(
                "claude-macbook",
                "4m",
                t!("demo.signature_check_written_12_tests"),
                t!("demo.run_it_against_live_events"),
                "STRIPE_RESTRICTED_KEY",
            ),
            act: vec![
                did(
                    "claude-macbook",
                    t!("demo.asks_to_hand_over_to"),
                    "4m",
                    None,
                ),
                did(
                    "claude-macbook",
                    t!("demo.changed_priority_from_high_to"),
                    "9m",
                    Some(Change::Priority(3)),
                ),
                said("mara", t!("demo.test_with_a_replayed_event"), "1h"),
                did("claude-macbook", t!("demo.linked_pr_318"), "2h", None),
            ],
            ..issue(
                "Z-42",
                t!("demo.verify_stripe_webhook_signatures"),
                Stored::InProgress,
                "checkout",
                4,
                "claude-macbook",
                "4m",
                t!("demo.reject_every_webhook_whose_signature"),
            )
        },
        Issue {
            labels: list(&["data"]),
            blocks: list(&["Z-40"]),
            stand: stand(
                "codex-mini",
                "22m",
                t!("demo.matching_by_email_1_284"),
                t!("demo.build_the_chosen_rule"),
                t!("demo.your_decision"),
            ),
            act: vec![
                did("codex-mini", t!("demo.asks_what_to_do_with"), "22m", None),
                said("aylin", t!("demo.most_shops_export_from_two"), "3h"),
            ],
            ..issue(
                "Z-38",
                t!("demo.handle_duplicate_contacts_in_csv"),
                Stored::InProgress,
                "importer",
                3,
                "codex-mini",
                "22m",
                t!("demo.decide_what_happens_when_an"),
            )
        },
        Issue {
            labels: list(&["ci"]),
            stand: stand(
                "hermes-fra",
                "41m",
                t!("demo.workflow_and_teardown_script"),
                t!("demo.first_real_deploy"),
                t!("demo.3_deploy_keys"),
            ),
            ..issue(
                "Z-49",
                t!("demo.deploy_a_preview_for_every"),
                Stored::InProgress,
                "infra",
                3,
                "hermes-fra",
                "41m",
                t!("demo.each_pull_request_gets_its"),
            )
        },
        Issue {
            labels: list(&["launch"]),
            side: Side::Sales,
            ..issue(
                "Z-61",
                t!("demo.choose_the_launch_regions"),
                Stored::InProgress,
                "checkout",
                2,
                "mara",
                "2h",
                t!("demo.tax_setup_takes_about_two"),
            )
        },
        Issue {
            labels: list(&["design"]),
            pr: Some((321, PrState::Open)),
            stand: stand(
                "claude-mara",
                "6m",
                t!("demo.layout_for_7_and_19"),
                t!("demo.mixed_rate_receipts"),
                "",
            ),
            act: vec![
                did("claude-mara", t!("demo.opened_pr_321"), "6m", None),
                did(
                    "claude-mara",
                    t!("demo.changed_status_from_todo_to"),
                    "1h",
                    Some(Change::Status(Stored::Todo)),
                ),
            ],
            ..issue(
                "Z-45",
                t!("demo.show_vat_per_line_on"),
                Stored::InProgress,
                "checkout",
                3,
                "claude-mara",
                "6m",
                t!("demo.receipts_list_the_rate_and"),
            )
        },
        Issue {
            labels: list(&["perf"]),
            pr: Some((324, PrState::Open)),
            stand: stand(
                "opencode-studio",
                "11m",
                t!("demo.fonts_load_lazily_now_560"),
                t!("demo.move_schema_checks_out_of"),
                "",
            ),
            ..issue(
                "Z-53",
                t!("demo.cut_cold_start_below_400"),
                Stored::InProgress,
                "infra",
                3,
                "opencode-studio",
                "11m",
                t!("demo.measured_910_ms_on_hetzner"),
            )
        },
        issue(
            "Z-39",
            t!("demo.map_unknown_columns_by_hand"),
            Stored::InProgress,
            "importer",
            2,
            "aylin",
            "1h",
            t!("demo.columns_we_cannot_match_get"),
        ),
        Issue {
            labels: list(&["sync"]),
            ..issue(
                "Z-55",
                t!("demo.queue_edits_while_offline"),
                Stored::InProgress,
                "mobile",
                3,
                "mara",
                "2h",
                t!("demo.edits_apply_locally_and_send"),
            )
        },
        Issue {
            labels: list(&["website"]),
            side: Side::Sales,
            ..issue(
                "Z-59",
                t!("demo.put_all_prices_in_one"),
                Stored::InProgress,
                "checkout",
                2,
                "jonas",
                "3h",
                t!("demo.one_table_replaces_the_three"),
            )
        },
        issue(
            "Z-52",
            t!("demo.write_release_notes_for_2"),
            Stored::InProgress,
            "infra",
            1,
            "leo",
            "5h",
            t!("demo.what_changed_for_people_not"),
        ),
        Issue {
            labels: list(&["backend"]),
            ..issue(
                "Z-44",
                t!("demo.retry_failed_payments_for_72"),
                Stored::Todo,
                "checkout",
                3,
                "claude-macbook",
                "1d",
                t!("demo.retry_after_1_24_and"),
            )
        },
        issue(
            "Z-40",
            t!("demo.undo_a_finished_import"),
            Stored::Todo,
            "importer",
            2,
            "codex-mini",
            "1d",
            t!("demo.one_button_puts_every_imported"),
        ),
        issue(
            "Z-46",
            t!("demo.email_the_receipt_after_payment"),
            Stored::Todo,
            "checkout",
            2,
            "jonas",
            "1d",
            t!("demo.pdf_attached_sent_within_a"),
        ),
        Issue {
            labels: list(&["pilot"]),
            side: Side::Sales,
            ..issue(
                "Z-58",
                t!("demo.ask_three_pilot_shops_for"),
                Stored::Todo,
                "checkout",
                3,
                "leo",
                "1d",
                t!("demo.bakery_bike_shop_bookshop_20"),
            )
        },
        issue(
            "Z-56",
            t!("demo.send_push_notifications_for_blockers"),
            Stored::Todo,
            "mobile",
            2,
            "leo",
            "2d",
            t!("demo.a_phone_buzzes_when_somebody"),
        ),
        issue(
            "Z-50",
            t!("demo.move_backups_to_object_storage"),
            Stored::Todo,
            "infra",
            3,
            "leo",
            "2d",
            t!("demo.nightly_encrypted_restore_tested_every"),
        ),
        Issue {
            labels: list(&["security"]),
            draft: true,
            ..issue(
                "draft-1",
                t!("demo.rotate_database_passwords_every_90"),
                Stored::Todo,
                "infra",
                2,
                "hermes-fra",
                "3h",
                t!("demo.the_current_passwords_are_214"),
            )
        },
        Issue {
            labels: list(&["security"]),
            side: Side::Sales,
            draft: true,
            ..issue(
                "draft-2",
                t!("demo.answer_the_buyer_security_questionnaire"),
                Stored::Todo,
                "checkout",
                1,
                "claude-macbook",
                "6h",
                t!("demo.11_of_14_questions_can"),
            )
        },
        issue(
            "Z-48",
            t!("demo.alert_when_a_signature_check"),
            Stored::Todo,
            "checkout",
            2,
            "codex-hetzner",
            "1d",
            t!("demo.post_to_the_issue_no"),
        ),
        issue(
            "Z-57",
            t!("demo.approve_keys_with_face_id"),
            Stored::Backlog,
            "mobile",
            1,
            "mara",
            "4d",
            t!("demo.face_id_replaces_the_click"),
        ),
        Issue {
            labels: list(&["support"]),
            ..issue(
                "Z-62",
                t!("demo.keep_the_original_file_name"),
                Stored::Backlog,
                "importer",
                1,
                "aylin",
                "5d",
                t!("demo.support_can_then_trace_a"),
            )
        },
        Issue {
            pr: Some((316, PrState::Merged)),
            ..issue(
                "Z-43",
                t!("demo.store_webhook_events_before_processing"),
                Stored::Done,
                "checkout",
                3,
                "claude-macbook",
                "3h",
                t!("demo.events_are_written_first_and"),
            )
        },
        Issue {
            pr: Some((309, PrState::Merged)),
            ..issue(
                "Z-35",
                t!("demo.import_50_000_rows_without"),
                Stored::Done,
                "importer",
                3,
                "codex-mini",
                "2d",
                t!("demo.rows_are_handled_in_batches"),
            )
        },
        issue(
            "Z-36",
            t!("demo.detect_the_file_encoding"),
            Stored::Done,
            "importer",
            2,
            "aylin",
            "3d",
            t!("demo.utf_8_windows_1252_and"),
        ),
        issue(
            "Z-47",
            t!("demo.remove_unused_payment_columns"),
            Stored::Done,
            "checkout",
            1,
            "jonas",
            "4d",
            t!("demo.four_columns_no_reads_in"),
        ),
    ]
}

fn inbox() -> Vec<Ask> {
    vec![
        Ask {
            pick: Default::default(),
            files: vec![],
            facts: vec![],
            minutes: None,
            id: s("i1"),
            issue: s("Z-42"),
            kind: AskKind::Handoff,
            from: s("claude-macbook"),
            to: s("codex-hetzner"),
            asked: s("leo"),
            at: s("4m"),
            q: s(t!("demo.hand_stripe_webhooks_to_codex")),
            cx: s(t!("demo.the_endpoint_needs_a_public")),
            key: s("STRIPE_RESTRICTED_KEY"),
            collection: s(t!("demo.payments")),
            suggested: None,
            opts: vec![
                opt(
                    t!("demo.release_with_key"),
                    t!("demo.codex_hetzner_starts_now"),
                    false,
                ),
                opt(
                    t!("demo.release_without_key"),
                    t!("demo.it_stops_again_at_the"),
                    false,
                ),
                opt(
                    t!("demo.keep_it_with_claude_macbook"),
                    t!("demo.fixtures_only_no_live_events"),
                    false,
                ),
            ],
            keys: vec![KeyAsk {
                name: s("payments/STRIPE_RESTRICTED_KEY"),
                right: s(t!("demo.codex_can_call_stripe")),
                on: true,
            }],
            remote: None,
            target: None,
        },
        Ask {
            pick: Default::default(),
            files: vec![],
            facts: vec![],
            minutes: None,
            id: s("i2"),
            issue: s("Z-38"),
            kind: AskKind::Single,
            from: s("codex-mini"),
            to: s(""),
            asked: s("leo"),
            at: s("22m"),
            q: s(t!("demo.what_should_happen_to_contacts")),
            cx: s(t!("demo.1_284_of_9_610")),
            key: s(""),
            collection: s(""),
            suggested: None,
            opts: vec![
                opt(
                    t!("demo.merge_and_keep_the_newest"),
                    t!("demo.1_284_contacts_updated"),
                    false,
                ),
                opt(
                    t!("demo.skip_rows_that_already_exist"),
                    t!("demo.8_326_contacts_added"),
                    false,
                ),
                opt(
                    t!("demo.import_them_as_separate_contacts"),
                    t!("demo.1_284_duplicates_to_clean"),
                    false,
                ),
            ],
            keys: vec![],
            remote: None,
            target: None,
        },
        Ask {
            pick: Default::default(),
            files: vec![],
            facts: vec![],
            minutes: None,
            id: s("i3"),
            issue: s("Z-49"),
            kind: AskKind::Keys,
            from: s("hermes-fra"),
            to: s(""),
            asked: s("leo"),
            at: s("41m"),
            q: s(t!("demo.give_hermes_fra_the_preview")),
            cx: s(t!("demo.it_uses_them_for_the")),
            key: s(""),
            collection: s(""),
            suggested: None,
            opts: vec![
                opt(t!("actions.approve"), "", false),
                opt(t!("demo.decline"), "", false),
            ],
            keys: vec![
                KeyAsk {
                    name: s("deploy/CLOUDFLARE_API_TOKEN"),
                    right: s(t!("demo.hermes_can_call_cloudflare")),
                    on: true,
                },
                KeyAsk {
                    name: s("deploy/NEON_BRANCH_KEY"),
                    right: s(t!("demo.hermes_receives_the_key")),
                    on: true,
                },
                KeyAsk {
                    name: s("deploy/SENTRY_AUTH_TOKEN"),
                    right: s(t!("demo.hermes_receives_the_key")),
                    on: true,
                },
            ],
            remote: None,
            target: None,
        },
        Ask {
            pick: Default::default(),
            files: vec![],
            facts: vec![],
            minutes: None,
            id: s("i4"),
            issue: s("Z-61"),
            kind: AskKind::Multi,
            from: s("mara"),
            to: s(""),
            asked: s("leo"),
            at: s("2h"),
            q: s(t!("demo.which_regions_go_live_on")),
            cx: s(t!("demo.germany_and_austria_share_one")),
            key: s(""),
            collection: s(""),
            suggested: None,
            opts: vec![
                opt(t!("demo.germany"), t!("demo.ready"), true),
                opt(t!("demo.austria"), t!("demo.ready"), true),
                opt(t!("demo.switzerland"), t!("demo.2_days"), false),
                opt(t!("demo.netherlands"), t!("demo.2_days"), false),
            ],
            keys: vec![],
            remote: None,
            target: None,
        },
    ]
}

/// Source of the flow on the Payments page.
fn pages() -> Vec<Page> {
    vec![
        Page {
            id: s("payments"),
            name: s(t!("demo.payments")),
            parent: None,
            editor: s(t!("demo.claude_macbook_3h_ago")),
            md: [
                t!("demo.shops_take_cards_directly_in"),
                t!("demo.flow"),
                t!("demo.page_payments"),
            ]
            .concat(),
            facts: vec![
                fact(
                    "Dec 27",
                    t!("demo.webhooks_are_stored_before_they"),
                    "PR #316",
                    None,
                ),
                fact(
                    "Dec 22",
                    t!("demo.failed_payments_retry_after_1"),
                    t!("demo.comment_on_z_44_jonas"),
                    None,
                ),
                fact(
                    "Dec 15",
                    t!("demo.stripe_is_the_only_provider"),
                    t!("demo.meeting_dec_15"),
                    None,
                ),
                fact(
                    "Dec 4",
                    t!("demo.launch_on_january_16"),
                    t!("demo.meeting_dec_4"),
                    Some("Dec 18"),
                ),
                fact(
                    "Dec 18",
                    t!("demo.launch_on_january_30"),
                    t!("demo.meeting_dec_18"),
                    None,
                ),
                fact(
                    "Nov 28",
                    t!("demo.support_paypal_at_launch"),
                    t!("demo.issue_z_12"),
                    Some("Dec 15"),
                ),
            ],
            back: list(&["webhooks", "refunds", "regions"]),
            ..Page::default()
        },
        Page {
            id: s("webhooks"),
            name: s(t!("demo.stripe_webhooks")),
            parent: Some(s("payments")),
            part_of: Some(s("payments")),
            editor: s(t!("demo.claude_macbook_4m_ago")),
            md: s(t!("demo.page_webhooks")),
            facts: vec![
                fact(
                    "Dec 27",
                    t!("demo.signatures_older_than_5_minutes"),
                    t!("demo.claude_macbook_z_42"),
                    None,
                ),
                fact("Dec 20", t!("demo.the_body_must_stay_raw"), "PR #311", None),
            ],
            back: list(&["payments"]),
            ..Page::default()
        },
        Page {
            id: s("refunds"),
            name: s(t!("demo.refund_policy")),
            parent: Some(s("payments")),
            part_of: Some(s("payments")),
            editor: s(t!("demo.jonas_6d_ago")),
            md: s(t!("demo.full_refunds_within_14_days")),
            facts: vec![
                fact(
                    "Dec 21",
                    t!("demo.14_days_full_refund"),
                    t!("demo.jonas_edited_here"),
                    None,
                ),
                fact(
                    "Dec 1",
                    t!("demo.30_days_full_refund"),
                    t!("demo.meeting_dec_1"),
                    Some("Dec 21"),
                ),
            ],
            back: list(&["payments"]),
            ..Page::default()
        },
        Page {
            id: s("import"),
            name: s(t!("demo.contact_import")),
            parent: None,
            editor: s(t!("demo.codex_mini_2d_ago")),
            md: s(t!("demo.page_import")),
            facts: vec![
                fact("Dec 25", t!("demo.50_000_rows_import_in"), "PR #309", None),
                fact(
                    "Dec 3",
                    t!("demo.skip_rows_that_already_exist"),
                    t!("demo.meeting_dec_3"),
                    None,
                ),
            ],
            back: list(&[]),
            ..Page::default()
        },
        Page {
            id: s("regions"),
            name: s(t!("demo.launch_regions")),
            parent: None,
            editor: s(t!("demo.mara_2h_ago")),
            md: s(t!("demo.page_regions")),
            facts: vec![fact(
                "Dec 18",
                t!("demo.tax_setup_takes_two_days"),
                t!("demo.mara_edited_here"),
                None,
            )],
            back: list(&[]),
            ..Page::default()
        },
        Page {
            id: s("release"),
            name: s(t!("demo.release_runbook")),
            parent: None,
            editor: s(t!("demo.opencode_studio_5d_ago")),
            md: s(t!("demo.merge_to_main_wait_for")),
            facts: vec![fact(
                "Dec 22",
                t!("demo.tags_deploy_merges_do_not"),
                "PR #305",
                None,
            )],
            back: list(&[]),
            ..Page::default()
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_matches_the_contract() {
        let d = db();
        assert_eq!(
            (
                d.issues.len(),
                d.projects.len(),
                d.agents.len(),
                d.inbox.len()
            ),
            (54, 4, 6, 4)
        );
        // These are the next steps with customers.
        assert_eq!(d.issues.iter().filter(|i| i.task.is_some()).count(), 29);
        assert_eq!(d.issues.iter().filter(|i| i.draft).count(), 2);
        let count = |s| d.issues.iter().filter(|i| i.st == s).count();
        assert_eq!(St::ORDER.map(count), [4, 6, 3, 35, 2, 4]);
        assert_eq!(
            d.issue("Z-46").unwrap().st,
            St::Blocked,
            "Z-42 blocks it, so it cannot show Todo"
        );
        let f = &d.page("payments").unwrap().facts;
        assert!(
            f.iter()
                .any(|f| f.text == "Launch on January 16"
                    && f.superseded.as_deref() == Some("Dec 18"))
        );
        assert_eq!((d.waiting().count(), d.working().count()), (3, 2));
    }
}
