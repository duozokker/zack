//! Nobody has to look for cut words and overlaps by eye: this draws every screen in every size,
//! zoom, text length and kind of data, and names what a person would see wrong, one sentence each.
//!
//! `layout-known.txt` lists what is wrong today, one `kind | part > field | window` a line. The field
//! is the name a view gives it (`test_id`). `window` says where it was seen: `ordinary` is 1280×800
//! or larger at 100 % with English words and demo data, `ordinary-long` the same sizes with longer
//! words, `stress` anything smaller or zoomed. A new line fails the test, and so does one that is
//! listed but fixed, so the list only gets shorter. A finding about a field without a name and a
//! crash can never be listed.
//!
//! A plain `cargo test` leaves the windows out. CI draws them in a job of their own:
//! `cargo test --profile layout -p zack-app --test layout -- --include-ignored`
//!
//! - `ZACK_LAYOUT_UPDATE=1` writes the list anew.
//! - `ZACK_LAYOUT_REPORT=<file>` writes every finding as sentences, the worst first.
//! - `ZACK_LAYOUT_SCENE=<name>` draws only that screen and prints what it finds.
#[path = "layout/check.rs"]
mod check;
#[path = "layout/data.rs"]
mod data;
#[path = "layout/fonts.rs"]
mod fonts;
#[path = "layout/planted.rs"]
mod planted;

use check::{Finding, Kind, Window, check};
use data::Data;
use rune::{ChromeInsets, Env, Runtime};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use zack_app::state::{Act, Screen, State, ToastAct};
use zack_app::{keys, scenes, views};

/// In window points. 960×600 is the smallest the window goes.
const SIZES: [(f32, f32); 5] = [
    (960.0, 600.0),
    (960.0, 640.0),
    (1280.0, 800.0),
    (1920.0, 1080.0),
    (2560.0, 1440.0),
];
const ZOOMS: [f32; 3] = [0.8, 1.0, 1.6];
const KNOWN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/layout-known.txt");
/// Whether the app draws its own title bar, under the window's buttons. Set it in the change that
/// does: the test fails while this and the app disagree, on any of the three platforms.
const OWN_TITLE_BAR: bool = false;
const PLATFORMS: [&str; 3] = ["macOS", "Windows", "GNOME"];
/// What every platform is drawn with: the demo workspace, and the longest words.
const PLATFORM_DATA: [(Data, bool); 2] = [(Data::Normal, false), (Data::Long, true)];

