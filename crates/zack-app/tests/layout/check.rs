//! What a person would see wrong in one drawn window, read from the element tree.
//!
//! All geometry is in the view's points. A finding reports on-screen pixels, which are points times
//! the zoom. A finding is named by its cause: the part of the app and the name the view gives the
//! field (`test_id`), never its words, its place or a number of pixels. So two broken fields never
//! share a line of the list, and a line stays the same while the app changes around it.
use rune::{ElementInfo, Pick, Runtime};
use std::collections::HashMap;

/// Ordered by how bad it is for a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Crash,
    WindowButtons,
    Covered,
    Outside,
    Overlap,
    NoRoom,
    Cut,
    Spill,
    SmallTarget,
}
impl Kind {
    pub const ALL: [Kind; 9] = [
        Kind::Crash,
        Kind::WindowButtons,
        Kind::Covered,
        Kind::Outside,
        Kind::Overlap,
        Kind::NoRoom,
        Kind::Cut,
        Kind::Spill,
        Kind::SmallTarget,
    ];
    /// The word in the list of known findings.
    pub fn tag(self) -> &'static str {
        match self {
            Kind::Crash => "crash",
            Kind::WindowButtons => "window-buttons",
            Kind::Covered => "covered",
            Kind::Outside => "outside",
            Kind::Overlap => "overlap",
            Kind::NoRoom => "no-room",
            Kind::Cut => "cut",
            Kind::Spill => "spill",
            Kind::SmallTarget => "small-target",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Kind::Crash => "The window does not draw",
            Kind::WindowButtons => "Under the window's own buttons",
            Kind::Covered => "Something lies over a control",
            Kind::Outside => "A control is outside the window or cut away",
            Kind::Overlap => "Words lie over words or controls",
            Kind::NoRoom => "Content has no room left",
            Kind::Cut => "Words are cut without an ellipsis",
            Kind::Spill => "Words or boxes stick out of their card",
            Kind::SmallTarget => "A click target is under 24 px",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub kind: Kind,
    /// The part of the app and the name of the field.
    pub cause: String,
    /// False when the view gives the field no name, so the finding cannot be listed.
    pub named: bool,
    /// The end of the sentence, after the scene and size.
    pub what: String,
    /// On-screen pixels, for sorting the worst case to the front.
    pub px: f32,
}

/// One drawn window.
pub struct Window<'a> {
    pub zoom: f32,
    pub viewport: (f32, f32),
    /// The screen, and the dialog or menu over it. A cause is named after the one it lives in, so
    /// a fault of the screen behind a dialog is not counted again under the dialog.
    pub screen: &'a str,
    pub overlay: &'a str,
    /// The system's own window buttons, `[left, top, right, bottom]`.
    pub buttons: Option<[f32; 4]>,
}

/// Things that float above the screen. Each is a layer of its own: it may lie over the screen,
/// never over itself.
const LAYERS: [&str; 8] = [
    "layer",
    "theme-popover",
    "team",
    "toast",
    "menu",
    "inspector",
    "contact",
    "capsule",
];
const CONTROLS: [&str; 10] = [
    "button", "radio", "tab", "checkbox", "option", "menuitem", "link", "switch", "textbox",
    "combobox",
];
/// What may be off by rounding.
const SLACK: f32 = 1.0;
const TARGET: f32 = 24.0;

/// `[left, top, right, bottom]`.
type Edges = [f32; 4];
fn edges([x, y, w, h]: [f32; 4]) -> Edges {
    [x, y, x + w, y + h]
}
fn overlap(a: Edges, b: Edges) -> (f32, f32) {
    (
        a[2].min(b[2]) - a[0].max(b[0]),
        a[3].min(b[3]) - a[1].max(b[1]),
    )
}

struct Page<'a> {
    all: Vec<ElementInfo>,
    /// Where each element's path sits in `all`.
    paths: HashMap<String, usize>,
    w: Window<'a>,
}

/// Where an element ends up after its ancestors.
struct Seen {
    /// Lost on the left or right, and on the top or bottom, and to whom.
    lost: [(f32, Option<usize>); 2],
    /// Somewhere along a list, not on screen right now.
    scrolled_away: bool,
}

