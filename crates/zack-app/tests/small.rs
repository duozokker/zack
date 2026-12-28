//! What a person reads at 960×600, 1280×800 and 1440×900: nothing is cut in the middle of a letter by
//! what lies over it, and no two things touch.
use rune::{Env, Runtime};
use zack_app::model::*;
use zack_app::state::contacts::ContactAct;
use zack_app::state::{Act, PTab, Screen, State};
use zack_app::views;

const SIZES: [(f32, f32); 3] = [(960.0, 600.0), (1280.0, 800.0), (1440.0, 900.0)];
/// The same and what is left of it at 160 %.
const ZOOMED: [((f32, f32), i32); 5] = [
    (SIZES[0], 0),
    (SIZES[1], 0),
    (SIZES[2], 0),
    (SIZES[0], 4),
    (SIZES[1], 4),
];
const MEDIUM: rune::TextStyle = rune::TextStyle::new(13.0, 500.0).lh(20.0).tracking(-0.08);
const LONG: &str = "Forward the reminders of the billing team to the shared inbox and answer everybody who wrote before the end of the week";

fn ui(size: (f32, f32), change: impl FnOnce(&mut State)) -> Runtime<State> {
    zoomed(size, 0, change)
}
/// `steps` of zoom: 4 are 160 %.
fn zoomed((w, h): (f32, f32), steps: i32, change: impl FnOnce(&mut State)) -> Runtime<State> {
    let mut s = State::mock();
    change(&mut s);
    s.pointer = false;
    s.freeze();
    let mut rt = Runtime::new(s, views::view, (w, h), Env::new(true, 1.0));
    rt.update(|s, tx| (0..steps).for_each(|_| zack_app::platform::window::zoom(s, 1, tx)));
    for _ in 0..3 {
        rt.frame(0.0);
    }
    rt
}
fn go(acts: impl IntoIterator<Item = Act>) -> impl FnOnce(&mut State) {
    move |s| acts.into_iter().for_each(|a| s.apply(a))
}
fn by_key(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    let all = rt.elements();
    let e = all.iter().find(|e| e.key.as_deref() == Some(key));
    e.unwrap_or_else(|| panic!("no {key}")).rect
}
fn words(rt: &Runtime<State>, text: &str) -> [f32; 4] {
    let all = rt.elements();
    let e = all.iter().find(|e| e.text.as_deref() == Some(text));
    e.unwrap_or_else(|| panic!("no “{text}”")).rect
}
fn end(r: [f32; 4]) -> f32 {
    r[0] + r[2]
}
fn apart(a: [f32; 4], b: [f32; 4]) -> bool {
    end(a) <= b[0] || end(b) <= a[0] || a[1] + a[3] <= b[1] || b[1] + b[3] <= a[1]
}

/// The switch between list and board.
fn layouts(rt: &Runtime<State>) -> Option<[f32; 4]> {
    let all = rt.elements();
    let e = all.iter().find(|e| e.label.as_deref() == Some("Layout"));
    e.map(|e| e.rect)
}
/// Where what is not covered ends.
fn free(rt: &Runtime<State>) -> f32 {
    let all = rt.elements();
    let over = all.iter().find(|e| e.key.as_deref() == Some("inspector"));
    over.map_or(end(by_key(rt, "panel")), |e| e.rect[0])
}

fn contacts(acts: impl IntoIterator<Item = ContactAct>) -> Vec<Act> {
    let tab = [ContactAct::Tab(true)].into_iter().chain(acts);
    let project = Act::OpenProject("checkout".into());
    std::iter::once(project)
        .chain(tab.map(Act::Contact))
        .collect()
}

