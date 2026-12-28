//! Two people and a program in one page, in every order: they type, take back, move and archive,
//! while connections end, answers get lost, logins run out and windows crash. The one rule: every word
//! anybody typed and did not take back is in a page, or its writer finds it under "Not saved". And none
//! stands there twice, unless somebody asked for that.
//! `WIKI_SCHEDULES` says how many orders, `WIKI_SEED` which one comes first.
use super::*;
use rune::{Key, KeyEvent, Mods};
use zack_app::document::edit::Caret;

struct Dice(u64);
impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }
}

/// The words of this test in a text: `w` and a number.
fn words(md: &str) -> HashSet<String> {
    let word = |w: &&str| {
        let n = w.strip_prefix('w').unwrap_or_default();
        !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
    };
    let all = md.split(|c: char| !c.is_ascii_alphanumeric());
    all.filter(word).map(String::from).collect()
}

struct Writer {
    d: Device,
    /// The words that are still meant to be somewhere.
    typed: HashSet<String>,
}
impl Writer {
    async fn pump(&mut self, rounds: usize) {
        for _ in 0..rounds {
            self.d.ui.update(|s, tx| {
                s.poll(0.0, tx);
            });
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    /// Go to the page, wherever it stands by now. False when it is not there.
    fn on(&mut self, page: &str) -> bool {
        let s = &self.d.ui.state;
        let Some(at) = s.db.page_by(page).map(|p| p.id.clone()) else {
            return false;
        };
        if s.page != at || s.wiki.page != page {
            self.d.ui.update(|s, tx| s.run(Act::OpenPage(at), tx));
        }
        self.d.ui.state.wiki.page == page
    }
    fn type_word(&mut self, dice: &mut Dice, word: &str) -> bool {
        let new = dice.roll(3) == 0;
        let at = dice.roll(100);
        self.d.ui.update(|s, tx| {
            let prose: Vec<u64> = s
                .wiki
                .ed
                .doc
                .blocks
                .iter()
                .filter(|b| b.is_prose())
                .map(|b| b.id)
                .collect();
            let Some(id) = prose.get(at % prose.len().max(1)) else {
                return;
            };
            s.wiki.ed.place(Caret::at(*id, usize::MAX));
            if new {
                s.wiki.ed.enter();
            }
            let spot = s.wiki.ed.focus.unwrap();
            let space = if new { "" } else { " " };
            s.wiki
                .ed
                .field(spot)
                .unwrap()
                .insert(&format!("{space}{word}"));
            s.wiki_typed(spot, tx);
            s.wiki.ed.pause();
        });
        let there = words(&self.d.ui.state.wiki.ed.doc.markdown()).contains(word);
        if there {
            self.typed.insert(word.into());
        }
        there
    }
    /// Take a block to another place.
    fn move_block(&mut self, dice: &mut Dice) {
        let (from, to) = (dice.roll(100), dice.roll(100));
        self.d.ui.update(|s, tx| {
            let blocks = &s.wiki.ed.doc.blocks;
            let (id, gap) = (blocks[from % blocks.len()].id, to % (blocks.len() + 1));
            s.wiki_grab(id);
            s.wiki.gap = Some(gap);
            s.wiki_drop(tx);
        });
    }
    /// One undo, of a letter or of what was done to a page. It may only take back own words.
    fn undo(&mut self) -> Result<(), String> {
        let look = |s: &State| (s.wiki.page.clone(), words(&s.wiki.ed.doc.markdown()));
        let (page, before) = look(&self.d.ui.state);
        let z = KeyEvent {
            key: Key::Command('z'),
            mods: Mods {
                ctrl: !cfg!(target_os = "macos"),
                cmd: true,
                ..Mods::default()
            },
        };
        self.d.ui.update(|s, tx| {
            s.wiki_key(&z, tx);
        });
        let (now, after) = look(&self.d.ui.state);
        if page != now {
            return Ok(());
        }
        for w in before.difference(&after) {
            if !self.typed.remove(w) {
                return Err(format!("undo took {w}, which somebody else wrote"));
            }
        }
        Ok(())
    }
    /// The process is gone in the middle of whatever it did. What was typed in the last moment is not
    /// on the disk yet, so this waits for that and for nothing else.
    fn crash(&mut self) {
        if self.d.ui.state.locked.is_none() {
            self.d.queue();
        }
        let home = std::mem::replace(&mut self.d.home, Temp::new());
        self.d.ui = Device::window(&self.d.login, &home);
        self.d.home = home;
    }
    fn state(&self) -> String {
        let s = &self.d.ui.state;
        let kept: Vec<_> = s.not_saved().iter().map(|k| (&k.mine.md, &k.why)).collect();
        format!(
            "locked {:?}, offline {}, queued {}, page {:?}, kept {kept:?}, toast {:?}",
            s.locked,
            s.offline,
            s.queued,
            s.wiki.ed.doc.markdown(),
            s.toast.as_ref().map(|t| &t.text)
        )
    }
    /// Everything that can be sent is sent, and what cannot waits for its writer.
    async fn rest(&mut self) -> Result<(), String> {
        let end = Instant::now() + Duration::from_secs(60);
        let mut quiet = 0;
        while quiet < 3 {
            if Instant::now() > end {
                return Err(format!("never quiet: {}", self.state()));
            }
            if let Some(live) = &mut self.d.ui.state.live {
                live.refresh();
            }
            self.pump(20).await;
            let s = &mut self.d.ui.state;
            if s.locked.is_none() && !s.offline {
                s.wiki_save();
            }
            let calm = s.locked.is_none() && !s.offline && s.queued == 0 && !s.wiki_unsaved();
            quiet = if calm { quiet + 1 } else { 0 };
        }
        Ok(())
    }
}

/// Everything the server has of pages, those in the archive too.
async fn stored(stack: &Stack) -> HashSet<String> {
    let all: Vec<String> = sqlx::query_scalar("SELECT markdown FROM pages WHERE workspace_id=$1")
        .bind(stack.ws)
        .fetch_all(&stack.pool)
        .await
        .unwrap();
    words(&all.join("\n"))
}

async fn schedule(stack: &Stack, seed: u64) -> Result<(), String> {
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut both = vec![];
    for _ in 0..2 {
        both.push(Writer {
            d: Box::pin(Device::new(stack)).await,
            typed: HashSet::new(),
        });
    }
    let save = |id: Id, slug: &str, md: &str| {
        json!({"id": id, "expected": "0", "slug": slug, "title": slug, "markdown": md,
            "purpose": "knowledge", "scope": "workspace"})
    };
    let (page, over) = (Id::new_v4(), Id::new_v4());
    let (slug, top) = (format!("page-{seed}"), format!("top-{seed}"));
    let text = "eins\n\nzwei\n\n- drei\n- vier\n";
    stack.op("page.save", save(over, &top, "")).await;
    stack.op("page.save", save(page, &slug, text)).await;
    let page = page.to_string();
    for w in &mut both {
        w.d.until("the page", |s| s.db.page_by(&page).is_some())
            .await;
    }
    let mut log = vec![];
    let mut third = HashSet::new();
    let steps = 14 + dice.roll(14);
    for n in 0..steps {
        let who = dice.roll(2);
        let w = &mut both[who];
        let there = w.d.ui.state.locked.is_none() && w.on(&page);
        let at = w.d.ui.state.db.page_by(&page).map(|p| p.id.clone());
        let what = dice.roll(28);
        let word = format!("w{n}");
        let asked = there && w.d.ui.state.changed_page().is_some();
        let did = match what {
            0..=15 if asked => {
                let anyway = what.is_multiple_of(2);
                let act = if anyway {
                    Do::ArchiveAnyway
                } else {
                    Do::KeepPage
                };
                w.d.act(act(page.clone()));
                format!("is asked, archive anyway: {anyway}")
            }
            _ if asked => "looks at what is new".into(),
            0..=8 if there => {
                if !w.type_word(&mut dice, &word) {
                    continue;
                }
                format!("types {word}")
            }
            9 | 10 if there => {
                w.undo().map_err(|e| format!("seed {seed}: {e} {log:?}"))?;
                "undo".into()
            }
            11 | 12 if there => {
                w.d.ui.state.wiki_save();
                "saves".into()
            }
            13 if there => {
                let at = at.unwrap();
                let to = (!at.contains('/')).then(|| top.clone());
                w.d.act(Do::Move(at, to.clone()));
                format!("moves to {to:?}")
            }
            14 if there => {
                w.d.act(Do::Archive(at.unwrap()));
                "archives".into()
            }
            15 if there && w.d.ui.state.disputed() => {
                w.d.act(Do::Settle(0, Pick::Both));
                "takes both".into()
            }
            24..=27 if there => {
                w.move_block(&mut dice);
                "moves a block".into()
            }
            16 => {
                if w.d.line.is_some() {
                    w.d.cut().await;
                }
                "line cut".into()
            }
            17 => {
                w.d.plug_in(stack, Line::Mute).await;
                "answers lost".into()
            }
            18 => {
                w.d.plug_in(stack, Line::SignedOut).await;
                "signed out".into()
            }
            19 | 20 => {
                w.d.plug(stack).await;
                "line back".into()
            }
            21 => {
                w.crash();
                "crash".into()
            }
            22 => {
                // Somebody else, over the API.
                let row: Option<(String, i64, String, String)> = sqlx::query_as(
                    "SELECT markdown,current_rev,slug,title FROM pages
                     WHERE workspace_id=$1 AND id=$2::uuid AND archived_at IS NULL",
                )
                .bind(stack.ws)
                .bind(&page)
                .fetch_optional(&stack.pool)
                .await
                .unwrap();
                let Some((md, rev, slug, title)) = row else {
                    continue;
                };
                let md = if dice.roll(2) == 0 {
                    format!("{word}\n\n{md}")
                } else {
                    md.replacen("zwei", &format!("zwei {word}"), 1)
                };
                if !md.contains(&word) {
                    continue;
                }
                stack
                    .op(
                        "page.save",
                        json!({"id": page, "expected": rev.to_string(), "slug": slug,
                            "title": title, "markdown": md, "purpose": "knowledge",
                            "scope": "workspace"}),
                    )
                    .await;
                third.insert(word.clone());
                format!("third writes {word}")
            }
            _ => {
                w.pump(20).await;
                "waits".into()
            }
        };
        log.push(format!("{who} {did}"));
        let some = dice.roll(12);
        for w in &mut both {
            w.pump(some).await;
        }
    }
    for w in &mut both {
        w.d.plug(stack).await;
    }
    for _ in 0..2 {
        for (n, w) in both.iter_mut().enumerate() {
            let quiet = w.rest().await;
            quiet.map_err(|e| format!("seed {seed}, {n}: {e}\n{log:#?}"))?;
        }
    }
    // Whoever keeps both versions of a place has asked for its words twice.
    if !log.iter().any(|l| l.ends_with("takes both")) {
        let md: String =
            sqlx::query_scalar("SELECT markdown FROM pages WHERE workspace_id=$1 AND id=$2::uuid")
                .bind(stack.ws)
                .bind(&page)
                .fetch_one(&stack.pool)
                .await
                .unwrap();
        let mut seen = HashSet::new();
        for word in md.split(|c: char| !c.is_ascii_alphanumeric()) {
            if !word.is_empty() && !seen.insert(word) {
                return Err(format!(
                    "seed {seed}: {word} stands twice in {md:?}\n{log:#?}"
                ));
            }
        }
    }
    let server = stored(stack).await;
    for (n, w) in both.iter().enumerate() {
        let own: Vec<_> = w.d.ui.state.not_saved();
        let own: Vec<_> = own.iter().map(|k| &*k.mine.md).collect();
        let own = words(&own.join("\n"));
        for word in &w.typed {
            if !server.contains(word) && !own.contains(word) {
                return Err(format!(
                    "seed {seed}: {word} of {n} is lost\n{log:#?}\nserver {server:?}\n{}\n{}",
                    both[0].state(),
                    both[1].state()
                ));
            }
        }
    }
    for word in &third {
        if !server.contains(word) {
            return Err(format!(
                "seed {seed}: {word} of the third is lost\n{log:#?}"
            ));
        }
    }
    Ok(())
}

#[tokio::test]
async fn no_order_of_events_loses_a_word() {
    let set = |name: &str| std::env::var(name).ok()?.parse::<u64>().ok();
    let (first, many) = (
        set("WIKI_SEED").unwrap_or(1),
        set("WIKI_SCHEDULES").unwrap_or(6),
    );
    let stack = Stack::new().await;
    let mut wrong = vec![];
    for seed in first..first + many {
        if let Err(e) = Box::pin(schedule(&stack, seed)).await {
            wrong.push(e);
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {many}:\n{}",
        wrong.len(),
        wrong.join("\n\n")
    );
}