impl Page<'_> {
    fn up(&self, i: usize) -> impl Iterator<Item = usize> {
        std::iter::successors(self.all[i].parent, |&p| self.all[p].parent)
    }
    fn gone(&self, i: usize) -> bool {
        let e = &self.all[i];
        e.exiting || e.virtual_extent || e.opacity * e.layer_opacity < 0.05
    }
    fn words(&self, i: usize) -> Option<&str> {
        let e = &self.all[i];
        e.text.as_deref().filter(|t| !t.trim().is_empty())
    }
    fn control(&self, i: usize) -> bool {
        let e = &self.all[i];
        // The box around a text field passes its clicks on; the field in it is the control.
        let passes_on =
            e.role == "textbox" && self.inside(i).any(|j| self.all[j].role == "textbox");
        (CONTROLS.contains(&e.role) || e.focusable) && !passes_on
    }
    /// Where a click reaches control `i`: the box around a text field counts for the field.
    fn target(&self, i: usize) -> [f32; 2] {
        let around = self.up(i).find(|&p| self.all[p].role == "textbox");
        match around.filter(|_| self.all[i].role == "textbox") {
            Some(p) => [self.all[p].rect[2], self.all[p].rect[3]],
            None => [self.all[i].target[2], self.all[i].target[3]],
        }
    }
    fn inside(&self, i: usize) -> impl Iterator<Item = usize> {
        (i + 1..self.all.len()).take_while(move |&j| self.up(j).any(|p| p == i))
    }
    /// The element in a sentence, with the words it shows.
    fn said(&self, i: usize) -> String {
        let show = |t: &str| match t.char_indices().nth(40) {
            Some((at, _)) => format!("{}…", &t[..at]),
            None => t.to_string(),
        };
        let e = &self.all[i];
        let named = e.label.as_deref().or(e.accessible_name.as_deref());
        let named = named.filter(|n| !n.is_empty());
        if let Some(n) = named.filter(|_| self.control(i)) {
            format!("{} “{}”", e.role, show(n))
        } else if let Some(t) = self.words(i) {
            format!("text “{}”", show(t))
        } else if let Some(n) = named {
            format!("{} “{}”", e.role, show(n))
        } else if let Some(t) = self.inside(i).find_map(|j| self.words(j)) {
            format!("{} around “{}”", e.role, show(t))
        } else {
            e.role.to_string()
        }
    }
    fn layer(&self, i: usize) -> Option<&str> {
        std::iter::once(i)
            .chain(self.up(i))
            .filter_map(|j| self.all[j].key.as_deref())
            .find(|k| LAYERS.contains(k))
    }
    fn sort(&self, i: usize) -> &'static str {
        if self.control(i) {
            "control"
        } else if self.words(i).is_some() {
            "text"
        } else if self.all[i].role == "image" {
            "image"
        } else {
            "box"
        }
    }
    /// The `test_id` of `i`. One that starts with a dot names a part of the nearest named element
    /// around it, such as the label of whichever button it is.
    fn id(&self, i: usize) -> Option<String> {
        let id = self.all[i].test_id.as_deref()?;
        if !id.starts_with('.') {
            return Some(id.into());
        }
        let owner = self.up(i).find(|&p| self.all[p].test_id.is_some())?;
        Some(self.id(owner)? + id)
    }
    /// The name the view gives this field. An element without one of its own goes by the nearest
    /// named one around it, but only while it is the only one of its sort in there. What a drawing
    /// is made of goes by the keys its library gives the parts.
    fn field(&self, i: usize) -> Option<String> {
        if self.all[i].test_id.is_some() {
            return self.id(i);
        }
        let owner = self.up(i).find(|&p| self.all[p].test_id.is_some())?;
        let name = self.id(owner)?;
        if self.all[owner].role == "image" {
            let part = std::iter::once(i)
                .chain(self.up(i))
                .take_while(|&p| p != owner)
                .find_map(|p| self.all[p].key.as_deref());
            if let Some(part) = part.and_then(|k| k.split('.').next()) {
                return Some(format!("{name}/{part}"));
            }
        }
        let sort = self.sort(i);
        let alike = self
            .inside(owner)
            .filter(|&j| !self.gone(j) && self.sort(j) == sort)
            .count();
        (alike == 1).then(|| format!("{name}:{sort}"))
    }
    fn region(&self, i: usize) -> &str {
        match self.layer(i) {
            Some("layer" | "menu") => self.w.overlay,
            Some(k) => k,
            None if std::iter::once(i)
                .chain(self.up(i))
                .any(|j| self.all[j].key.as_deref() == Some("sidebar")) =>
            {
                "sidebar"
            }
            None => self.w.screen,
        }
    }
    /// A finding about element `i`, or about `i` and `other` together.
    fn finding(
        &self,
        kind: Kind,
        i: usize,
        other: Option<usize>,
        end: bool,
        what: String,
        px: f32,
    ) -> Finding {
        let fields: Vec<Option<String>> = std::iter::once(i)
            .chain(other)
            .map(|j| self.field(j))
            .collect();
        let named = fields.iter().all(Option::is_some);
        let cause = if named {
            let fields: Vec<String> = fields.into_iter().flatten().collect();
            let end = if end { " at the end" } else { "" };
            format!("{} > {}{end}", self.region(i), fields.join(" × "))
        } else {
            let paths: Vec<String> = std::iter::once(i)
                .chain(other)
                .filter(|&j| self.field(j).is_none())
                .map(|j| format!("{} at {}", self.said(j), self.all[j].path))
                .collect();
            format!("{} > {}", self.region(i), paths.join(" and "))
        };
        Finding {
            kind,
            cause,
            named,
            what,
            px,
        }
    }

    /// Follows the ancestors: a scrolling one brings its content back, a clipping one takes it away,
    /// the window takes the rest.
    fn seen(&self, i: usize, mut r: Edges) -> Seen {
        let mut lost = [(0.0f32, None); 2];
        let mut scrolled_away = false;
        let mut free = [false; 2];
        for p in self.up(i) {
            let a = &self.all[p];
            let b = edges(a.rect);
            for axis in 0..2 {
                let (lo, hi) = (axis, axis + 2);
                if a.scroll_axes[axis] {
                    let (from, to) = (r[lo].max(b[lo]), r[hi].min(b[hi]));
                    scrolled_away |= to - from <= SLACK;
                    (r[lo], r[hi]) = if to > from {
                        (from, to)
                    } else {
                        (b[lo], b[hi])
                    };
                    free[axis] = true;
                } else if a.clips && !free[axis] {
                    let cut = (b[lo] - r[lo]).max(0.0) + (r[hi] - b[hi]).max(0.0);
                    if cut > lost[axis].0 {
                        lost[axis] = (cut, Some(p));
                    }
                    r[lo] = r[lo].clamp(b[lo], b[hi]);
                    r[hi] = r[hi].clamp(b[lo], b[hi]);
                }
            }
        }
        for axis in 0..2 {
            let (lo, hi) = (axis, axis + 2);
            let end = [self.w.viewport.0, self.w.viewport.1][axis];
            let cut = (-r[lo]).max(0.0) + (r[hi] - end).max(0.0);
            if cut > lost[axis].0 {
                lost[axis] = (cut, None);
            }
            r[lo] = r[lo].clamp(0.0, end);
            r[hi] = r[hi].clamp(0.0, end);
        }
        Seen {
            lost,
            scrolled_away,
        }
    }
    /// The part on screen now.
    fn now(&self, i: usize, r: Edges) -> Edges {
        let v = edges(self.all[i].visible);
        let (w, h) = (self.w.viewport.0, self.w.viewport.1);
        [
            r[0].max(v[0]).max(0.0),
            r[1].max(v[1]).max(0.0),
            r[2].min(v[2]).min(w),
            r[3].min(v[3]).min(h),
        ]
    }

    /// Where the letters of a text are: inside its padding, as wide as they were shaped.
    fn letters(&self, i: usize) -> Option<(Edges, [f32; 2], [f32; 2])> {
        let e = &self.all[i];
        let [tw, th] = e.text_size?;
        self.words(i)?;
        let [l, t, r, b] = e.inset;
        let [x, y, w, h] = e.rect;
        let room = [(w - l - r).max(0.0), (h - t - b).max(0.0)];
        let wide = if e.truncate { tw.min(room[0]) } else { tw };
        let high = if e.truncate { th.min(room[1]) } else { th };
        Some(([x + l, y + t, x + l + wide, y + t + high], [tw, th], room))
    }

    fn texts(&self, out: &mut Vec<Finding>) {
        let k = self.w.zoom;
        for i in 0..self.all.len() {
            if self.gone(i) {
                continue;
            }
            let Some((ink, [tw, _], room)) = self.letters(i) else {
                continue;
            };
            let e = &self.all[i];
            let seen = self.seen(i, ink);
            if seen.scrolled_away {
                continue;
            }
            let mut add = |kind, what: String, px: f32| {
                out.push(self.finding(kind, i, None, false, what, px * k))
            };
            let text = format!("the {}", self.said(i));
            // An ellipsis needs a few letters in front of it to say anything.
            let letter = tw / self.words(i).map_or(1, |t| t.chars().count()) as f32;
            if e.truncate && e.text_cut && room[0] < 4.0 * letter && tw > room[0] + SLACK {
                add(
                    Kind::Cut,
                    format!(
                        "{text} is shortened to nothing, {:.0} px are left for it",
                        room[0] * k
                    ),
                    tw - room[0],
                );
                continue;
            }
            let mut cut = false;
            for (axis, way) in [(0, "sideways"), (1, "top or bottom")] {
                let (px, by) = seen.lost[axis];
                if px > SLACK + axis as f32 {
                    let by = by.map_or("the window".into(), |p| self.holder(p));
                    add(
                        Kind::Cut,
                        format!(
                            "{text} is cut {way} by {:.0} px by {by}, without an ellipsis",
                            px * k
                        ),
                        px,
                    );
                    cut = true;
                }
            }
            if cut {
                continue;
            }
            // The nearest thing around it that a person sees as a box.
            let card = self.up(i).find(|&p| {
                let a = &self.all[p];
                a.border_color.is_some() || a.effective_fill.is_some() && a.radius > 0.0 || a.clips
            });
            if let Some(p) = card {
                let b = edges(self.all[p].rect);
                let scroll =
                    self.up(i)
                        .take_while(|&q| q != p)
                        .chain([p])
                        .fold([false; 2], |s, q| {
                            [
                                s[0] || self.all[q].scroll_axes[0],
                                s[1] || self.all[q].scroll_axes[1],
                            ]
                        });
                let x = (b[0] - ink[0]).max(ink[2] - b[2]);
                let y = (b[1] - ink[1]).max(ink[3] - b[3]);
                let out_by = [x, y - 1.0]
                    .iter()
                    .enumerate()
                    .filter(|(axis, _)| !scroll[*axis])
                    .fold(0.0f32, |m, (_, v)| m.max(*v));
                if out_by > SLACK {
                    add(
                        Kind::Spill,
                        format!(
                            "{text} sticks {:.0} px out of {}",
                            out_by * k,
                            self.holder(p)
                        ),
                        out_by,
                    );
                }
            }
        }
    }
    /// Bordered, or filled with round corners: a person sees where it ends.
    fn boxed(&self, i: usize) -> bool {
        let e = &self.all[i];
        e.border_color.is_some() || e.effective_fill.is_some() && e.radius > 0.0
    }

    /// A box wider than the card it sits in, such as a row of buttons hanging over its edge. A card
    /// that clips takes the rest away instead, which the other checks see.
    fn boxes(&self, out: &mut Vec<Finding>) {
        for i in 0..self.all.len() {
            let [x, _, w, h] = self.all[i].rect;
            // Dots and small badges hang over an edge on purpose.
            if self.gone(i) || !self.boxed(i) || w < 16.0 || h < 16.0 {
                continue;
            }
            let Some(p) = self.up(i).find(|&p| self.boxed(p) || self.all[p].clips) else {
                continue;
            };
            let card = &self.all[p];
            let scrolls = self
                .up(i)
                .take_while(|&q| q != p)
                .chain([p])
                .any(|q| self.all[q].scroll_axes[0]);
            if card.clips || scrolls || self.layer(i) != self.layer(p) {
                continue;
            }
            let b = edges(card.rect);
            let out_by = (b[0] - x).max(x + w - b[2]);
            if out_by > 2.0 * SLACK {
                let what = format!(
                    "the {} sticks {:.0} px out of {}",
                    self.said(i),
                    out_by * self.w.zoom,
                    self.holder(p)
                );
                out.push(self.finding(Kind::Spill, i, None, false, what, out_by * self.w.zoom));
            }
        }
    }

    /// The element around, in words.
    fn holder(&self, p: usize) -> String {
        match self.all[p].key.as_deref() {
            Some(k) => format!("“{k}”"),
            None => "the box around it".into(),
        }
    }

    /// Words on words, and words that run into a control or a picture.
    fn overlaps(&self, out: &mut Vec<Finding>) {
        let mut inks: Vec<(usize, Edges, bool)> = vec![];
        let mut things: Vec<(usize, Edges)> = vec![];
        for i in 0..self.all.len() {
            if self.gone(i) {
                continue;
            }
            if let Some((ink, [tw, _], room)) = self.letters(i) {
                let now = self.now(i, ink);
                let (w, h) = (now[2] - now[0], now[3] - now[1]);
                if w > SLACK && h > SLACK {
                    let runs_over = !self.all[i].truncate && tw > room[0] + SLACK;
                    inks.push((i, now, runs_over));
                }
            } else if self.control(i) || self.all[i].role == "image" || self.boxed(i) {
                let now = self.now(i, edges(self.all[i].rect));
                if now[2] - now[0] > SLACK && now[3] - now[1] > SLACK {
                    things.push((i, now));
                }
            }
        }
        let family = |a: usize, b: usize| self.up(a).any(|p| p == b) || self.up(b).any(|p| p == a);
        let k = self.w.zoom;
        let mut add = |a: usize, b: usize, x: f32, y: f32| {
            let what = format!(
                "the {} and the {} lie over each other by {:.0}×{:.0} px",
                self.said(a),
                self.said(b),
                x * k,
                y * k
            );
            out.push(self.finding(Kind::Overlap, a, Some(b), false, what, x.min(y) * k));
        };
        // Line boxes are taller than letters, so lines may share a little height.
        let real = |x: f32, y: f32| x > SLACK + 0.5 && y > 3.0;
        for (n, &(a, ra, over)) in inks.iter().enumerate() {
            for &(b, rb, _) in &inks[n + 1..] {
                let (x, y) = overlap(ra, rb);
                if real(x, y)
                    && self.layer(a) == self.layer(b)
                    && !family(a, b)
                    && !self.painted_over(a, ra, b)
                    && !self.inline(a, b)
                    && !self.inline(b, a)
                {
                    add(a, b, x, y);
                }
            }
            for &(b, rb) in &things {
                let (x, y) = overlap(ra, rb);
                // Centered and right-set words sit elsewhere in their box, so only words that are
                // too wide for theirs are held against what stands beside them.
                if over
                    && real(x, y)
                    && self.layer(a) == self.layer(b)
                    && !family(a, b)
                    && !self.labels(a, b)
                {
                    add(a, b, x, y);
                }
            }
        }
    }

    fn controls<S: 'static>(&self, rt: &Runtime<S>, out: &mut Vec<Finding>) {
        let k = self.w.zoom;
        for i in 0..self.all.len() {
            let e = &self.all[i];
            if self.gone(i) || !self.control(i) || e.inert || e.disabled {
                continue;
            }
            let rect = edges(e.rect);
            let seen = self.seen(i, rect);
            if seen.scrolled_away {
                continue;
            }
            let mut add = |kind, what: String, px: f32| {
                out.push(self.finding(kind, i, None, false, what, px * k))
            };
            let text = format!("the {}", self.said(i));
            let lost = seen.lost[0].0.max(seen.lost[1].0);
            if lost > SLACK {
                let by = seen.lost[usize::from(seen.lost[1].0 > seen.lost[0].0)].1;
                let by = by.map_or("outside the window".into(), |p| {
                    format!("cut away by {}", self.holder(p))
                });
                add(
                    Kind::Outside,
                    format!("{text} is {:.0} px {by}", lost * k),
                    lost,
                );
            } else if e.rect[2] < SLACK || e.rect[3] < SLACK {
                add(Kind::Outside, format!("{text} has no size at all"), TARGET);
                continue;
            }
            let now = self.now(i, rect);
            let (w, h) = (now[2] - now[0], now[3] - now[1]);
            if w < 2.0 || h < 2.0 {
                continue;
            }
            let [tw, th] = self.target(i);
            // Half a list row under a fold is a scroll position, not a small button.
            let whole = w >= e.rect[2] - SLACK && h >= e.rect[3] - SLACK;
            if whole && (tw < TARGET - 0.5 || th < TARGET - 0.5) {
                add(
                    Kind::SmallTarget,
                    format!("{text} takes a click on only {tw:.0}×{th:.0} px at 100 % zoom"),
                    TARGET - tw.min(th),
                );
            }
            if let Some((how, j)) = self.covered(rt, i, now, false) {
                add(
                    Kind::Covered,
                    format!("{text} is {how} by the {}", self.said(j)),
                    w.min(h),
                );
            }
        }
    }

    /// Who takes the clicks of control `i` at five spots of what is on screen.
    fn covered<S: 'static>(
        &self,
        rt: &Runtime<S>,
        i: usize,
        now: Edges,
        end: bool,
    ) -> Option<(&'static str, usize)> {
        let (w, h) = (now[2] - now[0], now[3] - now[1]);
        let (dx, dy) = ((w / 2.0 - 3.0).max(0.0), (h / 2.0 - 3.0).max(0.0));
        let (mx, my) = (now[0] + w / 2.0, now[1] + h / 2.0);
        let spots = [(0.0, 0.0), (-dx, -dy), (dx, -dy), (-dx, dy), (dx, dy)];
        let mut over: Vec<(usize, usize)> = vec![];
        for (sx, sy) in spots {
            let Some(j) = self.in_the_way(rt, i, mx + sx, my + sy) else {
                continue;
            };
            if self.meant_to_cover(i, j, end) {
                continue;
            }
            match over.iter_mut().find(|o| o.1 == j) {
                Some(o) => o.0 += 1,
                None => over.push((1, j)),
            }
        }
        over.sort_by(|a, b| b.cmp(a));
        let spots: usize = over.iter().map(|o| o.0).sum();
        let how = if spots >= 3 {
            "covered"
        } else {
            "partly covered"
        };
        over.first().map(|&(_, j)| (how, j))
    }

    /// With every list scrolled to its end, its last controls have to be on screen and free:
    /// inside every box around the list, the window included, and under nothing.
    fn ends<S: 'static>(&self, rt: &Runtime<S>, out: &mut Vec<Finding>) {
        let k = self.w.zoom;
        for list in 0..self.all.len() {
            if self.gone(list) || !self.all[list].scroll_axes[1] {
                continue;
            }
            let controls: Vec<usize> = self
                .inside(list)
                .filter(|&i| {
                    let e = &self.all[i];
                    !self.gone(i) && self.control(i) && !e.inert && !e.disabled
                })
                .collect();
            let bottom = |i: usize| edges(self.all[i].rect)[3];
            let last = controls.iter().map(|&i| bottom(i)).fold(0.0, f32::max);
            for &i in controls.iter().filter(|&&i| bottom(i) >= last - SLACK) {
                let rect = edges(self.all[i].rect);
                // Where scrolling sideways brings it, and what every box around it leaves of that.
                let mut r = rect;
                for p in self.up(i) {
                    let a = &self.all[p];
                    if !(a.clips || a.scroll_axes[0] || a.scroll_axes[1]) {
                        continue;
                    }
                    let b = edges(a.rect);
                    if a.scroll_axes[0] {
                        let by = (b[0] - r[0]).max(0.0) - (r[2] - b[2]).max(0.0);
                        (r[0], r[2]) = (r[0] + by, r[2] + by);
                    }
                    r = [
                        r[0].max(b[0]),
                        r[1].max(b[1]),
                        r[2].min(b[2]),
                        r[3].min(b[3]),
                    ];
                }
                let (w, h) = overlap(r, [0.0, 0.0, self.w.viewport.0, self.w.viewport.1]);
                let lost = (rect[3] - rect[1] - h.max(0.0)).max(rect[2] - rect[0] - w.max(0.0));
                let now = self.now(i, rect);
                let on_screen = now[2] - now[0] >= 2.0 && now[3] - now[1] >= 2.0;
                let text = format!("the {}", self.said(i));
                let at = "at the end of the list";
                if lost > SLACK {
                    let what = format!("{at}, {text} is still {:.0} px out of reach", lost * k);
                    out.push(self.finding(Kind::Outside, i, None, true, what, lost * k));
                } else if let Some((how, j)) =
                    on_screen.then(|| self.covered(rt, i, now, true)).flatten()
                {
                    let what = format!("{at}, {text} is {how} by the {}", self.said(j));
                    out.push(self.finding(Kind::Covered, i, None, true, what, h * k));
                }
            }
        }
    }

    /// `over` or a box around it is opaque and lies over all of `ink`, so nobody sees what is under.
    fn painted_over(&self, under: usize, ink: Edges, over: usize) -> bool {
        std::iter::once(over)
            .chain(self.up(over))
            .take_while(|&p| p != under && !self.up(under).any(|q| q == p))
            .any(|p| {
                let e = &self.all[p];
                let b = edges(e.rect);
                e.effective_fill.is_some_and(|c| c.a >= 0.99)
                    && b[0] <= ink[0] + SLACK
                    && b[1] <= ink[1] + SLACK
                    && b[2] >= ink[2] - SLACK
                    && b[3] >= ink[3] - SLACK
            })
    }

    /// A label of a drawing lies on the drawing.
    fn labels(&self, text: usize, drawing: usize) -> bool {
        let (t, d) = (&self.all[text], &self.all[drawing]);
        let (t, d) = (edges(t.rect), edges(d.rect));
        self.all[drawing].role == "image"
            && t[0] >= d[0] - SLACK
            && t[1] >= d[1] - SLACK
            && t[2] <= d[2] + SLACK
            && t[3] <= d[3] + SLACK
    }
    /// The panel of an issue or a contact is a drawer that closes again, what belongs to a list scrolls out from under
    /// a bar that floats over it, and a link sits inside its own sentence.
    /// At the end of a list nothing is left to scroll, so a bar over its last row hides it for good.
    fn meant_to_cover(&self, i: usize, over: usize, end: bool) -> bool {
        let (mine, theirs) = (self.layer(i), self.layer(over));
        let listed = || {
            std::iter::once(i).chain(self.up(i)).any(|j| {
                let e = &self.all[j];
                e.role == "option" || e.key.as_deref().is_some_and(|k| k.starts_with("group-"))
            })
        };
        mine != theirs && matches!(theirs, Some("inspector" | "contact"))
            || !end && matches!(theirs, Some("toast" | "capsule")) && listed()
            || self.inline(i, over)
    }
    /// `part` is a stretch of words inside the paragraph `of`.
    fn inline(&self, part: usize, of: usize) -> bool {
        let part = &self.all[part];
        let words = part.text.as_deref().or(part.label.as_deref());
        words.is_some_and(|w| {
            w.chars().count() >= 8
                && self.all[of].wrap
                && self
                    .words(of)
                    .is_some_and(|all| all.len() > w.len() && all.contains(w))
        })
    }
    /// What a click or an eye finds at a spot of control `i` instead of the control.
    fn in_the_way<S: 'static>(&self, rt: &Runtime<S>, i: usize, x: f32, y: f32) -> Option<usize> {
        let mine = &self.all[i].path;
        let kin = |a: &str, b: &str| {
            a == b || a.strip_prefix(b).is_some_and(|rest| rest.starts_with('/'))
        };
        let other = |pick: Pick| {
            let hit = rt.element_at_with(x, y, pick)?;
            let p = hit.path();
            if kin(p, mine) || kin(mine, p) {
                return None;
            }
            self.paths.get(p).copied()
        };
        // Where the click goes.
        other(Pick::new().interactive(true)).or_else(|| {
            // What is painted on top, clicks or not: an opaque box, words or a picture.
            let j = other(Pick::new())?;
            let paints = std::iter::once(j)
                .chain(self.up(j))
                .take_while(|&a| !kin(mine, &self.all[a].path))
                .any(|a| self.all[a].effective_fill.is_some_and(|c| c.a > 0.5));
            (paints || self.words(j).is_some()).then_some(j)
        })
    }

    /// A list squeezed until nothing of it can be read.
    fn lists(&self, out: &mut Vec<Finding>) {
        for i in 0..self.all.len() {
            let e = &self.all[i];
            if self.gone(i) || !e.scroll_axes[1] {
                continue;
            }
            let has_words = (i + 1..self.all.len())
                .take_while(|&j| self.up(j).any(|p| p == i))
                .any(|j| self.words(j).is_some());
            let now = self.now(i, edges(e.rect));
            let high = (now[3] - now[1]).max(0.0);
            // A short list with little in it is just short.
            let content: f32 = (i + 1..self.all.len())
                .filter(|&j| self.all[j].parent == Some(i))
                .map(|j| self.all[j].rect[3])
                .sum();
            if has_words && high < 40.0 && content > high + 8.0 {
                let what = format!(
                    "the {} has only {:.0} px of height for its content",
                    e.key
                        .as_deref()
                        .map_or("list".into(), |k| format!("list “{k}”")),
                    high * self.w.zoom
                );
                let px = (40.0 - high) * self.w.zoom;
                out.push(self.finding(Kind::NoRoom, i, None, false, what, px));
            }
        }
    }

    fn window_buttons(&self, out: &mut Vec<Finding>) {
        let Some(b) = self.w.buttons else { return };
        for i in 0..self.all.len() {
            let drawn = self.words(i).is_some() || self.control(i) || self.all[i].role == "image";
            if self.gone(i) || !drawn {
                continue;
            }
            let ink = self
                .letters(i)
                .map_or_else(|| edges(self.all[i].rect), |l| l.0);
            let (x, y) = overlap(self.now(i, ink), b);
            if x > 0.5 && y > 0.5 {
                let what = format!(
                    "the {} lies under the window's own buttons by {:.0}×{:.0} px",
                    self.said(i),
                    x * self.w.zoom,
                    y * self.w.zoom
                );
                let px = x.min(y) * self.w.zoom;
                out.push(self.finding(Kind::WindowButtons, i, None, false, what, px));
            }
        }
    }
}

