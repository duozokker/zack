//! Nobody has to look for cut words and overlaps by eye: this draws every screen in every size,
//! zoom, text length and kind of data, and names what a person would see wrong, one sentence each.
//!
//! `layout-known.txt` lists the causes that are there today. A new one fails the test, and so does
//! one that is listed but fixed, so the list only gets shorter.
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

use check::{Finding, Kind, Window, check};
use data::Data;
use rune::{ChromeInsets, Env, Runtime};
use std::collections::{BTreeMap, BTreeSet};
use std::panic::AssertUnwindSafe;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;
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
    ("add-key", |s| {
        s.apply(Act::OpenVault);
        s.apply(Act::AddKey);
    }),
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
    size: (f32, f32),
    zoom: f32,
    stretched: bool,
    data: Data,
    /// The window buttons of a platform that draws them over the app.
    platform: Option<&'static str>,
}
impl Case {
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
            all_scenes()
                .iter()
                .position(|s| s.0 == self.scene.0)
                .unwrap_or(usize::MAX),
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
    settle(&mut rt, case);
    rt
}

fn settle(rt: &mut Runtime<State>, case: &Case) {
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
}

/// Time spent, added up over the threads, in microseconds.
#[derive(Default)]
struct Spent {
    drawing: AtomicU64,
    checking: AtomicU64,
}

/// `window` is the one the last case of this screen and these words was drawn in.
fn findings(window: &mut Option<Runtime<State>>, case: &Case, spent: &Spent) -> Vec<Finding> {
    let drawn = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let started = Instant::now();
        let rt = match window.take() {
            Some(mut rt) => {
                rt.set_viewport(view_of(case), case.zoom);
                settle(&mut rt, case);
                window.insert(rt)
            }
            None => window.insert(open(case)),
        };
        let us = |t: Instant| t.elapsed().as_micros() as u64;
        spent.drawing.fetch_add(us(started), Ordering::Relaxed);
        let started = Instant::now();
        let s = &rt.state;
        let word = |x: String| {
            x.chars()
                .take_while(char::is_ascii_alphanumeric)
                .collect::<String>()
                .to_lowercase()
        };
        // My Issues is the issue list with a filter.
        let screen = match s.screen {
            Screen::My => "issues".into(),
            x => word(format!("{x:?}")),
        };
        let overlay =
            s.ov.as_ref()
                .map_or_else(String::new, |o| word(format!("{o:?}")));
        let names = data::names(&s.db);
        let found = check(
            rt,
            Window {
                zoom: case.zoom,
                viewport: view_of(case),
                screen: &screen,
                overlay: &overlay,
                names: &names,
                buttons: case
                    .platform
                    .map(|p| chrome(p, case.size.0).1.map(|v| v / case.zoom)),
            },
        );
        spent.checking.fetch_add(us(started), Ordering::Relaxed);
        found
    }));
    drawn.unwrap_or_else(|e| {
        *window = None;
        let why = e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        vec![Finding {
            kind: Kind::Crash,
            cause: format!("{} with {}", case.scene.0, case.data.name()),
            what: format!("the app stops with “{why}”"),
            px: 0.0,
        }]
    })
}

/// The app draws its own title bar only if it moves out of the way of the window buttons. A window
/// with the system's title bar above it has nothing to avoid.
fn draws_its_own_frame() -> bool {
    let rects = |platform| {
        let case = Case {
            scene: all_scenes()[0],
            size: SIZES[2],
            zoom: 1.0,
            stretched: false,
            data: Data::Normal,
            platform,
        };
        open(&case)
            .elements()
            .iter()
            .map(|e| e.rect)
            .collect::<Vec<_>>()
    };
    rects(None) != rects(Some("macOS"))
}

