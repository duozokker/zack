//! Two people changed one page. Merged by block: what only one of them touched is taken as it is, and
//! where both touched the same place both versions come out, for a person to choose.
use super::{Block, Doc};
use std::ops::Range;

/// Both sides changed the same place. The merged text has `mine` there, at `at`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clash {
    pub at: Range<usize>,
    pub theirs: String,
}

/// Pairs of equal blocks in `a` and `b`, in order. Line ends and blank lines behind a block do not
/// count, so a page that only got longer keeps its last block.
pub(super) fn matches(a: &[Block], b: &[Block]) -> Vec<(usize, usize)> {
    let same = |x: usize, y: usize| a[x].text == b[y].text && a[x].lead == b[y].lead;
    let short = a.len().min(b.len());
    let head = (0..short).take_while(|n| same(*n, *n)).count();
    let tail = (0..short - head)
        .take_while(|n| same(a.len() - 1 - n, b.len() - 1 - n))
        .count();
    let mut out: Vec<_> = (0..head).map(|n| (n, n)).collect();
    let (h, w) = (a.len() - head - tail, b.len() - head - tail);
    // Longest common subsequence of the middle. Rewriting thousands of blocks at once is one change.
    if h * w <= 4_000_000 {
        let mut len = vec![0u32; (h + 1) * (w + 1)];
        for y in (0..h).rev() {
            for x in (0..w).rev() {
                len[y * (w + 1) + x] = if same(head + y, head + x) {
                    len[(y + 1) * (w + 1) + x + 1] + 1
                } else {
                    len[(y + 1) * (w + 1) + x].max(len[y * (w + 1) + x + 1])
                };
            }
        }
        let (mut y, mut x) = (0, 0);
        while y < h && x < w {
            if same(head + y, head + x) {
                out.push((head + y, head + x));
                (y, x) = (y + 1, x + 1);
            } else if len[(y + 1) * (w + 1) + x] >= len[y * (w + 1) + x + 1] {
                y += 1;
            } else {
                x += 1;
            }
        }
    }
    out.extend((0..tail).rev().map(|n| (a.len() - 1 - n, b.len() - 1 - n)));
    out
}

/// One field of the page that is not cut into blocks, such as its title. `None` when both changed it.
pub fn field<T: PartialEq + Clone>(base: &T, mine: &T, theirs: &T) -> Option<T> {
    if mine == base || mine == theirs {
        Some(theirs.clone())
    } else {
        (theirs == base).then(|| mine.clone())
    }
}

/// A block on its way into the merged page, and where it stands in the old page, mine and theirs.
struct Out<'a> {
    block: &'a Block,
    tail: String,
    side: [Option<usize>; 3],
    clash: Option<usize>,
}

/// What one side did to a stretch of the old page: blocks `old` became blocks `new`.
struct Change {
    side: usize,
    old: Range<usize>,
    new: Range<usize>,
}
/// The changes of a side, as small as they get. An insertion has an empty `old`.
fn changes(side: usize, pairs: &[(usize, usize)], old: usize, new: usize) -> Vec<Change> {
    let mut out = vec![];
    let (mut x, mut y) = (0, 0);
    for (a, b) in pairs.iter().copied().chain([(old, new)]) {
        if a - x == b - y {
            // As many blocks as before: each was edited in its place.
            out.extend((0..a - x).map(|n| Change {
                side,
                old: x + n..x + n + 1,
                new: y + n..y + n + 1,
            }));
        } else {
            out.push(Change {
                side,
                old: x..a,
                new: y..b,
            });
        }
        (x, y) = (a + 1, b + 1);
    }
    out
}

