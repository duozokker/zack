//! Takes secrets out of a stream of bytes.
use aho_corasick::{
    Anchored,
    automaton::{Automaton, StateID},
    nfa::contiguous::NFA,
};
use std::collections::HashMap;
use zeroize::Zeroizing;

const REDACTED: &[u8] = b"[REDACTED]";

/// Replaces every occurrence of a secret, wherever the reads happen to split it, in one pass
/// over the bytes. Overlapping occurrences are covered by one marker.
pub struct Scrubber {
    search: NFA,
    start: StateID,
    at: StateID,
    /// How many of the latest bytes can still become a secret in this state.
    open: HashMap<StateID, usize>,
    /// Bytes that are not released yet, and the secrets found in them.
    held: Zeroizing<Vec<u8>>,
    found: Vec<(usize, usize)>,
    /// The first of `found` began in released bytes and has its marker.
    marked: bool,
}
impl Scrubber {
    pub fn new(secrets: Vec<Zeroizing<Vec<u8>>>) -> Self {
        Self::build(&secrets, false)
    }
    /// Finds them in capital and small letters alike.
    pub fn any_case(secrets: Vec<Zeroizing<Vec<u8>>>) -> Self {
        Self::build(&secrets, true)
    }
    fn build(secrets: &[Zeroizing<Vec<u8>>], any_case: bool) -> Self {
        let secrets = || secrets.iter().filter(|s| !s.is_empty()).map(|s| &**s);
        let search = NFA::builder()
            .ascii_case_insensitive(any_case)
            .build(secrets())
            .expect("a few short secrets");
        let start = search.start_state(Anchored::No).expect("unanchored search");
        let mut open = HashMap::from([(start, 0)]);
        for secret in secrets() {
            let mut at = start;
            for (n, byte) in secret.iter().enumerate() {
                at = search.next_state(Anchored::No, at, *byte);
                open.insert(at, n + 1);
            }
        }
        Self {
            search,
            start,
            at: start,
            open,
            // Large enough that ordinary reads leave no copies behind by growing it.
            held: Zeroizing::new(Vec::with_capacity(32 * 1024)),
            found: vec![],
            marked: false,
        }
    }
    pub fn push(&mut self, chunk: &[u8]) -> Vec<u8> {
        self.scan(chunk);
        self.release(self.held.len() - self.open[&self.at])
    }
    fn scan(&mut self, chunk: &[u8]) {
        for byte in chunk {
            self.held.push(*byte);
            self.at = self.search.next_state(Anchored::No, self.at, *byte);
            if !self.search.is_match(self.at) {
                continue;
            }
            let ends = (0..self.search.match_len(self.at))
                .map(|n| self.search.match_pattern(self.at, n))
                .map(|secret| self.search.pattern_len(secret));
            let end = self.held.len();
            let mut from = end - ends.max().unwrap_or(0);
            while let Some((earlier, _)) = self.found.pop_if(|(_, to)| *to > from) {
                from = from.min(earlier);
            }
            self.found.push((from, end));
        }
    }
    /// One complete UTF-8 field between streams. Match the original bytes only,
    /// so a later pattern cannot change a marker written for an earlier one.
    pub fn replace_text(&mut self, text: &str, marker: &str) -> (String, u32) {
        use zeroize::Zeroize;
        assert!(self.held.is_empty());
        self.scan(text.as_bytes());
        let count = self.found.len() as u32;
        let mut clean = Vec::with_capacity(text.len());
        let mut previous = 0;
        for (from, to) in self.found.drain(..) {
            clean.extend_from_slice(&self.held[previous..from]);
            clean.extend_from_slice(marker.as_bytes());
            previous = to;
        }
        clean.extend_from_slice(&self.held[previous..]);
        self.held.zeroize();
        self.at = self.start;
        (String::from_utf8_lossy(&clean).into_owned(), count)
    }
    pub fn finish(&mut self) -> Vec<u8> {
        self.at = self.start;
        self.release(self.held.len())
    }
    /// One whole text, between streams.
    pub fn text(&mut self, text: &[u8]) -> String {
        let mut clean = self.push(text);
        clean.extend(self.finish());
        String::from_utf8_lossy(&clean).into_owned()
    }
    /// Lets go of the first `upto` bytes.
    fn release(&mut self, upto: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(upto);
        let mut done = 0;
        while let Some(&(from, to)) = self.found.first()
            && from < upto
        {
            out.extend_from_slice(&self.held[done..from]);
            if !std::mem::take(&mut self.marked) {
                out.extend_from_slice(REDACTED);
            }
            done = to.min(upto);
            if to > upto {
                self.marked = true;
                break;
            }
            self.found.remove(0);
        }
        out.extend_from_slice(&self.held[done..upto]);
        for (from, to) in &mut self.found {
            (*from, *to) = (from.saturating_sub(upto), *to - upto);
        }
        // Moves the rest to the front and clears the bytes behind it.
        let left = self.held.len() - upto;
        self.held.copy_within(upto.., 0);
        self.held[left..].fill(0);
        self.held.truncate(left);
        out
    }
}