fn page<'a, S: 'static>(rt: &Runtime<S>, w: Window<'a>) -> Page<'a> {
    let all = rt.elements();
    let mut paths = HashMap::new();
    for (i, e) in all.iter().enumerate() {
        paths.entry(e.path.clone()).or_insert(i);
    }
    Page { all, paths, w }
}

/// Checks the window as it opens, then once more with every list scrolled to its end.
pub fn check<S: 'static>(rt: &mut Runtime<S>, w: Window) -> Vec<Finding> {
    let first = page(rt, w);
    let mut out = vec![];
    first.texts(&mut out);
    first.boxes(&mut out);
    first.overlaps(&mut out);
    first.controls(rt, &mut out);
    first.lists(&mut out);
    first.window_buttons(&mut out);
    // Only a list that holds more than it shows moves when it is scrolled to its end.
    let lists: Vec<String> = (0..first.all.len())
        .filter(|&i| first.all[i].scroll_axes[1])
        .filter(|&i| {
            let end = edges(first.all[i].rect)[3] + SLACK;
            first.inside(i).any(|j| edges(first.all[j].rect)[3] > end)
        })
        .filter_map(|i| first.all[i].key.clone())
        .collect();
    if lists.is_empty() {
        first.ends(rt, &mut out);
        return out;
    }
    // A list inside a list moves the outer one's end, so twice.
    for _ in 0..2 {
        rt.update(|_, tx| {
            for k in &lists {
                tx.scroll_to_bottom_instant(k.as_str());
            }
        });
        rt.frame(0.0);
        rt.frame(0.0);
    }
    page(rt, first.w).ends(rt, &mut out);
    out
}