/// The panel lies over the right side. Whatever is a list below it ends there and keeps its names.
#[test]
fn a_list_ends_where_the_panel_over_it_begins() {
    let issue = || Act::Open("Z-42".into());
    let lena = || ContactAct::Open("lena".into());
    let all = || Act::Go(Screen::Issues);
    let project = || Act::OpenProject("checkout".into());
    let cycle = [
        Act::Go(Screen::Projects),
        Act::ProjectTab(PTab::Cycles),
        issue(),
    ];
    // What is open, the panel over it, and what scrolls below.
    let screens = [
        ("contacts", contacts([lena()]), "contact", "contacts"),
        (
            "contact board",
            contacts([ContactAct::Board(true), lena()]),
            "contact",
            "contact-board",
        ),
        ("all issues", vec![all(), issue()], "inspector", "issues"),
        (
            "my issues",
            vec![Act::Go(Screen::My), issue()],
            "inspector",
            "issues",
        ),
        (
            "board",
            vec![all(), Act::Board(true), issue()],
            "inspector",
            "board",
        ),
        (
            "project",
            vec![project(), issue()],
            "inspector",
            "project-checkout",
        ),
        ("cycle", cycle.into(), "inspector", "cycles"),
    ];
    for size in SIZES {
        for (what, acts, panel, list) in &screens {
            let rt = ui(size, |s| {
                for i in s.db.issues.iter_mut().map(Arc::make_mut) {
                    i.title = LONG.into();
                }
                for c in s.db.contacts.iter_mut().map(Arc::make_mut) {
                    (c.name, c.company) = (LONG.into(), LONG.into());
                }
                for p in &mut s.db.projects {
                    p.name = LONG.into();
                    p.ms.iter_mut().for_each(|m| m.name = LONG.into());
                }
                s.db.who.iter_mut().for_each(|w| w.name = LONG.into());
                go(acts.clone())(s);
            });
            let what = format!("{what} at {size:?}");
            let left = by_key(&rt, panel)[0];
            let area = by_key(&rt, list);
            assert!((end(area) - left).abs() <= 1.5, "{what}: {area:?}, {left}");
            for t in rt.elements().iter().filter(|e| e.role == "tab") {
                let strip = by_key(&rt, "tabs");
                assert!(end(t.rect) <= end(strip) + 0.5, "{what}: {:?}", t.label);
            }
            if list.ends_with("board") {
                // Its columns go on sideways.
                continue;
            }
            let all = rt.elements();
            let ([start, ..], [_, top, ..]) = (by_key(&rt, "panel"), by_key(&rt, panel));
            let beside = |r: [f32; 4]| r[0] >= start && r[0] < left && r[1] >= top;
            for t in all.iter().filter(|e| e.text.is_some() && beside(e.rect)) {
                assert!(end(t.rect) <= left, "{what}: “{:?}” is cut", t.text);
            }
            let rows = all.iter().filter(|e| {
                e.role == "option" && e.key.as_deref().is_some_and(|k| k.contains('-'))
            });
            let rows: Vec<_> = rows.filter(|e| e.rect[0] < left).collect();
            assert!(rows.len() > 1, "{what}: {} rows", rows.len());
            for row in rows {
                let inside = |r: [f32; 4]| r[1] >= row.rect[1] && r[1] < row.rect[1] + row.rect[3];
                let texts = all.iter().filter(|e| e.text.is_some() && e.rect[0] < left);
                let mut texts: Vec<_> = texts.filter(|e| inside(e.rect)).collect();
                texts.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
                assert!(end(row.rect) <= left, "{what}: a row runs under the panel");
                for two in texts.windows(2) {
                    assert!(apart(two[0].rect, two[1].rect), "{what}: {:?}", two[1].text);
                }
                let name = texts.iter().find(|t| t.text.as_deref() == Some(LONG));
                let wide = name.unwrap_or_else(|| panic!("{what}: no name")).rect[2];
                assert!(wide >= 80.0, "{what}: {wide} for a name");
            }
        }
    }
}

/// Without a panel a list has all of the width.
#[test]
fn a_list_alone_keeps_its_columns() {
    let rt = ui(SIZES[0], go([Act::Go(Screen::Issues)]));
    let (list, panel) = (by_key(&rt, "issues"), by_key(&rt, "panel"));
    assert!((end(list) - end(panel)).abs() <= 1.5);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("filter"))
    );
    let project = rt.state.db.projects[0].name.clone();
    let all = rt.elements();
    let mut names = all.iter().filter(|e| e.text.as_deref() == Some(&*project));
    assert!(
        names.any(|e| e.rect[0] > 420.0),
        "the column of the project"
    );
}