type Scene = (&'static str, fn(&mut State));

/// Screens a person reaches that no `--scene` names: dialogs, menus, panels and side states.
const MORE: &[Scene] = &[
    ("inspector", |s| {
        s.apply(Act::Go(Screen::Issues));
        s.apply(Act::Open("Z-42".into()));
    }),
    ("new-issue", |s| s.apply(Act::New(String::new()))),
    ("new-project", |s| s.apply(Act::NewProject)),
    ("shortcuts", |s| s.apply(Act::Shortcuts)),
    ("connect", |s| s.apply(Act::Connect)),
    ("filter-menu", |s| {
        s.apply(Act::Go(Screen::Issues));
        s.apply(Act::FilterMenu);
    }),
    ("team", |s| s.apply(Act::Team)),
    ("sidebar-collapsed", |s| {
        s.apply(Act::Go(Screen::Issues));
        s.apply(Act::Mini);
    }),
    ("toast", |s| {
        s.apply(Act::Go(Screen::Issues));
        let title = s.db.issues.first().map_or("", |i| &i.title);
        let text = format!("Z-42 · {title}");
        s.say(text, ToastAct::Undo);
    }),
    ("offline-sample-data", |s| {
        s.apply(Act::Go(Screen::Issues));
        (s.offline, s.queued, s.demo) = (true, 12, true);
    }),
    ("my-issues", |s| s.apply(Act::Go(Screen::My))),
    ("views", |s| s.apply(Act::Go(Screen::Views))),
    ("project-issues", |s| {
        if let Some(id) = s.db.projects.first().map(|p| p.id.clone()) {
            s.apply(Act::OpenProject(id));
        }
    }),
];

fn all_scenes() -> Vec<Scene> {
    scenes::SCENES.iter().chain(MORE).copied().collect()
}

#[derive(Clone, Copy)]
struct Case {
    scene: Scene,
    /// Where the scene stands among all of them.
    at: usize,
    size: (f32, f32),
    zoom: f32,
    stretched: bool,
    data: Data,
    /// The window buttons of a platform that draws them over the app.
    platform: Option<&'static str>,
}
impl Case {
    fn new(scene: Scene) -> Self {
        Case {
            scene,
            at: 0,
            size: (1280.0, 800.0),
            zoom: 1.0,
            stretched: false,
            data: Data::Normal,
            platform: None,
        }
    }
    /// Which line of the list an exemption goes on. One given for a small or zoomed window, or for
    /// long words, never covers the ordinary window.
    fn window(&self) -> &'static str {
        if self.size.0 < 1280.0 || self.size.1 < 800.0 || self.zoom != 1.0 {
            "stress"
        } else if !self.stretched && matches!(self.data, Data::Normal | Data::Empty) {
            "ordinary"
        } else {
            "ordinary-long"
        }
    }
    /// Lower is what more people see. It picks the example a finding is told with.
    fn rarity(&self) -> (usize, bool, usize, usize, usize) {
        let data = [Data::Normal, Data::Empty, Data::Long, Data::Short];
        let zoom = [1.0, 0.8, 1.6];
        let size = [
            (1280.0, 800.0),
            (1920.0, 1080.0),
            (960.0, 640.0),
            (960.0, 600.0),
        ];
        (
            data.iter().position(|d| *d == self.data).unwrap_or(9),
            self.stretched,
            zoom.iter().position(|z| *z == self.zoom).unwrap_or(9),
            size.iter().position(|z| *z == self.size).unwrap_or(9),
            self.at,
        )
    }
    fn sentence(&self, what: &str) -> String {
        format!(
            "At {}×{}, zoom {:.0} %, {}, {}, in {}{}: {what}.",
            self.size.0,
            self.size.1,
            self.zoom * 100.0,
            if self.stretched {
                "text 30 % longer"
            } else {
                "English"
            },
            self.data.name(),
            self.scene.0,
            self.platform.map_or(String::new(), |p| format!(" on {p}")),
        )
    }
}

/// The window buttons as each platform puts them over an app, in window points.
fn chrome(platform: &str, width: f32) -> (ChromeInsets, [f32; 4]) {
    let mut i = ChromeInsets::default();
    let buttons = match platform {
        "macOS" => {
            (i.leading, i.height) = (76.0, 28.0);
            [12.0, 12.0, 80.0, 34.0]
        }
        "Windows" => {
            (i.trailing, i.height) = (138.0, 32.0);
            [width - 138.0, 0.0, width, 32.0]
        }
        _ => {
            (i.trailing, i.height) = (44.0, 32.0);
            [width - 44.0, 0.0, width, 32.0]
        }
    };
    (i, buttons)
}

/// Zoom is what a browser does: a smaller window in points, drawn larger.
fn view_of(case: &Case) -> (f32, f32) {
    (case.size.0 / case.zoom, case.size.1 / case.zoom)
}

fn open(case: &Case) -> Runtime<State> {
    let mut s = State::mock();
    data::apply(&mut s.db, case.data);
    // Which key collection is open was picked by name, before the names changed.
    s.cols =
        s.db.vault
            .first()
            .map(|c| c.name.clone())
            .into_iter()
            .collect();
    (case.scene.1)(&mut s);
    s.pointer = false;
    s.freeze();
    let mut rt = Runtime::with_text(
        s,
        views::view,
        view_of(case),
        Env::new(true, case.zoom),
        fonts::system(case.stretched),
    );
    rt.hooks.on_key_capture = Some(keys::capture);
    if let Some(p) = case.platform {
        let k = case.zoom;
        let (mut i, _) = chrome(p, case.size.0);
        (i.leading, i.trailing, i.height) = (i.leading / k, i.trailing / k, i.height / k);
        rt.set_chrome_insets(i);
    }
    rt.update(|s, tx| {
        s.poll(0.0, tx);
    });
    for _ in 0..3 {
        rt.frame(0.0);
    }
    rt
}