/// The page with what both sides changed since `base`.
pub fn merge(base: &str, mine: &str, theirs: &str) -> (String, Vec<Clash>) {
    if let Some(same) = field(&base, &mine, &theirs) {
        return (same.into(), vec![]);
    }
    let [b, m, t] = [base, mine, theirs].map(|s| Doc::parse(s).blocks);
    let sides = [&m, &t];
    let pairs = sides.map(|x| matches(&b, x));
    let find = |side: usize, n: usize| {
        let p = &pairs[side];
        p.binary_search_by_key(&n, |p| p.0).ok().map(|i| p[i].1)
    };
    let mut all: Vec<Change> = (0..2)
        .flat_map(|s| changes(s, &pairs[s], b.len(), sides[s].len()))
        .collect();
    all.sort_by_key(|c| (c.old.start, c.old.end, 1 - c.side));

    let mut out: Vec<Out> = vec![];
    let mut clashes: Vec<String> = vec![];
    // Where a clash has nothing of mine to stand on.
    let mut bare: Vec<(usize, usize)> = vec![];
    let mut at = 0;
    let mut next = 0;
    while at < b.len() || next < all.len() {
        // Everything that overlaps the next change belongs to it.
        let from = next;
        let mut over = all.get(next).map_or(b.len()..b.len(), |c| c.old.clone());
        while let Some(c) = all.get(next) {
            if next > from && c.old.start >= over.end {
                break;
            }
            over.end = over.end.max(c.old.end);
            next += 1;
        }
        for (n, both) in b.iter().enumerate().take(over.start).skip(at) {
            let (Some(y), Some(z)) = (find(0, n), find(1, n)) else {
                continue;
            };
            let tail = field(&both.tail, &m[y].tail, &t[z].tail);
            out.push(Out {
                block: &m[y],
                tail: tail.unwrap_or_else(|| m[y].tail.clone()),
                side: [Some(n), Some(y), Some(z)],
                clash: None,
            });
        }
        at = over.end;
        // What a side has in this stretch, or nothing when it left it alone.
        let part = |side: usize| {
            let mut of = all[from..next].iter().filter(|c| c.side == side);
            let first = of.next()?;
            let last = of.next_back().unwrap_or(first);
            let start = first.new.start - (first.old.start - over.start);
            Some(start..last.new.end + (over.end - last.old.end))
        };
        let mut add = |side: usize, part: Range<usize>, clash: Option<usize>| {
            let edited = part.len() == over.len();
            for (i, n) in part.enumerate() {
                let block: &Block = &sides[side][n];
                let mut at = [edited.then_some(over.start + i), None, None];
                at[side + 1] = Some(n);
                out.push(Out {
                    block,
                    tail: block.tail.clone(),
                    side: at,
                    clash,
                });
            }
        };
        match (part(0), part(1)) {
            (None, None) => {}
            (Some(p), None) => add(0, p, None),
            (None, Some(p)) => add(1, p, None),
            (Some(my), Some(their)) => {
                let text = |x: &[Block]| x.iter().map(Block::source).collect::<String>();
                let theirs = text(&t[their.clone()]);
                if text(&m[my.clone()]) == theirs {
                    add(1, their, None);
                } else {
                    let n = clashes.len();
                    clashes.push(theirs);
                    let none = my.is_empty();
                    add(0, my, Some(n));
                    if none {
                        bare.push((out.len(), n));
                    }
                }
            }
        }
    }
    let end = if theirs.contains("\r\n") {
        "\r\n\r\n"
    } else {
        "\n\n"
    };
    let mut text = String::new();
    let mut found: Vec<Clash> = clashes
        .into_iter()
        .map(|theirs| Clash { at: 0..0, theirs })
        .collect();
    let mut started = vec![false; found.len()];
    for n in 0..=out.len() {
        for (_, c) in bare.iter().filter(|x| x.0 == n) {
            found[*c].at = text.len()..text.len();
        }
        let Some(o) = out.get(n) else { break };
        if let Some(c) = o.clash
            && !std::mem::replace(&mut started[c], true)
        {
            found[c].at.start = text.len();
        }
        text += &o.block.lead;
        text += &o.block.text;
        if let Some(c) = o.clash {
            found[c].at.end = text.len();
        }
        text += &o.tail;
        // Neighbours that never were neighbours need a blank line, or they become one paragraph.
        if let Some(next) = out.get(n + 1) {
            let pages = [&b, &m, &t];
            let known = (0..3).any(|s| {
                let (Some(x), Some(y)) = (o.side[s], next.side[s]) else {
                    return false;
                };
                x + 1 == y && pages[s][x].tail == o.tail
            });
            let list = |b: &Block| b.kind.is_item();
            let lines = o.tail.matches('\n').count();
            let enough = lines > 1 || lines == 1 && list(o.block) && list(next.block);
            if !known && !enough {
                text.truncate(text.trim_end_matches(['\n', '\r']).len());
                text += end;
            }
        }
    }
    (text, found)
}