#[test]
fn the_columns_of_the_agents_never_touch() {
    for size in SIZES {
        for id in ["Z-42", "Z-104217"] {
            let rt = ui(size, |s| {
                for a in &mut s.db.agents {
                    (a.state, a.on) = (AgentState::HandingOff, id.into());
                    a.machine = "MacBook Pro in the office".into();
                }
                s.apply(Act::Go(Screen::Agents));
            });
            let on = words(&rt, id);
            let machine = words(&rt, "MacBook Pro in the office");
            assert!(end(on) + 8.0 <= machine[0], "{size:?}: {on:?} {machine:?}");
            assert!(end(words(&rt, "Handing off")) <= on[0], "{size:?}");
        }
    }
}

/// The first thing a new person reads there.
#[test]
fn how_to_connect_an_agent_is_never_cut() {
    for size in SIZES {
        let rt = ui(size, go([Act::Go(Screen::Agents)]));
        let all = rt.elements();
        let line = all.iter().find(|e| {
            let text = e.text.as_deref();
            text.is_some_and(|t| t.starts_with("Paste one prompt"))
        });
        let line = line.unwrap();
        assert!(!line.truncate, "{size:?}: ends with an ellipsis");
        let style = rune::TextStyle::new(13.0, 400.0).lh(20.0).tracking(-0.08);
        let text = line.text.as_deref();
        let high = rune::text::measure(text.unwrap(), &[], style, Some(line.rect[2])).1;
        assert!(line.rect[3] >= high - 1.0, "{size:?}: {:?}", line.rect);
        let row = by_key(&rt, "connect");
        assert!(line.rect[1] >= row[1] && line.rect[1] + line.rect[3] <= row[1] + row[3]);
        assert!(apart(line.rect, by_key(&rt, "copy-prompt")), "{size:?}");
    }
}

/// A long name of a view ends with an ellipsis. With many views the others are reached sideways.
#[test]
fn a_view_is_never_cut_inside_its_name() {
    let beside = [(SIZES[1], 0, true), (SIZES[2], 0, true)];
    let alone = ZOOMED.map(|(size, steps)| (size, steps, false));
    for (size, steps, open) in alone.into_iter().chain(beside) {
        let mut acts = vec![Act::Go(Screen::Issues)];
        acts.extend(open.then(|| Act::Open("Z-42".into())));
        let rt = zoomed(size, steps, go(acts));
        let strip = by_key(&rt, "tabs");
        let all = rt.elements();
        let tabs: Vec<_> = all.iter().filter(|e| e.role == "tab").collect();
        assert_eq!(tabs.len(), 2 + rt.state.db.views.len());
        for t in tabs {
            assert!(end(t.rect) <= end(strip) + 0.5, "{size:?}: {:?}", t.label);
        }
        for short in ["All", "Active"] {
            let is = rune::text::measure(short, &[], MEDIUM, None).0;
            assert!(words(&rt, short)[2] >= is - 0.5, "{size:?}: {short} is cut");
        }
    }
    let rt = ui(SIZES[0], |s| {
        for n in 0..12 {
            let mut v = s.db.views[0].clone();
            v.name = format!("Customer view number {n}");
            s.db.views.push(v);
        }
        s.apply(Act::Go(Screen::Issues));
    });
    let all = rt.elements();
    let strip = all.iter().find(|e| e.key.as_deref() == Some("tabs"));
    assert!(strip.unwrap().scroll_axes[0], "it scrolls");
    let last = words(&rt, "Customer view number 11");
    assert!(last[2] >= 50.0, "{last:?}: nothing of the name is left");
}

