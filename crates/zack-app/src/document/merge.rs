//! Two people changed one page. The rule is meant to be simple enough to foresee:
//!
//! It merges on its own only when every changed block was changed by one side, and when new, deleted,
//! moved or rebuilt blocks come from one side and none of them is, or stands beside, a block the other
//! side changed. Everything else is a question that shows both versions. One question too many is
//! fine, a guess is not.
use super::{Block, Doc, Kind};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// Both sides changed the same place. The merged text has `mine` there, at `at`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clash {
    pub at: Range<usize>,
    pub theirs: String,
    /// Where `theirs` stands in their page.
    pub there: Range<usize>,
    /// What stood in that place before both of them.
    pub base: String,
}

/// What makes a block the same block. Blank lines behind it do not count, so a page that only got
/// longer keeps its last block. The line under a heading does.
fn face(b: &Block) -> String {
    let mut s = b.source();
    s.truncate(s.trim_end().len());
    s
}

/// Longest common subsequence of two lists. Rewriting thousands of blocks at once is one change.
fn common<T: PartialEq>(a: &[T], b: &[T]) -> Vec<(usize, usize)> {
    let (h, w) = (a.len(), b.len());
    let mut out = vec![];
    if h * w > 4_000_000 {
        return out;
    }
    let mut len = vec![0u32; (h + 1) * (w + 1)];
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            len[y * (w + 1) + x] = if a[y] == b[x] {
                len[(y + 1) * (w + 1) + x + 1] + 1
            } else {
                len[(y + 1) * (w + 1) + x].max(len[y * (w + 1) + x + 1])
            };
        }
    }
    let (mut y, mut x) = (0, 0);
    while y < h && x < w {
        if a[y] == b[x] {
            out.push((y, x));
            (y, x) = (y + 1, x + 1);
        } else if len[(y + 1) * (w + 1) + x] >= len[y * (w + 1) + x + 1] {
            y += 1;
        } else {
            x += 1;
        }
    }
    out
}

/// Pairs of equal blocks in `a` and `b`, in order, as many as there are.
pub(super) fn matches(a: &[Block], b: &[Block]) -> Vec<(usize, usize)> {
    let [a, b] = [a, b].map(|x| x.iter().map(face).collect::<Vec<_>>());
    pairs(&a, &b)
}
fn pairs(a: &[String], b: &[String]) -> Vec<(usize, usize)> {
    let short = a.len().min(b.len());
    let head = (0..short).take_while(|n| a[*n] == b[*n]).count();
    let tail = (0..short - head)
        .take_while(|n| a[a.len() - 1 - n] == b[b.len() - 1 - n])
        .count();
    let mut out: Vec<_> = (0..head).map(|n| (n, n)).collect();
    let middle = common(&a[head..a.len() - tail], &b[head..b.len() - tail]);
    out.extend(middle.into_iter().map(|(y, x)| (head + y, head + x)));
    out.extend((0..tail).rev().map(|n| (a.len() - 1 - n, b.len() - 1 - n)));
    out
}
/// Pairs that come out the same from the top and from the bottom. Which of three equal lines somebody
/// took out cannot be told, so none of the three has one.
fn certain(a: &[Block], b: &[Block]) -> Vec<(usize, usize)> {
    let [x, y] = [a, b].map(|x| x.iter().map(face).collect::<Vec<_>>());
    let mut found = pairs(&x, &y);
    let [x, y] = [x, y].map(|x| x.into_iter().rev().collect::<Vec<_>>());
    let up: HashSet<_> = pairs(&x, &y)
        .into_iter()
        .map(|(n, m)| (a.len() - 1 - n, b.len() - 1 - m))
        .collect();
    found.retain(|p| up.contains(p) && shape(&a[p.0]) == shape(&b[p.1]));
    found
}
/// What a block is, apart from its words. The line under a heading is part of it, blank lines are not,
/// and a tick is like a word: it changes this line and no other.
fn shape(b: &Block) -> (Kind, usize, usize, String, &str) {
    let (kind, lead) = match b.kind {
        Kind::Check(_) => (Kind::Check(false), b.lead.replace(['x', 'X'], " ")),
        ref k => (k.clone(), b.lead.clone()),
    };
    (kind, b.depth, b.indent, lead, b.tail.trim_end())
}

