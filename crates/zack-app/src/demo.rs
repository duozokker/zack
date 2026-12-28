//! The demo workspace of `design/approved.html`. Every name, number and key reference is invented.
use crate::model::*;
use crate::theme::Bead;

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
        boss: String::new(),
        short: s(short),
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
        on: s(on),
        machine: s(machine),
        wake: s(wake),
        access: s(access),
        target: None,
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
        note: s(note),
        on,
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
        receipt: Receipt::None,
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

/// Noon of the day the sample data stands still at, in unix seconds.
const NOW: i64 = 1_798_372_800;
/// "3h" in seconds.
fn age(up: &str) -> i64 {
    let unit = match up.chars().last() {
        Some('m') => 60,
        Some('h') => 3_600,
        Some('d') => 86_400,
        _ => return 0,
    };
    up[..up.len() - 1].parse::<i64>().unwrap_or(0) * unit
}

pub fn db() -> Db {
    let mut db = Db {
        me: s("leo"),
        who: people(),
        projects: projects(),
        agents: agents(),
        issues: issues(),
        labels: vec![],
        stamp: Stamp::default(),
        inbox: inbox(),
        snoozed: vec![],
        quiet: vec![
            quiet(
                "q1",
                "Z-43",
                "claude-macbook",
                "3h",
                "Finished: store webhook events before processing",
                "PR #316 is merged. Events are written first and handled second.",
            ),
            quiet(
                "q2",
                "Z-59",
                "jonas",
                "3h",
                "Jonas commented on the price table",
                "“Yearly prices go in a second column, not behind a switch.”",
            ),
            quiet(
                "q3",
                "Z-53",
                "opencode-studio",
                "5h",
                "Cold start is down to 560 ms",
                "Down from 910 ms. Schema checks are next.",
            ),
            quiet(
                "q4",
                "Z-50",
                "mara",
                "1d",
                "Mara assigned you backups to object storage",
                "No date set.",
            ),
        ],
        vault: vec![
            Collection {
                name: s("Payments"),
                last: s("claude-macbook"),
                keys: vec![
                    (
                        s("STRIPE_RESTRICTED_KEY"),
                        s("Live · webhooks and charges · read only"),
                    ),
                    (s("STRIPE_TEST_KEY"), s("Test mode")),
                    (s("LEDGER_SIGNING_KEY"), s("Signs exports")),
                ],
            },
            Collection {
                name: s("Deploy"),
                last: s("opencode-studio"),
                keys: vec![
                    (s("CLOUDFLARE_API_TOKEN"), s("Pages, edit")),
                    (s("NEON_BRANCH_KEY"), s("Branches, create")),
                    (s("SENTRY_AUTH_TOKEN"), s("Releases, write")),
                    (s("GITHUB_APP_KEY"), s("Checks, write")),
                ],
            },
            Collection {
                name: s("Mail"),
                last: s(""),
                keys: vec![(s("POSTMARK_SERVER_TOKEN"), s("Send only"))],
            },
        ],
        leases: vec![
            Lease {
                id: s("l1"),
                key: s("GITHUB_APP_KEY"),
                who: s("opencode-studio"),
                machine: s("Mac Studio"),
                min: 134,
                all: false,
                remote: None,
            },
            Lease {
                id: s("l2"),
                key: s("STRIPE_TEST_KEY"),
                who: s("claude-macbook"),
                machine: s("MacBook Pro"),
                min: 47,
                all: false,
                remote: None,
            },
        ],
        label_ids: Default::default(),
        views: vec![
            SavedView {
                id: s("view-1"),
                private: false,
                mine: true,
                remote: None,
                board: false,
                name: s("Agent drafts"),
                filter: Filter {
                    draft: true,
                    ..Filter::default()
                },
                caption: s("Drafts waiting for approval"),
            },
            SavedView {
                id: s("view-2"),
                private: false,
                mine: true,
                remote: None,
                board: false,
                name: s("Checkout agents"),
                filter: Filter {
                    project: Some(s("checkout")),
                    agent: Some(true),
                    ..Filter::default()
                },
                caption: s("Checkout, assigned to agents"),
            },
            SavedView {
                id: s("view-3"),
                private: false,
                mine: true,
                remote: None,
                board: false,
                name: s("High and urgent"),
                filter: Filter {
                    high: true,
                    ..Filter::default()
                },
                caption: s("Priority high or urgent"),
            },
        ],
        pages: pages(),
        contacts: contacts(),
        timeline: Timeline {
            months: [
                ("Nov", 0),
                ("Dec", 30),
                ("Jan", 61),
                ("Feb", 92),
                ("Mar", 120),
            ]
            .map(|(m, d)| (s(m), d))
            .to_vec(),
            span: 151,
            today: 56,
            today_label: s("Dec 27"),
        },
        cycles: vec![],
        cycle: Some(Cycle {
            id: s("cycle-27"),
            project: s(""),
            from: 50,
            to: 63,
            remote: None,
            name: s("Cycle 27"),
            dates: s("Dec 21 to Jan 3"),
            note: s("7 days left"),
        }),
        earlier: vec![Cycle {
            id: s("cycle-26"),
            project: s(""),
            from: 36,
            to: 49,
            remote: None,
            name: s("Cycle 26"),
            dates: s("Dec 7 to Dec 20"),
            note: s("18 of 20 done"),
        }],
        in_cycle: std::collections::HashSet::new(),
    };
    db.in_cycle = db
        .issues
        .iter()
        .filter(|i| !i.draft && !["Z-57", "Z-62", "Z-35", "Z-36"].contains(&i.id.as_str()))
        .map(|i| i.id.clone())
        .collect();
    if let Some(i) = db.issue_mut("Z-58") {
        i.due = Some(Due {
            label: s("Dec 30"),
            day: 59,
        });
    }
    db.cycles = db.earlier.iter().chain(&db.cycle).cloned().collect();
    for i in &mut db.issues {
        if db.in_cycle.contains(&i.id) {
            i.cycle = s("cycle-27");
        }
    }
    let above: Vec<(String, String)> = db
        .issues
        .iter()
        .flat_map(|i| i.subs.iter().map(|x| (x.clone(), i.id.clone())))
        .collect();
    for (child, parent) in above {
        if let Some(i) = db.issue_mut(&child) {
            i.parent = parent;
        }
    }
    let products: Vec<String> = db
        .projects
        .iter()
        .filter(|p| p.product)
        .map(|p| p.id.clone())
        .collect();
    for i in &mut db.issues {
        i.sided = products.contains(&i.project);
        i.creator = if i.draft { i.who.clone() } else { s("leo") };
        i.changed = NOW - age(&i.up);
    }
    db.labels = db
        .labels()
        .into_iter()
        .map(|name| Label {
            id: name.clone(),
            name,
            remote: None,
        })
        .collect();
    db.derive();
    db
}