/// Today never covers the name of another month, and its own month is always named by one of both.
#[test]
fn every_month_of_the_roadmap_can_be_read() {
    for size in SIZES {
        for day in [30, 33, 41, 44, 45, 52, 56, 60] {
            let today = format!("Dec {}", day - 29);
            let rt = ui(size, |s| {
                (s.db.timeline.today, s.db.timeline.today_label) = (day, today.clone());
                s.apply(Act::Go(Screen::Projects));
                s.apply(Act::ProjectTab(PTab::Roadmap));
            });
            let now = words(&rt, &today);
            let all = rt.elements();
            for m in ["Nov", "Dec", "Jan", "Feb", "Mar"] {
                let name = all.iter().find(|e| e.text.as_deref() == Some(m));
                match name {
                    Some(e) => assert!(apart(e.rect, now), "{size:?} {today} covers {m}"),
                    None => assert_eq!(m, "Dec", "{size:?} {today}"),
                }
            }
        }
    }
}

/// Data of a real company is long.
#[test]
fn long_words_stay_in_their_column() {
    for size in SIZES {
        let rt = ui(size, |s| {
            for p in s.db.pages.iter_mut().map(Arc::make_mut) {
                for f in &mut p.facts {
                    (f.text, f.source) =
                        (LONG.into(), "Customer onboarding and billing 2027".into());
                }
            }
            s.apply(Act::OpenPage("payments".into()));
        });
        let all = rt.elements();
        let of = |text: &str| -> Vec<[f32; 4]> {
            let found = all.iter().filter(|e| e.text.as_deref() == Some(text));
            found.map(|e| e.rect).collect()
        };
        let (facts, sources) = (of(LONG), of("Customer onboarding and billing 2027"));
        assert!(!facts.is_empty() && facts.len() == sources.len());
        for (f, source) in facts.iter().zip(&sources) {
            assert!(
                apart(*f, *source) && f[2] > 120.0,
                "{size:?} {f:?} {source:?}"
            );
        }

        let rt = ui(size, |s| {
            for i in s.db.issues.iter_mut().map(Arc::make_mut) {
                i.title = LONG.into();
            }
            go(contacts([]))(s);
        });
        let all = rt.elements();
        let steps = all.iter().filter(|e| e.text.as_deref() == Some(LONG));
        let steps: Vec<_> = steps.map(|e| e.rect).collect();
        assert!(!steps.is_empty());
        for step in steps {
            let row = all.iter().filter(|e| e.rect[0] > step[0] + 1.0);
            let row = row.filter(|e| e.text.is_some() && (e.rect[1] - step[1]).abs() < 12.0);
            for x in row {
                assert!(apart(step, x.rect), "{size:?}: {:?}", x.text);
            }
        }

        let rt = ui(size, |s| {
            for c in &mut s.db.vault {
                (c.name, c.last) = (LONG.into(), LONG.into());
            }
            s.apply(Act::OpenVault);
        });
        let panel = by_key(&rt, "panel");
        let (name, used) = (
            words(&rt, LONG),
            words(&rt, &format!("Last used by {LONG}")),
        );
        assert!(end(name) <= used[0] && end(used) <= end(panel), "{size:?}");
        let keys = format!("{} keys", rt.state.db.vault[0].keys.len());
        assert!(apart(words(&rt, &keys), used), "{size:?}");
    }
}

/// However many views there are and however short their names, the tools beside them stay.
#[test]
fn many_short_views_leave_the_tools_in_the_window() {
    for (size, steps) in ZOOMED {
        for open in [false, true] {
            let rt = zoomed(size, steps, |s| {
                let names = "Q1 Q2 Q3 Q4 Bugs Ops API UI DB QA P0 P1 Sec Doc";
                // One long name among them would already let all of them shrink.
                let one = s.db.views[0].clone();
                let views = names.split(' ').map(|name| {
                    let mut v = one.clone();
                    v.name = name.into();
                    v
                });
                s.db.views = views.collect();
                s.apply(Act::Go(Screen::Issues));
                if open {
                    s.apply(Act::Open("Z-42".into()));
                }
            });
            let what = format!("{size:?} {steps} open {open}");
            if open && steps > 0 {
                // The panel has nearly all of the window, so the list stays whole below it.
                continue;
            }
            let (strip, filter) = (by_key(&rt, "tabs"), by_key(&rt, "filter"));
            assert!(strip[2] >= 30.0, "{what}: {strip:?}");
            assert!(end(strip) <= filter[0], "{what}: {strip:?} {filter:?}");
            let last = layouts(&rt).unwrap_or(filter);
            assert!(end(filter) <= last[0] || last == filter, "{what}");
            assert!(end(last) <= free(&rt), "{what}: {last:?}");
        }
    }
}