fn findings(case: &Case) -> Vec<Finding> {
    let drawn = std::panic::catch_unwind(|| {
        let mut rt = open(case);
        let word = |x: String| {
            x.chars()
                .take_while(char::is_ascii_alphanumeric)
                .collect::<String>()
                .to_lowercase()
        };
        // My Issues is the issue list with a filter.
        let screen = match rt.state.screen {
            // The sign-in screen takes the place of all others.
            _ if rt.state.welcome.is_some() => "welcome".into(),
            Screen::My => "issues".into(),
            x => word(format!("{x:?}")),
        };
        let overlay = rt
            .state
            .ov
            .as_ref()
            .map_or_else(String::new, |o| word(format!("{o:?}")));
        check(
            &mut rt,
            Window {
                zoom: case.zoom,
                viewport: view_of(case),
                screen: &screen,
                overlay: &overlay,
                buttons: case
                    .platform
                    .filter(|_| OWN_TITLE_BAR)
                    .map(|p| chrome(p, case.size.0).1.map(|v| v / case.zoom)),
            },
        )
    });
    drawn.unwrap_or_else(|e| {
        let why = e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        vec![Finding {
            kind: Kind::Crash,
            cause: format!("{} with {}", case.scene.0, case.data.name()),
            named: true,
            what: format!("the app stops with “{why}”"),
            px: 0.0,
        }]
    })
}

/// The app moves out of the way of the window buttons on every platform, or on none.
fn title_bar_agrees(scene: Scene) {
    let rects = |platform| {
        let case = Case {
            platform,
            ..Case::new(scene)
        };
        open(&case)
            .elements()
            .iter()
            .map(|e| e.rect)
            .collect::<Vec<_>>()
    };
    let plain = rects(None);
    for p in PLATFORMS {
        assert_eq!(
            rects(Some(p)) != plain,
            OWN_TITLE_BAR,
            "OWN_TITLE_BAR says {OWN_TITLE_BAR}, but the app draws otherwise on {p}"
        );
    }
}

/// Everything the checks look at. Themes and accents change none of it.
fn shape(scene: Scene) -> String {
    let mut out = String::new();
    for (data, stretched) in PLATFORM_DATA {
        let case = Case {
            data,
            stretched,
            ..Case::new(scene)
        };
        for e in open(&case).elements() {
            out += &format!(
                "{:?}{}{:?}{:?}{:?}{:?}{:?}{}{}{}{}{:?}{}{};",
                e.key,
                e.role,
                e.test_id,
                e.text,
                e.label,
                e.rect,
                e.target,
                e.radius,
                e.effective_fill.is_some(),
                e.border_color.is_some(),
                e.clips,
                e.scroll_axes,
                e.disabled,
                e.truncate,
            );
        }
    }
    out
}

/// The screens to draw, and those that look exactly like one of them.
fn distinct_scenes() -> (Vec<Scene>, Vec<String>) {
    let mut kept: Vec<(Scene, String)> = vec![];
    let mut same = vec![];
    for scene in all_scenes() {
        let drawn = shape(scene);
        match kept.iter().find(|k| k.1 == drawn) {
            Some(k) => same.push(format!("{} = {}", scene.0, k.0.0)),
            None => kept.push((scene, drawn)),
        }
    }
    (kept.into_iter().map(|k| k.0).collect(), same)
}

fn cases(scenes: &[Scene]) -> Vec<Case> {
    let mut out = vec![];
    for (at, &scene) in scenes.iter().enumerate() {
        for size in SIZES {
            for zoom in ZOOMS {
                let case = Case {
                    at,
                    size,
                    zoom,
                    ..Case::new(scene)
                };
                for stretched in [false, true] {
                    for data in Data::ALL {
                        out.push(Case {
                            stretched,
                            data,
                            ..case
                        });
                    }
                }
                for platform in PLATFORMS {
                    for (data, stretched) in PLATFORM_DATA {
                        out.push(Case {
                            stretched,
                            data,
                            platform: Some(platform),
                            ..case
                        });
                    }
                }
            }
        }
    }
    out
}