/// The shops of the pilot. Every address ends in a domain that belongs to nobody.
fn contacts() -> Vec<Contact> {
    let one = |id: &str, name: &str, company: &str, stage, owner: &str, next: &str| Contact {
        id: s(id),
        project: s("checkout"),
        name: s(name),
        company: s(company),
        email: format!("{id}@example.com"),
        phone: String::new(),
        stage,
        owner: s(owner),
        creator: s("leo"),
        next: s(next),
        private: false,
        notes: vec![],
        up: String::new(),
        remote: None,
    };
    let note = |who: &str, at: &str, meeting, with: &[&str], text: &str| Note {
        id: format!("{who} {at}"),
        rev: String::new(),
        meeting,
        at: s(at),
        text: s(text),
        with: list(with),
        who: s(who),
    };
    vec![
        Contact {
            phone: s("+49 30 5550 142"),
            up: s("5d"),
            notes: vec![
                note(
                    "claude-mara",
                    "Dec 22",
                    true,
                    &["Lena Vogt", "Mara"],
                    "Takes cards at the counter only. Wants to start with gift boxes in January. Needs the receipt with VAT per line, see [[Z-45]].",
                ),
                note(
                    "mara",
                    "Dec 9",
                    false,
                    &[],
                    "Found us through the trade fair. Two shops, one online store.",
                ),
            ],
            ..one(
                "lena",
                "Lena Vogt",
                "Vogt Flowers",
                Stage::Talking,
                "mara",
                "Z-58",
            )
        },
        Contact {
            up: s("9d"),
            notes: vec![note(
                "jonas",
                "Dec 18",
                true,
                &["Tom Keller", "Jonas"],
                "Asked for yearly prices. The offer goes out once the price table is final.",
            )],
            ..one(
                "tom",
                "Tom Keller",
                "Keller Coffee GmbH",
                Stage::Offer,
                "jonas",
                "Z-59",
            )
        },
        one(
            "sofia",
            "Sofia Marin",
            "Marin Books",
            Stage::Lead,
            "leo",
            "",
        ),
        one("studio", "Studio Falk", "", Stage::Lead, "", ""),
        Contact {
            up: s("20d"),
            notes: vec![note("leo", "Dec 7", false, &[], "Signed for the pilot.")],
            ..one("paul", "Paul Ott", "Ott Bikes", Stage::Won, "leo", "")
        },
        Contact {
            up: s("31d"),
            notes: vec![note(
                "mara",
                "Nov 26",
                false,
                &[],
                "Stays with the old terminal.",
            )],
            ..one("nina", "Nina Roth", "Roth & Sons", Stage::Lost, "mara", "")
        },
    ]
}