/// List or board can always be chosen. Only beside an open issue the switch may go.
#[test]
fn a_list_alone_can_always_become_a_board() {
    let screens = [
        ("all", vec![Act::Go(Screen::Issues)]),
        ("my", vec![Act::Go(Screen::My)]),
        ("contacts", contacts([])),
    ];
    for (size, steps) in ZOOMED {
        for (what, acts) in &screens {
            let mut rt = zoomed(size, steps, go(acts.clone()));
            let what = format!("{what} at {size:?} {steps}");
            let [x, y, w, h] = layouts(&rt).unwrap_or_else(|| panic!("{what}: no switch"));
            assert!(x + w <= free(&rt), "{what}");
            let all = rt.elements();
            let parts: Vec<_> = all.iter().filter(|e| e.role == "radio").collect();
            let names: Vec<_> = parts.iter().filter_map(|e| e.label.as_deref()).collect();
            assert_eq!(names, ["List", "Board"], "{what}");
            let (x, y) = (x + w - 12.0, y + h / 2.0);
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.1);
            let on = rt.state.board || rt.state.contacts.board;
            assert!(on, "{what}: a press does nothing");
        }
    }
}

/// The filters that are on, and the way to keep them, beside an open issue.
#[test]
fn every_filter_can_be_reached_beside_an_open_issue() {
    for (size, steps) in ZOOMED {
        for open in [false, true] {
            if open && steps > 0 {
                continue;
            }
            let rt = zoomed(size, steps, |s| {
                s.apply(Act::Go(Screen::Issues));
                s.apply(Act::SetFilter(Filter {
                    st: Some(St::Needs),
                    project: Some("checkout".into()),
                    high: true,
                    ..Filter::default()
                }));
                if open {
                    s.apply(Act::Open("Z-42".into()));
                }
            });
            let what = format!("{size:?} {steps} open {open}");
            let all = rt.elements();
            let mut bar: Vec<_> = all
                .iter()
                .filter(|e| {
                    let label = e.label.as_deref().unwrap_or_default();
                    label.starts_with("Remove filter") || label == "Save view"
                })
                .map(|e| e.rect)
                .collect();
            assert_eq!(bar.len(), 4, "{what}");
            let list = by_key(&rt, "issues");
            while let Some(a) = bar.pop() {
                assert!(end(a) <= free(&rt), "{what}: {a:?}");
                assert!(a[1] + a[3] <= list[1], "{what}: {a:?} over the list");
                assert!(bar.iter().all(|b| apart(a, *b)), "{what}: {a:?}");
            }
        }
    }
}

/// An issue opened from a contact lies over the header of the project like any other.
#[test]
fn the_header_of_contacts_ends_at_an_open_issue() {
    for size in SIZES {
        for board in [false, true] {
            let rt = ui(size, |s| {
                go(contacts([
                    ContactAct::Board(board),
                    ContactAct::Open("lena".into()),
                ]))(s);
                s.apply(Act::Open("Z-58".into()));
            });
            let free = free(&rt);
            let what = format!("{size:?} board {board}");
            let all = rt.elements();
            let tabs: Vec<_> = all.iter().filter(|e| e.role == "tab").collect();
            assert!(!tabs.is_empty(), "{what}");
            for t in tabs {
                assert!(end(t.rect) <= free, "{what}: {:?} {:?}", t.label, t.rect);
            }
            if let Some(r) = layouts(&rt) {
                assert!(end(r) <= free, "{what}: {r:?}");
            }
        }
    }
}