/// One cause, told with the case most people would meet.
struct Cause {
    cases: usize,
    rank: (usize, bool, usize, usize, usize),
    px: f32,
    sentence: String,
    named: bool,
}
/// What is wrong, in which field, in which kind of window.
type Causes = BTreeMap<(Kind, String, &'static str), Cause>;

fn add(causes: &mut Causes, case: &Case, f: Finding) {
    let rank = case.rarity();
    let c = causes
        .entry((f.kind, f.cause, case.window()))
        .or_insert(Cause {
            cases: 0,
            rank: (usize::MAX, true, 0, 0, 0),
            px: 0.0,
            sentence: String::new(),
            named: f.named,
        });
    c.cases += 1;
    // The most common case, and of those the worst, however the threads finish.
    let sentence = case.sentence(&f.what);
    if (rank, -f.px, &sentence) < (c.rank, -c.px, &c.sentence) {
        (c.rank, c.px, c.sentence) = (rank, f.px, sentence);
    }
}

/// Draws all cases, side by side, and counts the windows drawn for each platform.
fn run(cases: &[Case]) -> (Causes, [usize; 3]) {
    let next = AtomicUsize::new(0);
    let drawn: [AtomicUsize; 3] = Default::default();
    let causes = Mutex::new(Causes::new());
    let hands = std::thread::available_parallelism().map_or(4, |n| n.get().min(16));
    std::thread::scope(|scope| {
        for _ in 0..hands {
            scope.spawn(|| {
                while let Some(case) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let found = findings(case);
                    if let Some(n) = PLATFORMS.iter().position(|p| case.platform == Some(*p)) {
                        drawn[n].fetch_add(1, Ordering::Relaxed);
                    }
                    let mut all = causes.lock().unwrap();
                    for f in found {
                        add(&mut all, case, f);
                    }
                }
            });
        }
    });
    (causes.into_inner().unwrap(), drawn.map(|n| n.into_inner()))
}

fn line((kind, cause, window): &(Kind, String, &str)) -> String {
    format!("{} | {cause} | {window}", kind.tag())
}

/// A field without a name has no line to stand on, and a crash is never accepted.
fn listable((key, cause): (&(Kind, String, &str), &Cause)) -> bool {
    cause.named && key.0 != Kind::Crash
}