fn people() -> Vec<Who> {
    vec![
        who("leo", "Leo", true, "L"),
        who("mara", "Mara", true, "M"),
        who("jonas", "Jonas", true, "J"),
        who("aylin", "Aylin", true, "A"),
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

fn projects() -> Vec<Project> {
    vec![
        Project {
            health: Health::Risk,
            lead: s("jonas"),
            target: s("Jan 30"),
            goal: s("Take card payments in Germany and Austria without a third-party page."),
            product: true,
            tier: s("produkt"),
            from: 9,
            to: 90,
            ms: vec![
                ms("Webhooks verified", "Dec 30", 59),
                ms("Pilot with 3 shops", "Jan 14", 74),
                ms("Launch", "Jan 30", 90),
            ],
            ..Project::new("checkout", "Checkout", Bead::Tide)
        },
        Project {
            health: Health::On,
            lead: s("aylin"),
            target: s("Jan 9"),
            goal: s("Bring contacts over from any CSV in under a minute."),
            product: false,
            from: 0,
            to: 69,
            ms: vec![
                ms("50,000 rows", "Dec 18", 47),
                ms("Undo an import", "Jan 9", 69),
            ],
            ..Project::new("importer", "Importer", Bead::Moss)
        },
        Project {
            health: Health::On,
            lead: s("mara"),
            target: s("Mar 13"),
            goal: s("Answer blockers from the phone, online or not."),
            product: false,
            from: 44,
            to: 132,
            ms: vec![
                ms("Offline edits", "Jan 23", 83),
                ms("TestFlight", "Feb 20", 111),
            ],
            ..Project::new("mobile", "Mobile app", Bead::Plum)
        },
        Project {
            health: Health::Off,
            lead: s("leo"),
            target: s("Dec 19"),
            goal: s("Previews for every pull request, backups that restore."),
            product: false,
            from: 14,
            to: 48,
            ms: vec![ms("Previews", "Dec 19", 48)],
            ..Project::new("infra", "Infra", Bead::Slate)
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
            "Instantly",
            "issues, payments",
        ),
        agent(
            "codex-mini",
            AgentState::Waiting,
            "Z-38",
            "Mac mini",
            "Instantly",
            "issues, wiki",
        ),
        agent(
            "hermes-fra",
            AgentState::Waiting,
            "Z-49",
            "vps-fra-2",
            "Every 5 minutes",
            "issues, deploy",
        ),
        agent(
            "claude-macbook",
            AgentState::HandingOff,
            "Z-42",
            "MacBook Pro",
            "Instantly",
            "issues, wiki, payments",
        ),
        agent(
            "opencode-studio",
            AgentState::Working,
            "Z-53",
            "Mac Studio",
            "Instantly",
            "issues",
        ),
        agent(
            "claude-mara",
            AgentState::Working,
            "Z-45",
            "MacBook Air",
            "On assignment",
            "issues, wiki",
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
                "Signature check written, 12 tests pass on fixtures",
                "Run it against live events from a public host",
                "STRIPE_RESTRICTED_KEY",
            ),
            act: vec![
                did(
                    "claude-macbook",
                    "asks to hand over to codex-hetzner",
                    "4m",
                    None,
                ),
                did(
                    "claude-macbook",
                    "changed priority from High to Urgent",
                    "9m",
                    Some(Change::Priority(3)),
                ),
                said(
                    "mara",
                    "Test with a replayed event too, we got burned by that in November.",
                    "1h",
                ),
                did("claude-macbook", "linked PR #318", "2h", None),
            ],
            ..issue(
                "Z-42",
                "Verify Stripe webhook signatures",
                Stored::InProgress,
                "checkout",
                4,
                "codex-hetzner",
                "4m",
                "Reject every webhook whose signature does not match. Unsigned events currently reach the ledger, so a forged call could mark an order as paid.",
            )
        },
        Issue {
            labels: list(&["data"]),
            blocks: list(&["Z-40"]),
            stand: stand(
                "codex-mini",
                "22m",
                "Matching by email, 1,284 hits in the sample file",
                "Build the chosen rule",
                "Your decision",
            ),
            act: vec![
                did("codex-mini", "asks what to do with duplicates", "22m", None),
                said(
                    "aylin",
                    "Most shops export from two tools, expect many matches.",
                    "3h",
                ),
            ],
            ..issue(
                "Z-38",
                "Handle duplicate contacts in CSV import",
                Stored::InProgress,
                "importer",
                3,
                "codex-mini",
                "22m",
                "Decide what happens when an imported row has the same email as an existing contact.",
            )
        },
        Issue {
            labels: list(&["ci"]),
            stand: stand(
                "hermes-fra",
                "41m",
                "Workflow and teardown script",
                "First real deploy",
                "3 deploy keys",
            ),
            ..issue(
                "Z-49",
                "Deploy a preview for every pull request",
                Stored::InProgress,
                "infra",
                3,
                "hermes-fra",
                "41m",
                "Each pull request gets its own URL, torn down on merge.",
            )
        },
        Issue {
            labels: list(&["launch"]),
            side: Side::Sales,
            ..issue(
                "Z-61",
                "Choose the launch regions",
                Stored::InProgress,
                "checkout",
                2,
                "mara",
                "2h",
                "Tax setup takes about two days per region.",
            )
        },
        Issue {
            labels: list(&["design"]),
            pr: Some((321, PrState::Open)),
            stand: stand(
                "claude-mara",
                "6m",
                "Layout for 7 and 19 percent",
                "Mixed-rate receipts",
                "",
            ),
            act: vec![
                did("claude-mara", "opened PR #321", "6m", None),
                did(
                    "claude-mara",
                    "changed status from Todo to Working",
                    "1h",
                    Some(Change::Status(Stored::Todo)),
                ),
            ],
            ..issue(
                "Z-45",
                "Show VAT per line on receipts",
                Stored::InProgress,
                "checkout",
                3,
                "claude-mara",
                "6m",
                "Receipts list the rate and amount for every line, plus a total per rate.",
            )
        },
        Issue {
            labels: list(&["perf"]),
            pr: Some((324, PrState::Open)),
            stand: stand(
                "opencode-studio",
                "11m",
                "Fonts load lazily, now 560 ms",
                "Move schema checks out of startup",
                "",
            ),
            ..issue(
                "Z-53",
                "Cut cold start below 400 ms",
                Stored::InProgress,
                "infra",
                3,
                "opencode-studio",
                "11m",
                "Measured 910 ms on hetzner-01. Font loading and schema checks take most of it.",
            )
        },
        issue(
            "Z-39",
            "Map unknown columns by hand",
            Stored::InProgress,
            "importer",
            2,
            "aylin",
            "1h",
            "Columns we cannot match get a dropdown with the five closest fields.",
        ),
        Issue {
            labels: list(&["sync"]),
            ..issue(
                "Z-55",
                "Queue edits while offline",
                Stored::InProgress,
                "mobile",
                3,
                "mara",
                "2h",
                "Edits apply locally and send in order once the phone is back.",
            )
        },
        Issue {
            labels: list(&["website"]),
            side: Side::Sales,
            ..issue(
                "Z-59",
                "Put all prices in one table",
                Stored::InProgress,
                "checkout",
                2,
                "jonas",
                "3h",
                "One table replaces the three plan cards.",
            )
        },
        issue(
            "Z-52",
            "Write release notes for 2.4",
            Stored::InProgress,
            "infra",
            1,
            "leo",
            "5h",
            "What changed for people, not for the codebase.",
        ),
        Issue {
            labels: list(&["backend"]),
            ..issue(
                "Z-44",
                "Retry failed payments for 72 hours",
                Stored::Todo,
                "checkout",
                3,
                "claude-macbook",
                "1d",
                "Retry after 1, 24 and 72 hours, then email the shop.",
            )
        },
        issue(
            "Z-40",
            "Undo a finished import",
            Stored::Todo,
            "importer",
            2,
            "codex-mini",
            "1d",
            "One button puts every imported or merged contact back.",
        ),
        issue(
            "Z-46",
            "Email the receipt after payment",
            Stored::Todo,
            "checkout",
            2,
            "jonas",
            "1d",
            "PDF attached, sent within a minute.",
        ),
        Issue {
            labels: list(&["pilot"]),
            side: Side::Sales,
            ..issue(
                "Z-58",
                "Ask three pilot shops for feedback",
                Stored::Todo,
                "checkout",
                3,
                "leo",
                "1d",
                "Bakery, bike shop, bookshop. 20 minutes each.",
            )
        },
        issue(
            "Z-56",
            "Send push notifications for blockers only",
            Stored::Todo,
            "mobile",
            2,
            "leo",
            "2d",
            "A phone buzzes when somebody waits for its owner. Nothing else.",
        ),
        issue(
            "Z-50",
            "Move backups to object storage",
            Stored::Todo,
            "infra",
            3,
            "leo",
            "2d",
            "Nightly, encrypted, restore tested every Monday.",
        ),
        Issue {
            labels: list(&["security"]),
            draft: true,
            ..issue(
                "draft-1",
                "Rotate database passwords every 90 days",
                Stored::Todo,
                "infra",
                2,
                "hermes-fra",
                "3h",
                "The current passwords are 214 days old. Rotation needs a 2-second reconnect.",
            )
        },
        Issue {
            labels: list(&["security"]),
            side: Side::Sales,
            draft: true,
            ..issue(
                "draft-2",
                "Answer the buyer security questionnaire on one page",
                Stored::Todo,
                "checkout",
                1,
                "claude-macbook",
                "6h",
                "11 of 14 questions can be answered from the wiki.",
            )
        },
        issue(
            "Z-48",
            "Alert when a signature check fails twice",
            Stored::Todo,
            "checkout",
            2,
            "codex-hetzner",
            "1d",
            "Post to the issue, no email.",
        ),
        issue(
            "Z-57",
            "Approve keys with Face ID",
            Stored::Backlog,
            "mobile",
            1,
            "mara",
            "4d",
            "Face ID replaces the click on the phone.",
        ),
        Issue {
            labels: list(&["support"]),
            ..issue(
                "Z-62",
                "Keep the original file name, upload time and uploader on every import",
                Stored::Backlog,
                "importer",
                1,
                "aylin",
                "5d",
                "Support can then trace a wrong row back to its source. Shown in the contact history.",
            )
        },
        Issue {
            pr: Some((316, PrState::Merged)),
            ..issue(
                "Z-43",
                "Store webhook events before processing",
                Stored::Done,
                "checkout",
                3,
                "claude-macbook",
                "3h",
                "Events are written first and handled second.",
            )
        },
        Issue {
            pr: Some((309, PrState::Merged)),
            ..issue(
                "Z-35",
                "Import 50,000 rows without freezing",
                Stored::Done,
                "importer",
                3,
                "codex-mini",
                "2d",
                "Rows are handled in batches of 500.",
            )
        },
        issue(
            "Z-36",
            "Detect the file encoding",
            Stored::Done,
            "importer",
            2,
            "aylin",
            "3d",
            "UTF-8, Windows-1252 and UTF-16.",
        ),
        issue(
            "Z-47",
            "Remove unused payment columns",
            Stored::Done,
            "checkout",
            1,
            "jonas",
            "4d",
            "Four columns, no reads in 90 days.",
        ),
    ]
}

fn inbox() -> Vec<Ask> {
    vec![
        Ask {
            minutes: None,
            id: s("i1"),
            issue: s("Z-42"),
            kind: AskKind::Handoff,
            from: s("claude-macbook"),
            to: s("codex-hetzner"),
            asked: s("leo"),
            at: s("4m"),
            q: s("Hand Stripe webhooks to codex-hetzner?"),
            cx: s(
                "The endpoint needs a public address. codex-hetzner runs on one and continues where claude-macbook stopped.",
            ),
            key: s("STRIPE_RESTRICTED_KEY"),
            collection: s("Payments"),
            opts: vec![
                opt("Release with key", "codex-hetzner starts now", false),
                opt(
                    "Release without key",
                    "It stops again at the live test",
                    false,
                ),
                opt(
                    "Keep it with claude-macbook",
                    "Fixtures only, no live events",
                    false,
                ),
            ],
            keys: vec![],
            remote: None,
            target: None,
        },
        Ask {
            minutes: None,
            id: s("i2"),
            issue: s("Z-38"),
            kind: AskKind::Single,
            from: s("codex-mini"),
            to: s(""),
            asked: s("leo"),
            at: s("22m"),
            q: s("What should happen to contacts that already exist?"),
            cx: s("1,284 of 9,610 rows in the sample file match a contact by email."),
            key: s(""),
            collection: s(""),
            opts: vec![
                opt(
                    "Merge and keep the newest value",
                    "1,284 contacts updated",
                    false,
                ),
                opt(
                    "Skip rows that already exist",
                    "8,326 contacts added",
                    false,
                ),
                opt(
                    "Import them as separate contacts",
                    "1,284 duplicates to clean up",
                    false,
                ),
            ],
            keys: vec![],
            remote: None,
            target: None,
        },
        Ask {
            minutes: None,
            id: s("i3"),
            issue: s("Z-49"),
            kind: AskKind::Keys,
            from: s("hermes-fra"),
            to: s(""),
            asked: s("leo"),
            at: s("41m"),
            q: s("Give hermes-fra the preview deploy keys?"),
            cx: s(
                "It uses them for the first preview deploy. Values stay in the vault, the agent only gets references.",
            ),
            key: s(""),
            collection: s(""),
            opts: vec![opt("Approve", "", false), opt("Decline", "", false)],
            keys: vec![
                KeyAsk {
                    name: s("CLOUDFLARE_API_TOKEN"),
                    right: s("Pages, edit"),
                    on: true,
                },
                KeyAsk {
                    name: s("NEON_BRANCH_KEY"),
                    right: s("Branches, create"),
                    on: true,
                },
                KeyAsk {
                    name: s("SENTRY_AUTH_TOKEN"),
                    right: s("Releases, write"),
                    on: true,
                },
            ],
            remote: None,
            target: None,
        },
        Ask {
            minutes: None,
            id: s("i4"),
            issue: s("Z-61"),
            kind: AskKind::Multi,
            from: s("mara"),
            to: s(""),
            asked: s("leo"),
            at: s("2h"),
            q: s("Which regions go live on January 30?"),
            cx: s(
                "Germany and Austria share one tax setup. Every other region adds about two days.",
            ),
            key: s(""),
            collection: s(""),
            opts: vec![
                opt("Germany", "Ready", true),
                opt("Austria", "Ready", true),
                opt("Switzerland", "+2 days", false),
                opt("Netherlands", "+2 days", false),
            ],
            keys: vec![],
            remote: None,
            target: None,
        },
    ]
}

/// Source of the flow on the Payments page.
pub const FLOW: &str = "flowchart LR
  Checkout --> Stripe
  Stripe --> Verify[Check signature]
  Verify -->|valid| Store[Store event]
  Store --> Ledger
  Verify -->|invalid| Reject";

fn pages() -> Vec<Page> {
    vec![
        Page {
            id: s("payments"),
            name: s("Payments"),
            parent: None,
            editor: s("claude-macbook, 3h ago"),
            body: vec![
                Block::P(s(
                    "Shops take cards directly in Zack Checkout. Stripe moves the money, our ledger is the record. An order counts as paid only after a **signed** webhook, never after a redirect.",
                )),
                Block::Mermaid(s(FLOW)),
                Block::H(s("What is open")),
                Block::Issues(list(&["Z-42", "Z-44", "Z-46"])),
                Block::H(s("Rules")),
                Block::Ul(list(&[
                    "Verify the signature before reading the body, see [[webhooks]].",
                    "Store the event first, handle it second.",
                    "Refunds follow the [[refunds]].",
                ])),
            ],
            facts: vec![
                fact(
                    "Dec 27",
                    "Webhooks are stored before they are handled",
                    "PR #316",
                    None,
                ),
                fact(
                    "Dec 22",
                    "Failed payments retry after 1, 24 and 72 hours",
                    "Comment on Z-44, Jonas",
                    None,
                ),
                fact(
                    "Dec 15",
                    "Stripe is the only provider for launch",
                    "Meeting, Dec 15",
                    None,
                ),
                fact(
                    "Dec 4",
                    "Launch on January 16",
                    "Meeting, Dec 4",
                    Some("Dec 18"),
                ),
                fact("Dec 18", "Launch on January 30", "Meeting, Dec 18", None),
                fact(
                    "Nov 28",
                    "Support PayPal at launch",
                    "Issue Z-12",
                    Some("Dec 15"),
                ),
            ],
            back: list(&["webhooks", "refunds", "regions"]),
            remote: None,
        },
        Page {
            id: s("webhooks"),
            name: s("Stripe webhooks"),
            parent: Some(s("payments")),
            editor: s("claude-macbook, 4m ago"),
            body: vec![
                Block::P(s(
                    "Stripe calls `POST /hooks/stripe`. We check the `Stripe-Signature` header against the raw body and answer within 2 seconds.",
                )),
                Block::H(s("Replaying an event")),
                Block::Ul(list(&[
                    "Open the event in the ledger.",
                    "Press Replay. It runs once, even if you press twice.",
                ])),
                Block::P(s("The work happens in {Z-42}. Background: [[payments]].")),
            ],
            facts: vec![
                fact(
                    "Dec 27",
                    "Signatures older than 5 minutes are rejected",
                    "claude-macbook, Z-42",
                    None,
                ),
                fact(
                    "Dec 20",
                    "The body must stay raw until it is verified",
                    "PR #311",
                    None,
                ),
            ],
            back: list(&["payments"]),
            remote: None,
        },
        Page {
            id: s("refunds"),
            name: s("Refund policy"),
            parent: Some(s("payments")),
            editor: s("Jonas, 6d ago"),
            body: vec![
                Block::P(s(
                    "Full refunds within 14 days, no questions. After that the shop decides.",
                )),
                Block::P(s("See [[payments]] for how the money moves.")),
            ],
            facts: vec![
                fact("Dec 21", "14 days, full refund", "Jonas, edited here", None),
                fact(
                    "Dec 1",
                    "30 days, full refund",
                    "Meeting, Dec 1",
                    Some("Dec 21"),
                ),
            ],
            back: list(&["payments"]),
            remote: None,
        },
        Page {
            id: s("import"),
            name: s("Contact import"),
            parent: None,
            editor: s("codex-mini, 2d ago"),
            body: vec![
                Block::P(s(
                    "Drop a CSV, check the columns, done. Files up to 50,000 rows import without freezing the window.",
                )),
                Block::H(s("Duplicates")),
                Block::P(s(
                    "A row is a duplicate when its email matches. The rule is being decided in {Z-38}.",
                )),
                Block::H(s("Next")),
                Block::Issues(list(&["Z-39", "Z-40"])),
            ],
            facts: vec![
                fact(
                    "Dec 25",
                    "50,000 rows import in 38 seconds",
                    "PR #309",
                    None,
                ),
                fact(
                    "Dec 3",
                    "Skip rows that already exist",
                    "Meeting, Dec 3",
                    None,
                ),
            ],
            back: list(&[]),
            remote: None,
        },
        Page {
            id: s("regions"),
            name: s("Launch regions"),
            parent: None,
            editor: s("Mara, 2h ago"),
            body: vec![
                Block::P(s(
                    "Germany and Austria share one tax setup. Every other region adds about two days.",
                )),
                Block::P(s("Decided in {Z-61}.")),
            ],
            facts: vec![fact(
                "Dec 18",
                "Tax setup takes two days per region",
                "Mara, edited here",
                None,
            )],
            back: list(&[]),
            remote: None,
        },
        Page {
            id: s("release"),
            name: s("Release runbook"),
            parent: None,
            editor: s("opencode-studio, 5d ago"),
            body: vec![
                Block::P(s(
                    "Merge to main, wait for the preview, tag. The tag deploys.",
                )),
                Block::Ul(list(&[
                    "Roll back with `zack deploy --to previous`.",
                    "Write the notes before the tag.",
                ])),
            ],
            facts: vec![fact(
                "Dec 22",
                "Tags deploy, merges do not",
                "PR #305",
                None,
            )],
            back: list(&[]),
            remote: None,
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
            (25, 4, 6, 4)
        );
        assert_eq!(d.issues.iter().filter(|i| i.draft).count(), 2);
        let count = |s| d.issues.iter().filter(|i| i.st == s).count();
        assert_eq!(St::ORDER.map(count), [4, 6, 3, 6, 2, 4]);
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