/// The header of a project gets higher beside the panel. The row somebody pressed stays in sight.
#[test]
fn the_pressed_row_stays_in_sight() {
    let mut rt = ui(SIZES[0], go([Act::OpenProject("checkout".into())]));
    let bottom = |rt: &Runtime<State>| {
        let list = by_key(rt, "project-checkout");
        list[1] + list[3]
    };
    let all = rt.elements();
    let rows = all.iter().filter(|e| {
        let key = e.key.as_deref().unwrap_or_default();
        key.starts_with("row-") && e.rect[1] + e.rect[3] <= bottom(&rt)
    });
    let last = rows.last().expect("a row in sight");
    let (key, [x, y, _, h]) = (last.key.clone().unwrap(), last.rect);
    let (x, y) = (x + 120.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    // The panel slides in, and the row is there when it stands.
    for n in 1..30 {
        rt.frame(0.02 * f64::from(n));
    }
    assert!(rt.state.open.is_some());
    let row = by_key(&rt, &key);
    let list = by_key(&rt, "project-checkout");
    assert!(
        row[1] >= list[1] && row[1] + row[3] <= bottom(&rt) + 0.5,
        "{row:?} in {list:?}"
    );
}

/// The row somebody presses or opens with Enter, and where it is drawn on every frame from there on.
/// The issue opens beside the list and what stands above it gets higher.
fn opened(rt: &mut Runtime<State>, list: &str, enter: bool) -> Vec<[f32; 4]> {
    rt.hooks.on_key_capture = Some(zack_app::keys::capture);
    let area = by_key(rt, list);
    let all = rt.elements();
    let mut rows = all.iter().filter(|e| {
        let key = e.key.as_deref().unwrap_or_default();
        key.starts_with("row-") && e.rect[1] + e.rect[3] <= area[1] + area[3]
    });
    let last = rows.next_back().expect("a row in sight");
    let (key, [x, y, _, h]) = (last.key.clone().unwrap(), last.rect);
    let start = rt.presented(&key).expect("it is drawn").0;
    if enter {
        rt.state.cur = key["row-".len()..].into();
        rt.key(rune::KeyEvent {
            key: rune::Key::Enter,
            mods: rune::Mods::default(),
        });
    } else {
        press(rt, x + 120.0, y + h / 2.0);
    }
    std::iter::once(start)
        .chain(frames(rt, &key, 0.0))
        .collect()
}
fn press(rt: &mut Runtime<State>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
}
/// An element for half a second, from the second `from` on.
fn frames(rt: &mut Runtime<State>, key: &str, from: f64) -> Vec<[f32; 4]> {
    let at = (1..30).map(|n| {
        rt.frame(from + f64::from(n) / 60.0);
        rt.presented(key).expect("it is drawn").0
    });
    at.collect()
}
/// A page of a project whose header wraps beside a panel, and a list whose filters do.
fn growing() -> Vec<(&'static str, Box<Runtime<State>>)> {
    let filtered = ui(SIZES[0], |s| {
        let one = s.db.issue("Z-42").unwrap().clone();
        for i in s.db.issues.iter_mut().map(Arc::make_mut) {
            (i.st, i.project, i.prio) = (one.st, one.project.clone(), one.prio);
        }
        s.apply(Act::Go(Screen::Issues));
        s.apply(Act::SetFilter(Filter {
            st: Some(one.st),
            project: Some(one.project),
            high: true,
            ..Filter::default()
        }));
    });
    let project = ui(SIZES[0], go([Act::OpenProject("checkout".into())]));
    vec![
        ("project-checkout", Box::new(project)),
        ("issues", Box::new(filtered)),
    ]
}

/// It never goes up and down again under the pointer, and what the panel holds still slides in.
#[test]
fn a_pressed_row_never_bounces() {
    for (list, mut rt) in growing() {
        let top = by_key(&rt, list);
        let ys: Vec<_> = opened(&mut rt, list, false).iter().map(|r| r[1]).collect();
        let grown = by_key(&rt, list) != top || list.starts_with("project");
        assert!(grown, "{list}: nothing got higher");
        let still = ys.iter().all(|y| (y - ys[0]).abs() <= 1.0);
        assert!(still, "{list}: {ys:?}");
    }
    let mut rt = ui(SIZES[0], go([Act::OpenProject("checkout".into())]));
    let [x, y, _, h] = by_key(&rt, "row-Z-42");
    press(&mut rt, x + 120.0, y + h / 2.0);
    // The panel stands there at once, and what it holds slides in.
    let mut held = vec![];
    for n in 1..30 {
        rt.frame(f64::from(n) / 60.0);
        held.push(["inspector", "issue-title"].map(|k| rt.presented(k).expect("it is drawn").0[0]));
    }
    assert!(held.iter().all(|x| x[0] == held[0][0]), "{held:?}");
    assert!(held[0][1] > held[28][1] + 1.0, "it slides: {held:?}");
}

/// Opening and closing an issue leaves the page of the project where it was.
#[test]
fn a_page_does_not_creep() {
    let (list, mut rt) = growing().into_iter().next().unwrap();
    let ys = opened(&mut rt, list, false);
    let open = rt.state.open.clone().unwrap();
    for n in [1.0, 3.0, 5.0] {
        rt.update(|s, tx| s.run(Act::Close, tx));
        let row = *frames(&mut rt, &format!("row-{open}"), n).last().unwrap();
        assert!((row[1] - ys[0][1]).abs() <= 1.0, "{row:?}, {:?}", ys[0]);
        press(&mut rt, row[0] + 120.0, row[1] + row[3] / 2.0);
        frames(&mut rt, "inspector", n + 1.0);
        assert_eq!(rt.state.open.as_ref(), Some(&open));
    }
}

fn seen(rt: &Runtime<State>, list: &str, row: &str, what: &str) {
    let ([_, top, _, h], row) = (by_key(rt, list), by_key(rt, row));
    let inside = row[1] >= top && row[1] + row[3] <= top + h + 0.5;
    assert!(inside, "{what}: {row:?} in {:?}", (top, top + h));
}
#[test]
fn a_row_opened_with_a_key_is_in_sight() {
    for (list, mut rt) in growing() {
        opened(&mut rt, list, true);
        let row = format!("row-{}", rt.state.open.clone().expect("Enter opens it"));
        seen(&rt, list, &row, "Enter");
        for (n, key) in [
            (1.0, rune::Key::Up),
            (2.0, rune::Key::Down),
            (3.0, rune::Key::Down),
        ] {
            rt.key(rune::KeyEvent {
                key,
                mods: rune::Mods::default(),
            });
            frames(&mut rt, "inspector", n);
            let row = format!("row-{}", rt.state.open.clone().unwrap());
            seen(&rt, list, &row, "the next one");
        }
    }
}
/// The palette and a link run the same action, by hand or by key.
#[test]
fn a_row_opened_from_elsewhere_is_in_sight() {
    for by_hand in [false, true] {
        for (list, mut rt) in growing() {
            let all = rt.elements();
            let keys = all.iter().filter_map(|e| e.key.as_deref());
            let mut rows = keys.filter(|k| k.starts_with("row-"));
            let row = rows.next_back().unwrap();
            let id = row["row-".len()..].to_string();
            rt.update(|s, tx| {
                s.pointer = by_hand;
                s.run(Act::Open(id.clone()), tx);
            });
            frames(&mut rt, "inspector", 0.0);
            seen(&rt, list, row, "from elsewhere");
        }
    }
}
#[test]
fn the_row_of_an_opened_contact_is_in_sight() {
    for by_hand in [false, true] {
        let mut rt = ui((960.0, 600.0), |s| {
            let one = (*s.db.contacts[0]).clone();
            s.db.contacts.extend((0..40).map(|n| {
                let mut c = one.clone();
                (c.id, c.name) = (format!("more-{n}"), format!("Person {n}"));
                c.into()
            }));
            go(contacts([]))(s);
        });
        rt.update(|s, tx| {
            s.pointer = by_hand;
            s.run(Act::Contact(ContactAct::Open("more-39".into())), tx);
        });
        frames(&mut rt, "contact", 0.0);
        seen(&rt, "contacts", "contact-more-39", "a contact");
    }
}