type Picked<'a> = BTreeMap<&'a (Kind, String, &'static str), &'a Cause>;

fn report(causes: &Picked, cases: usize) -> String {
    let mut out = format!(
        "# Layout findings\n\n{} causes in {cases} drawn windows. Worst first: first by what it does to a person, then by how\nmany people would meet it.\n",
        causes.len()
    );
    for kind in Kind::ALL {
        let mut of: Vec<_> = causes.iter().filter(|(k, _)| k.0 == kind).collect();
        if of.is_empty() {
            continue;
        }
        of.sort_by(|a, b| {
            (a.1.rank, -a.1.px)
                .partial_cmp(&(b.1.rank, -b.1.px))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        out += &format!("\n## {} ({})\n\n", kind.title(), of.len());
        for (key, c) in of {
            let more = match c.cases - 1 {
                0 => String::new(),
                n => format!(" Also in {n} more."),
            };
            out += &format!("- {}{more}\n  `{}`\n", c.sentence, line(key));
        }
    }
    out
}

/// The variable's value, if it is set to something this test understands.
fn setting(name: &str) -> Option<String> {
    let value = std::env::var(name).ok()?;
    assert!(!value.is_empty(), "{name} is set but empty");
    Some(value)
}

#[test]
#[ignore = "draws every window: CI's layout job runs it, see the top of this file"]
fn no_new_layout_findings() {
    let started = std::time::Instant::now();
    let only = setting("ZACK_LAYOUT_SCENE");
    let update = setting("ZACK_LAYOUT_UPDATE");
    assert!(
        update.as_deref().is_none_or(|v| v == "1"),
        "ZACK_LAYOUT_UPDATE takes 1 or is not set"
    );
    title_bar_agrees(all_scenes()[0]);
    let scenes = match &only {
        Some(o) => all_scenes().into_iter().filter(|s| s.0 == o).collect(),
        None => {
            let (scenes, same) = distinct_scenes();
            println!("drawn once: {}", same.join(", "));
            scenes
        }
    };
    assert!(!scenes.is_empty(), "no screen is called {only:?}");
    let cases = cases(&scenes);
    let (causes, platforms) = run(&cases);
    let each = scenes.len() * SIZES.len() * ZOOMS.len() * PLATFORM_DATA.len();
    assert_eq!(
        platforms, [each; 3],
        "windows drawn for {PLATFORMS:?}, expected {each} each"
    );
    println!(
        "{} windows, {platforms:?} of them per platform, {} causes, {:.1} s",
        cases.len(),
        causes.len(),
        started.elapsed().as_secs_f32()
    );
    let all: Picked = causes.iter().collect();
    if let Some(path) = setting("ZACK_LAYOUT_REPORT") {
        std::fs::write(path, report(&all, cases.len())).unwrap();
    }
    if only.is_some() {
        println!("{}", report(&all, cases.len()));
        return;
    }
    let found: BTreeSet<String> = causes
        .iter()
        .filter(|&c| listable(c))
        .map(|(k, _)| line(k))
        .collect();
    let refused: Picked = causes.iter().filter(|&c| !listable(c)).collect();
    let cannot = format!(
        "{} findings cannot be listed. Give the field a name where it is drawn (`.test_id(\"…\")`), or fix the crash:\n{}",
        refused.len(),
        report(&refused, cases.len())
    );
    if update.is_some() {
        let head = "# What tests/layout.rs finds today. Fix one, then delete its line.\n\
                    # Never add a line by hand to make a new finding pass.\n";
        let body: String = found.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(KNOWN, format!("{head}{body}")).unwrap();
        assert!(refused.is_empty(), "{cannot}");
        return;
    }
    let text = std::fs::read_to_string(KNOWN).unwrap_or_default();
    let known: BTreeSet<String> = text
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect();
    let new: Picked = causes
        .iter()
        .filter(|&c| listable(c) && !known.contains(&line(c.0)))
        .collect();
    let fixed: Vec<&String> = known.difference(&found).collect();
    assert!(
        refused.is_empty() && new.is_empty() && fixed.is_empty(),
        "\n{cannot}\n{} new layout findings:\n{}\n{} listed in tests/layout-known.txt but gone, delete these lines:\n{}\n",
        new.len(),
        report(&new, cases.len()),
        fixed.len(),
        fixed.iter().map(|l| format!("{l}\n")).collect::<String>(),
    );
}

/// The long data is no use if the screens go on showing the demo words.
#[test]
fn long_data_is_on_screen() {
    for (name, words) in [
        ("vault-dark", "_FOR_THE_PRODUCTION_BILLING_WEBHOOK"),
        ("contacts-open", "subsidiary.example"),
    ] {
        let scene = all_scenes().into_iter().find(|s| s.0 == name).unwrap();
        let rt = open(&Case {
            data: Data::Long,
            ..Case::new(scene)
        });
        let shown = rt
            .elements()
            .iter()
            .any(|e| e.text.as_deref().is_some_and(|t| t.contains(words)));
        assert!(shown, "{name} does not show the long data");
    }
}

/// A line given for a small or zoomed window, or for long words, is not one for the ordinary window.
#[test]
fn an_exemption_is_only_for_its_kind_of_window() {
    let ordinary = Case::new(all_scenes()[0]);
    assert_eq!(ordinary.window(), "ordinary");
    let small = Case {
        size: (960.0, 600.0),
        ..ordinary
    };
    let zoomed = Case {
        zoom: 1.6,
        ..ordinary
    };
    let long = Case {
        data: Data::Long,
        ..ordinary
    };
    assert_eq!(
        [small.window(), zoomed.window(), long.window()],
        ["stress", "stress", "ordinary-long"]
    );
}