/// One field of the page that is not cut into blocks, such as its title. `None` when both changed it.
pub fn field<T: PartialEq + Clone>(base: &T, mine: &T, theirs: &T) -> Option<T> {
    if mine == base || mine == theirs {
        Some(theirs.clone())
    } else {
        (theirs == base).then(|| mine.clone())
    }
}

/// What one side did to a stretch of the old page: blocks `old` became blocks `new`.
struct Change {
    side: usize,
    old: Range<usize>,
    new: Range<usize>,
    /// More than other words in a block that stayed what and where it was. Then this is how far it
    /// can be felt: in the whole list it stands in, or everywhere when others may refer to it.
    built: Option<Range<usize>>,
    /// What the old page has more than once of these. Whether one of two equal lines was rewritten, or
    /// the other one deleted and a new one written, nobody can say.
    twins: Vec<String>,
    /// Rebuilt with blocks that are there more than once. The same page comes out when an equal one
    /// went the other way, so nobody can say which of them is which.
    mixed: bool,
}
/// The changes of a side, as small as they get. An insertion has an empty `old`.
fn changes(side: usize, old: &[Block], new: &[Block]) -> Vec<Change> {
    let reach = |at: Range<usize>, now: &[Block]| {
        if old[at.clone()]
            .iter()
            .chain(now)
            .any(|b| b.kind == Kind::Raw)
        {
            return 0..old.len();
        }
        let inside = |n: usize| old.get(n).is_some_and(|b| b.depth > 0);
        let (mut from, mut to) = (at.start, at.end);
        while inside(from) {
            from -= 1;
        }
        while inside(to) {
            to += 1;
        }
        from..to
    };
    let mut out = vec![];
    let (mut x, mut y) = (0, 0);
    let pairs = certain(old, new);
    let [was, now]: [HashSet<usize>; 2] = [
        pairs.iter().map(|p| p.0).collect(),
        pairs.iter().map(|p| p.1).collect(),
    ];
    // What left one place and stands in another one.
    let loose = |x: &[Block], paired: &HashSet<usize>| -> HashSet<String> {
        let all = x.iter().enumerate().filter(|b| !paired.contains(&b.0));
        all.map(|b| face(b.1)).filter(|f| !f.is_empty()).collect()
    };
    let gone = loose(old, &was);
    let moved: HashSet<String> = loose(new, &now).intersection(&gone).cloned().collect();
    let mut count: [HashMap<String, usize>; 2] = Default::default();
    for (count, blocks) in count.iter_mut().zip([old, new]) {
        for f in blocks.iter().map(face).filter(|f| !f.is_empty()) {
            *count.entry(f).or_default() += 1;
        }
    }
    let many = |b: &Block, sides: &[usize]| {
        let f = face(b);
        let all = sides.iter().filter_map(|n| count[*n].get(&f));
        all.sum::<usize>() > 1
    };
    let twins = |x: &[Block]| x.iter().filter(|b| many(b, &[0])).map(face).collect();
    let mixed = |x: &[Block], y: &[Block]| x.iter().chain(y).any(|b| many(b, &[0, 1]));
    let end = (old.len(), new.len());
    for (a, b) in pairs.into_iter().chain([end]) {
        let (l, r) = (&old[x..a], &new[y..b]);
        if l.len() == r.len() && !l.iter().chain(r).any(|b| moved.contains(&face(b))) {
            // As many blocks as before: each was edited in its place.
            for (n, (o, w)) in l.iter().zip(r).enumerate() {
                let at = x + n..x + n + 1;
                let built = shape(o) != shape(w) || o.kind == Kind::Raw;
                out.push(Change {
                    side,
                    twins: twins(std::slice::from_ref(o)),
                    mixed: built && mixed(std::slice::from_ref(o), std::slice::from_ref(w)),
                    built: built.then(|| reach(at.clone(), std::slice::from_ref(w))),
                    old: at,
                    new: y + n..y + n + 1,
                });
            }
        } else {
            out.push(Change {
                side,
                twins: twins(l),
                mixed: mixed(l, r),
                old: x..a,
                new: y..b,
                built: Some(reach(x..a, r)),
            });
        }
        (x, y) = (a + 1, b + 1);
    }
    out
}
/// The stretch of the old page that all of these are in.
fn around<'a>(all: impl Iterator<Item = &'a Change>) -> Option<Range<usize>> {
    all.map(|c| c.old.clone())
        .reduce(|a, b| a.start.min(b.start)..a.end.max(b.end))
}
/// The stretches of the old page somebody has to decide about.
fn questions(all: &[Change]) -> Vec<Range<usize>> {
    let built = |side: usize| all.iter().any(|c| c.side == side && c.built.is_some());
    let felt = |o: &Change| {
        let mut others = all.iter().filter(|c| c.side != o.side);
        others.any(|c| {
            let near = |r: &Range<usize>| o.old.start <= r.end && r.start <= o.old.end;
            let equal = o.twins.iter().any(|f| c.twins.contains(f));
            equal || c.mixed && !o.twins.is_empty() || c.built.as_ref().is_some_and(near)
        })
    };
    let hit = |c: &&Change| c.built.is_none() && felt(c);
    let mut ask = vec![];
    if built(0) && built(1) || all.iter().any(|c| hit(&c)) {
        // A moved block is in two places, and an answer about one of them would be half an answer.
        ask.extend(around(all.iter().filter(|c| c.built.is_some() || hit(c))));
    }
    for w in all.windows(2).filter(|w| w[0].old == w[1].old) {
        if !ask.iter().any(|r| within(&w[0].old, r)) {
            ask.push(w[0].old.clone());
        }
    }
    ask
}
fn within(a: &Range<usize>, b: &Range<usize>) -> bool {
    b.start <= a.start && a.end <= b.end
}
fn text(x: &[Block]) -> String {
    x.iter().map(Block::source).collect()
}
/// Both did the same to these blocks, and it cannot be meant twice: no new line, and none that the page
/// has more than once, because each of them could have meant another one.
fn agree(done: &[Change], old: &[Block], mine: &[Block], theirs: &[Block]) -> bool {
    text(mine).trim_end() == text(theirs).trim_end()
        && (old.len() == 1 && mine.len() == 1
            || added(old, mine).is_empty() && done.iter().all(|c| c.twins.is_empty()))
}