/// Everything the checks look at. Themes and accents change none of it.
fn shape(scene: Scene) -> String {
    let mut out = String::new();
    for (data, stretched) in [(Data::Normal, false), (Data::Long, true)] {
        let case = Case {
            scene,
            size: SIZES[2],
            zoom: 1.0,
            stretched,
            data,
            platform: None,
        };
        for e in open(&case).elements() {
            out += &format!(
                "{:?}{}{:?}{:?}{:?}{:?}{}{}{}{};",
                e.key,
                e.role,
                e.text,
                e.label,
                e.rect,
                e.target,
                e.radius,
                e.effective_fill.is_some(),
                e.border_color.is_some(),
                e.clips,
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

fn cases() -> Vec<Case> {
    let only = std::env::var("ZACK_LAYOUT_SCENE").ok();
    let own_frame = draws_its_own_frame();
    let scenes = match &only {
        Some(o) => all_scenes()
            .into_iter()
            .filter(|s| s.0 == o.as_str())
            .collect(),
        None => {
            let (scenes, same) = distinct_scenes();
            println!("drawn once: {}", same.join(", "));
            scenes
        }
    };
    let mut out = vec![];
    for scene in scenes {
        for size in SIZES {
            for zoom in ZOOMS {
                for stretched in [false, true] {
                    for data in Data::ALL {
                        out.push(Case {
                            scene,
                            size,
                            zoom,
                            stretched,
                            data,
                            platform: None,
                        });
                    }
                }
                if own_frame {
                    for platform in ["macOS", "Windows", "GNOME"] {
                        out.push(Case {
                            scene,
                            size,
                            zoom,
                            stretched: false,
                            data: Data::Normal,
                            platform: Some(platform),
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
}
type Causes = BTreeMap<(Kind, String), Cause>;

fn add(causes: &mut Causes, case: &Case, f: Finding) {
    let rank = case.rarity();
    let c = causes.entry((f.kind, f.cause)).or_insert(Cause {
        cases: 0,
        rank: (usize::MAX, true, 0, 0, 0),
        px: 0.0,
        sentence: String::new(),
    });
    c.cases += 1;
    // The most common case, and of those the worst, however the threads finish.
    let sentence = case.sentence(&f.what);
    if (rank, -f.px, &sentence) < (c.rank, -c.px, &c.sentence) {
        (c.rank, c.px, c.sentence) = (rank, f.px, sentence);
    }
}

/// Draws all cases, side by side: each thread takes one screen with one kind of words and resizes
/// its window through the sizes and zooms.
fn run(cases: &[Case], reuse: bool) -> (Causes, Spent) {
    let mut windows: BTreeMap<_, Vec<&Case>> = BTreeMap::new();
    for c in cases {
        let words = (c.scene.0, c.stretched, c.data.name(), c.platform);
        windows.entry(words).or_default().push(c);
    }
    let windows: Vec<_> = windows.into_values().collect();
    let spent = Spent::default();
    let next = AtomicUsize::new(0);
    let causes = Mutex::new(Causes::new());
    let hands = std::thread::available_parallelism().map_or(4, |n| n.get().min(16));
    std::thread::scope(|scope| {
        for _ in 0..hands {
            scope.spawn(|| {
                while let Some(of) = windows.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let mut window = None;
                    for &case in of {
                        if !reuse {
                            window = None;
                        }
                        let found = findings(&mut window, case, &spent);
                        let mut all = causes.lock().unwrap();
                        for f in found {
                            add(&mut all, case, f);
                        }
                    }
                }
            });
        }
    });
    (causes.into_inner().unwrap(), spent)
}

fn line(kind: Kind, cause: &str) -> String {
    format!("{} | {cause}", kind.tag())
}

fn report(causes: &BTreeMap<&(Kind, String), &Cause>, cases: usize) -> String {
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
        for ((_, cause), c) in of {
            let more = match c.cases - 1 {
                0 => String::new(),
                n => format!(" Also in {n} more."),
            };
            out += &format!("- {}{more}\n  `{}`\n", c.sentence, line(kind, cause));
        }
    }
    out
}

#[test]
fn no_new_layout_findings() {
    let started = Instant::now();
    let cases = cases();
    let (causes, spent) = run(&cases, true);
    let seconds = |t: &AtomicU64| t.load(Ordering::Relaxed) / 1_000_000;
    println!(
        "{} windows, {} causes, {:.1} s ({} s drawing, {} s checking)",
        cases.len(),
        causes.len(),
        started.elapsed().as_secs_f32(),
        seconds(&spent.drawing),
        seconds(&spent.checking)
    );
    // TEMPORARY: does a resized window show the same as a fresh one?
    {
        let again = Instant::now();
        let (fresh, spent) = run(&cases, false);
        println!(
            "fresh windows: {} causes, {:.1} s ({} s drawing, {} s checking)",
            fresh.len(),
            again.elapsed().as_secs_f32(),
            seconds(&spent.drawing),
            seconds(&spent.checking)
        );
        for k in fresh.keys().filter(|k| !causes.contains_key(k)) {
            println!(
                "only fresh: {} | {} | {}",
                k.0.tag(),
                k.1,
                fresh[k].sentence
            );
        }
        for k in causes.keys().filter(|k| !fresh.contains_key(k)) {
            println!(
                "only resized: {} | {} | {}",
                k.0.tag(),
                k.1,
                causes[k].sentence
            );
        }
    }
    let all: BTreeMap<_, _> = causes.iter().collect();
    if let Ok(path) = std::env::var("ZACK_LAYOUT_REPORT") {
        std::fs::write(path, report(&all, cases.len())).unwrap();
    }
    if std::env::var_os("ZACK_LAYOUT_SCENE").is_some() {
        println!("{}", report(&all, cases.len()));
        return;
    }
    let found: BTreeSet<String> = causes.keys().map(|(k, c)| line(*k, c)).collect();
    if std::env::var_os("ZACK_LAYOUT_UPDATE").is_some() {
        let head = "# What tests/layout.rs finds today. Fix one, then delete its line.\n\
                    # Never add a line by hand to make a new finding pass.\n";
        let body: String = found.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(KNOWN, format!("{head}{body}")).unwrap();
        return;
    }
    let text = std::fs::read_to_string(KNOWN).unwrap_or_default();
    let known: BTreeSet<String> = text
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect();
    let new: BTreeMap<_, _> = causes
        .iter()
        .filter(|((k, c), _)| !known.contains(&line(*k, c)))
        .collect();
    let fixed: Vec<&String> = known.difference(&found).collect();
    assert!(
        new.is_empty() && fixed.is_empty(),
        "\n{} new layout findings:\n{}\n{} listed in tests/layout-known.txt but gone, delete these lines:\n{}\n",
        new.len(),
        report(&new, cases.len()),
        fixed.len(),
        fixed.iter().map(|l| format!("{l}\n")).collect::<String>(),
    );
}

#[path = "layout/planted.rs"]
mod planted;