/// The page with what both sides changed since `base`. Two equal pages can still be a question: both
/// may have added the same line. Whoever knows that `theirs` is `mine`, only saved, does not ask here.
pub fn merge(base: &str, mine: &str, theirs: &str) -> (String, Vec<Clash>) {
    let mut out = once(base, mine, theirs);
    // Between equal lines a question can grow once everything around it is settled. It has to look the
    // same whenever somebody opens the page, so go on until it does.
    for _ in 0..8 {
        if out.1.is_empty() {
            break;
        }
        let from = resolved(theirs, out.1.iter().map(|c| (&c.there, &*c.base)));
        let again = once(&from, &out.0, theirs);
        // Whatever the rest looks like now, nobody has answered yet.
        if again == out || again.1.is_empty() {
            break;
        }
        out = again;
    }
    out
}
/// Only what the pages show can be asked about: a line that went away while another one was turned into
/// exactly its words looks untouched, and one replaced by a new line looks rewritten.
fn once(base: &str, mine: &str, theirs: &str) -> (String, Vec<Clash>) {
    if mine == base || theirs == base {
        let new = if mine == base { theirs } else { mine };
        return (new.into(), vec![]);
    }
    let [b, m, t] = [base, mine, theirs].map(|s| Doc::parse(s).blocks);
    let mut all = changes(0, &b, &m);
    all.extend(changes(1, &b, &t));
    all.sort_by_key(|c| (c.old.start, c.old.end, c.side));
    let done = join([&b, &m, &t], &all, &questions(&all));
    // Next to other words the same line can be something else, and then nothing here is safe.
    done.unwrap_or_else(|| {
        let whole: Vec<_> = around(all.iter()).into_iter().collect();
        let done = join([&b, &m, &t], &all, &whole);
        done.unwrap_or_else(|| {
            let clash = Clash {
                at: 0..mine.trim_end().len(),
                theirs: theirs.into(),
                there: 0..theirs.len(),
                base: base.into(),
            };
            (mine.into(), vec![clash])
        })
    })
}
/// Put the page together: what is asked about as I have it, everything else as whoever changed it.
/// `None` when it would not be read again as the blocks it was made of.
fn join(
    [b, m, t]: [&[Block]; 3],
    all: &[Change],
    ask: &[Range<usize>],
) -> Option<(String, Vec<Clash>)> {
    let (mut md, mut open, mut blocks) = (String::new(), vec![], vec![]);
    // Where we are in the old page and in both new ones.
    let (mut at, mut here) = (0, [0, 0]);
    let mut left = all;
    loop {
        let next = left.first().filter(|c| c.old.start == at);
        if at == b.len() && next.is_none() {
            break;
        }
        let Some(next) = next else {
            // Nobody touched it, except for the blank lines behind it.
            let [mine, theirs] = [&m[here[0]], &t[here[1]]];
            let tail = field(&b[at].tail, &mine.tail, &theirs.tail);
            md += &mine.lead;
            md += &mine.text;
            md += tail.as_ref().unwrap_or(&mine.tail);
            blocks.push(mine);
            (at, here) = (at + 1, here.map(|n| n + 1));
            continue;
        };
        let asked = ask.iter().find(|r| within(&next.old, r));
        let over = asked.unwrap_or(&next.old).clone();
        let count = left.iter().take_while(|c| within(&c.old, &over)).count();
        let (now, rest) = left.split_at(count);
        left = rest;
        let [mine, theirs] = [0, 1].map(|side| {
            let mine = now.iter().filter(|c| c.side == side);
            let more: isize = mine
                .map(|c| c.new.len() as isize - c.old.len() as isize)
                .sum();
            here[side]..here[side] + over.len().saturating_add_signed(more)
        });
        let start = text(&t[..theirs.start]).len();
        (at, here) = (over.end, [mine.end, theirs.end]);
        let (old, mine, theirs) = (&b[over], &m[mine], &t[theirs]);
        let by = |side: usize| now.iter().any(|c| c.side == side);
        let clash = by(0) && by(1) && !agree(now, old, mine, theirs);
        let take = if clash || !by(1) { mine } else { theirs };
        if clash {
            let tail = take.last().map_or(0, |b| b.tail.len());
            open.push(Clash {
                at: md.len()..md.len() + text(take).len() - tail,
                theirs: text(theirs),
                there: start..start + text(theirs).len(),
                base: text(old),
            });
        }
        md += &text(take);
        blocks.extend(take);
    }
    let read = Doc::parse(&md).blocks;
    let what = |b: &&Block| b.kind != Kind::Text || !b.text.is_empty();
    let made = blocks.into_iter().filter(what);
    let same = made
        .map(|b| (&b.kind, &b.text))
        .eq(read.iter().filter(what).map(|b| (&b.kind, &b.text)));
    same.then_some((md, open))
}

/// What mine stands against once everything but `open` is settled: their page, with what stood there
/// before in the places that still wait for a choice. Merging from it shows the same choices again
/// and nothing twice.
pub fn resolved<'a>(
    theirs: &str,
    open: impl DoubleEndedIterator<Item = (&'a Range<usize>, &'a str)>,
) -> String {
    let mut out = theirs.to_string();
    for (there, base) in open.rev() {
        let (before, after) = (&theirs[..there.start], &theirs[there.end..]);
        let mut part = base.to_string();
        // A piece from the end of a page has no line end of its own.
        if !part.is_empty() && !after.is_empty() && !part.ends_with('\n') {
            part.push_str("\n\n");
        }
        if !part.is_empty() && !before.is_empty() && !before.ends_with('\n') {
            part.insert_str(0, "\n\n");
        }
        out.replace_range(there.clone(), &part);
    }
    out
}

/// The blocks of `new` that `old` does not have exactly like that. One that stands there twice now is
/// one of them.
pub fn added(old: &[Block], new: &[Block]) -> Vec<Block> {
    let mut left: HashMap<String, usize> = HashMap::new();
    for b in old {
        *left.entry(face(b)).or_default() += 1;
    }
    let mut out = new.to_vec();
    out.retain(|b| match left.get_mut(&face(b)) {
        _ if b.text.trim().is_empty() => false,
        Some(n) if *n > 0 => {
            *n -= 1;
            false
        }
        _ => true,
    });
    out
}
