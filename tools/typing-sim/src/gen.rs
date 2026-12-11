//! Builds one run's text and its keystroke timeline. Pure logic (no Windows calls), so it is
//! unit-tested on any OS.

use crate::rng::Rng;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

static ENGLISH: &str = include_str!("../data/english.txt");
static HINGLISH: &str = include_str!("../data/hinglish.txt");
static HINGLISH_CHAT: &str = include_str!("../data/hinglish_chat.txt");
static ENGLISH_NEXT: &str = include_str!("../data/english_next.tsv");
static HINGLISH_NEXT: &str = include_str!("../data/hinglish_next.tsv");

const CONTRACTIONS: &[&str] = &[
    "don't",
    "can't",
    "i'm",
    "it's",
    "that's",
    "didn't",
    "won't",
    "i'll",
    "you're",
    "isn't",
    "doesn't",
    "wasn't",
    "we're",
    "they're",
    "i've",
    "let's",
    "there's",
    "couldn't",
    "shouldn't",
];
const NONSENSE_ONSETS: &[&str] = &[
    "b", "bl", "br", "ch", "d", "dh", "f", "g", "gh", "gr", "h", "j", "k", "kh", "l", "m", "n",
    "p", "ph", "pr", "r", "s", "sh", "sk", "st", "t", "th", "tr", "v", "w", "z", "",
];
const NONSENSE_VOWELS: &[&str] = &["a", "e", "i", "o", "u", "aa", "ee", "oo", "ai", "ou", "y"];
const NONSENSE_CODAS: &[&str] = &[
    "", "", "", "n", "r", "s", "t", "k", "m", "l", "nd", "st", "x",
];
const NUMBERS: &[&str] = &[
    "2", "3", "4", "5", "10", "15", "20", "100", "2nd", "1st", "5pm", "10am", "3:30", "2026", "50",
];
const EMOTICONS: &[&str] = &[":)", ":(", ":D", "xD", ":P"];
const FAST_BIGRAMS: &[&str] = &[
    "th", "he", "in", "er", "an", "re", "on", "at", "en", "nd", "ti", "es", "or", "te", "of", "ed",
    "is", "it", "al", "ar", "st", "to", "nt", "ng", "ha", "ka", "ai", "hi", "ki", "ke",
];

fn qwerty_neighbors(c: char) -> &'static str {
    match c {
        'q' => "wa",
        'w' => "qeas",
        'e' => "wrsd",
        'r' => "etdf",
        't' => "ryfg",
        'y' => "tugh",
        'u' => "yihj",
        'i' => "uojk",
        'o' => "ipkl",
        'p' => "ol",
        'a' => "qwsz",
        's' => "awedxz",
        'd' => "serfcx",
        'f' => "drtgvc",
        'g' => "ftyhbv",
        'h' => "gyujnb",
        'j' => "huikmn",
        'k' => "jiolm",
        'l' => "kop",
        'z' => "asx",
        'x' => "zsdc",
        'c' => "xdfv",
        'v' => "cfgb",
        'b' => "vghn",
        'n' => "bhjm",
        'm' => "njk",
        _ => "",
    }
}

fn load_next(list: &'static str) -> HashMap<&'static str, Vec<&'static str>> {
    list.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('\t'))
        .map(|(a, b)| (a, b.split(' ').collect()))
        .collect()
}

fn load(list: &str) -> Vec<&str> {
    list.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub seed: u64,
    pub minutes: f64,
    /// Words per minute; `None` picks a speed for the run (30-65).
    pub wpm: Option<f64>,
    /// Share of sentences that start in English (the rest start in Hinglish).
    pub english_share: f64,
    /// Share of real words that get a deliberate typo.
    pub typo_rate: f64,
    /// Share of words where the "typist" slips, notices, backspaces and fixes it at once.
    pub self_fix_rate: f64,
    /// No Enter key at all (for chat boxes where Enter sends the message).
    pub no_enter: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            seed: 1,
            minutes: 1.0,
            wpm: None,
            english_share: 0.5,
            typo_rate: 0.2,
            self_fix_rate: 0.04,
            no_enter: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct WordRec {
    pub i: usize,
    /// "en", "hi" (Hinglish), "nonsense" or "number".
    pub lang: String,
    /// The word as meant (what a perfect autocorrect should leave behind).
    pub target: String,
    /// What was really keyed for this word (after any backspace self-fix).
    pub typed: String,
    /// Deliberate mistakes in `typed` (empty = typed correctly).
    pub kinds: Vec<String>,
    /// The typist hit a wrong key, backspaced and retyped it (final text unaffected).
    pub self_fixed: bool,
    /// Char offsets of `typed` in the intended text. For `joined`, the missing space follows.
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Backspace,
}

#[derive(Clone, Debug)]
pub struct Step {
    pub key: Key,
    /// Time between the previous key going down and this one going down.
    pub gap_ms: f64,
    pub hold_ms: f64,
}

pub struct Plan {
    pub steps: Vec<Step>,
    pub intended: String,
    pub words: Vec<WordRec>,
    pub wpm: f64,
    pub planned_ms: f64,
}

struct Builder<'a> {
    rng: Rng,
    s: &'a Settings,
    en: Vec<&'static str>,
    hi: Vec<&'static str>,
    hi_chat: Vec<&'static str>,
    en_next: HashMap<&'static str, Vec<&'static str>>,
    hi_next: HashMap<&'static str, Vec<&'static str>>,
    /// Previous word in the same sentence, to pick likely next words (phrases, not word salad).
    last: Option<String>,
    budget: f64,
    steps: Vec<Step>,
    words: Vec<WordRec>,
    /// Characters currently in the intended text.
    len: usize,
    intended: String,
    t: f64,
    base_ms: f64,
    burst_mult: f64,
    burst_left: usize,
    prev: Option<char>,
    pending_pause: f64,
}

impl<'a> Builder<'a> {
    fn key(&mut self, key: Key) {
        let ch = match key {
            Key::Char(c) => c,
            Key::Backspace => '\u{8}',
        };
        let mut g = self.base_ms * self.rng.lognormal(0.33) * self.burst_mult;
        if let (Some(p), true) = (self.prev, ch.is_ascii_lowercase()) {
            let bg: String = [p.to_ascii_lowercase(), ch].iter().collect();
            if FAST_BIGRAMS.contains(&bg.as_str()) {
                g *= 0.78;
            }
        }
        if ch.is_ascii_uppercase() {
            g *= 1.25;
        } else if ch == '\n' {
            g *= 1.6;
        } else if ch.is_ascii_punctuation() {
            g *= 1.4;
        } else if ch == '\u{8}' {
            g *= 0.8;
        }
        g = g.clamp(25.0, 2500.0) + self.pending_pause;
        self.pending_pause = 0.0;
        let hold = self.rng.normal(95.0, 20.0).clamp(40.0, 190.0);
        self.t += g;
        self.steps.push(Step {
            key,
            gap_ms: g,
            hold_ms: hold,
        });
        match key {
            Key::Char(c) => {
                self.intended.push(c);
                self.len += 1;
            }
            Key::Backspace => {
                self.intended.pop();
                self.len -= 1;
            }
        }
        self.prev = Some(ch);
    }

    fn type_str(&mut self, s: &str) {
        for c in s.chars() {
            self.key(Key::Char(c));
        }
    }

    fn pause(&mut self, lo: f64, hi: f64) {
        self.pending_pause += self.rng.range(lo, hi);
    }

    fn next_burst(&mut self) {
        if self.burst_left == 0 {
            self.burst_mult = *self.rng.pick(&[0.7, 0.85, 1.0, 1.0, 1.0, 1.15, 1.35]);
            self.burst_left = self.rng.int(2, 7);
        }
        self.burst_left -= 1;
    }

    fn follow(&mut self, en: bool) -> Option<String> {
        let last = self.last.clone()?;
        let table = if en { &self.en_next } else { &self.hi_next };
        let list = table.get(last.as_str())?.clone();
        if !self.rng.chance(0.7) {
            return None;
        }
        let n = list.len();
        Some(list[self.rng.zipf(n, 0.6)].to_string())
    }

    fn english_word(&mut self) -> String {
        if let Some(w) = self.follow(true) {
            return w;
        }
        if self.rng.chance(0.06) {
            return self.rng.pick(CONTRACTIONS).to_string();
        }
        let n = self.en.len();
        self.en[self.rng.zipf(n, 1.05)].to_string()
    }

    fn hinglish_word(&mut self) -> String {
        if let Some(w) = self.follow(false) {
            return w;
        }
        if self.rng.chance(0.6) {
            // Everyday chat words (equal weights in the source, so pick evenly).
            self.rng.pick(&self.hi_chat.clone()).to_string()
        } else {
            let n = self.hi.len();
            self.hi[self.rng.zipf(n, 0.85)].to_string()
        }
    }

    fn nonsense_word(&mut self) -> String {
        let syl = self.rng.int(2, 3);
        let mut w = String::new();
        for _ in 0..syl {
            w.push_str(self.rng.pick(NONSENSE_ONSETS));
            w.push_str(self.rng.pick(NONSENSE_VOWELS));
        }
        w.push_str(self.rng.pick(NONSENSE_CODAS));
        w
    }

    /// Applies one deliberate mistake. Returns the kind and the new spelling.
    fn typo(&mut self, w: &str, lang: &str, avoid: &[String]) -> Option<(String, String)> {
        let c: Vec<char> = w.chars().collect();
        let n = c.len();
        // The owner's habit: swapping two letters when typing fast. It gets the most weight.
        let kinds = [
            "swap",
            "neighbor",
            "drop",
            "double",
            "insert",
            "truncated",
            "caps",
            "vowels",
            "apostrophe",
        ];
        let weights = [
            34.0,
            14.0,
            14.0,
            9.0,
            6.0,
            9.0,
            3.0,
            if lang == "hi" { 9.0 } else { 1.5 },
            if w.contains('\'') { 60.0 } else { 0.0 },
        ];
        for _attempt in 0..8 {
            let k = kinds[self.rng.weighted(&weights)];
            if avoid.iter().any(|a| a == k) {
                continue;
            }
            let letters: Vec<usize> = (0..n).filter(|&i| c[i].is_ascii_alphabetic()).collect();
            let out: Option<String> = match k {
                "swap" if n >= 2 => {
                    // Fast hands usually swap in the middle or at the end of a word.
                    let cand: Vec<usize> = (0..n - 1)
                        .filter(|&i| {
                            c[i] != c[i + 1]
                                && c[i].is_ascii_alphabetic()
                                && c[i + 1].is_ascii_alphabetic()
                        })
                        .collect();
                    if cand.is_empty() {
                        None
                    } else {
                        let i = if cand.len() > 1 && self.rng.chance(0.75) {
                            cand[self.rng.int(1, cand.len() - 1)]
                        } else {
                            cand[0]
                        };
                        let mut d = c.clone();
                        d.swap(i, i + 1);
                        Some(d.into_iter().collect())
                    }
                }
                "neighbor" if !letters.is_empty() => {
                    let i = *self.rng.pick(&letters);
                    let nb: Vec<char> = qwerty_neighbors(c[i].to_ascii_lowercase())
                        .chars()
                        .collect();
                    if nb.is_empty() {
                        None
                    } else {
                        let mut d = c.clone();
                        let r = *self.rng.pick(&nb);
                        d[i] = if c[i].is_ascii_uppercase() {
                            r.to_ascii_uppercase()
                        } else {
                            r
                        };
                        Some(d.into_iter().collect())
                    }
                }
                "drop" if n >= 3 => {
                    let i = self.rng.int(1, n - 1);
                    let mut d = c.clone();
                    d.remove(i);
                    Some(d.into_iter().collect())
                }
                "double" if n >= 2 && !letters.is_empty() => {
                    let i = *self.rng.pick(&letters);
                    let mut d = c.clone();
                    d.insert(i, c[i]);
                    Some(d.into_iter().collect())
                }
                "insert" if !letters.is_empty() => {
                    let i = *self.rng.pick(&letters);
                    let nb: Vec<char> = qwerty_neighbors(c[i].to_ascii_lowercase())
                        .chars()
                        .collect();
                    if nb.is_empty() {
                        None
                    } else {
                        let mut d = c.clone();
                        let at = if self.rng.chance(0.5) { i } else { i + 1 };
                        d.insert(at, *self.rng.pick(&nb));
                        Some(d.into_iter().collect())
                    }
                }
                "truncated" if n >= 4 => {
                    let keep = ((n as f64) * self.rng.range(0.4, 0.8)).round() as usize;
                    let keep = keep.clamp(2, n - 1);
                    Some(c[..keep].iter().collect())
                }
                "caps" if n >= 3 && c[0].is_ascii_uppercase() && c[1].is_ascii_lowercase() => {
                    let mut d = c.clone();
                    d[1] = d[1].to_ascii_uppercase();
                    Some(d.into_iter().collect())
                }
                "vowels" if n >= 4 => {
                    // Chat shorthand: drop one or two vowels after the first letter (nahi -> nhi).
                    let vi: Vec<usize> = (1..n).filter(|&i| "aeiou".contains(c[i])).collect();
                    if vi.is_empty() {
                        None
                    } else {
                        let drop_n = if vi.len() > 1 && self.rng.chance(0.4) {
                            2
                        } else {
                            1
                        };
                        let mut picks = vi.clone();
                        let mut gone = Vec::new();
                        for _ in 0..drop_n {
                            let j = self.rng.int(0, picks.len() - 1);
                            gone.push(picks.remove(j));
                        }
                        Some(
                            c.iter()
                                .enumerate()
                                .filter(|(i, _)| !gone.contains(i))
                                .map(|(_, ch)| *ch)
                                .collect(),
                        )
                    }
                }
                "apostrophe" if w.contains('\'') => Some(w.replace('\'', "")),
                _ => None,
            };
            if let Some(o) = out {
                if o != w && !o.is_empty() {
                    return Some((k.to_string(), o));
                }
            }
        }
        None
    }

    /// Types one word (with any self-fix) and records it.
    fn word(&mut self, lang: &str, target: String, capital: bool) -> usize {
        let target = if capital { capitalize(&target) } else { target };
        let mut typed = target.clone();
        let mut kinds: Vec<String> = Vec::new();
        if lang == "en" || lang == "hi" {
            if self.rng.chance(self.s.typo_rate) {
                if let Some((k, t)) = self.typo(&typed, lang, &kinds) {
                    kinds.push(k);
                    typed = t;
                    if self.rng.chance(0.12) && kinds[0] != "truncated" {
                        if let Some((k2, t2)) = self.typo(&typed, lang, &kinds) {
                            if t2 != target {
                                kinds.push(k2);
                                typed = t2;
                            }
                        }
                    }
                }
            }
            // A space slipped inside the word ("th e").
            if kinds.is_empty() && typed.len() >= 4 && self.rng.chance(0.007) {
                let i = self.rng.int(1, typed.len() - 2);
                typed.insert(i, ' ');
                kinds.push("split".into());
            }
        }
        let start = self.len;
        let chars: Vec<char> = typed.chars().collect();
        let mut self_fixed = false;
        if chars.len() >= 3 && !typed.contains(' ') && self.rng.chance(self.s.self_fix_rate) {
            let p = self.rng.int(1, chars.len() - 1);
            let nb: Vec<char> = qwerty_neighbors(chars[p].to_ascii_lowercase())
                .chars()
                .collect();
            if !nb.is_empty() {
                self_fixed = true;
                let wrong = *self.rng.pick(&nb);
                let extra = self.rng.int(0, 2).min(chars.len() - p - 1);
                for &ch in &chars[..p] {
                    self.key(Key::Char(ch));
                }
                self.key(Key::Char(wrong));
                for &ch in &chars[p + 1..p + 1 + extra] {
                    self.key(Key::Char(ch));
                }
                self.pause(150.0, 600.0);
                for _ in 0..extra + 1 {
                    self.key(Key::Backspace);
                }
                self.pause(50.0, 250.0);
                for &ch in &chars[p..] {
                    self.key(Key::Char(ch));
                }
            }
        }
        if !self_fixed {
            self.type_str(&typed);
        }
        let i = self.words.len();
        self.words.push(WordRec {
            i,
            lang: lang.into(),
            target,
            typed,
            kinds,
            self_fixed,
            start,
            end: self.len,
        });
        i
    }

    fn sentence(&mut self) {
        let mut lang = if self.rng.chance(self.s.english_share) {
            "en"
        } else {
            "hi"
        };
        let n = self.rng.int(3, 15);
        let cap_style = self.rng.chance(0.65);
        let mut question = false;
        self.last = None;
        for wi in 0..n {
            self.next_burst();
            // Code-mixing: hop to the other language for a word or a few.
            if wi > 0 && self.rng.chance(0.2) {
                lang = if lang == "en" { "hi" } else { "en" };
            }
            let r = self.rng.f();
            let (wlang, w) = if r < 0.04 {
                ("nonsense", self.nonsense_word())
            } else if r < 0.055 {
                ("number", self.rng.pick(NUMBERS).to_string())
            } else if lang == "en" {
                ("en", self.english_word())
            } else {
                ("hi", self.hinglish_word())
            };
            if [
                "kya", "kyun", "kaise", "kab", "kahan", "kaun", "what", "why", "how", "where",
            ]
            .contains(&w.as_str())
            {
                question = true;
            }
            let capital = (wi == 0 && cap_style)
                || (w == "i" && cap_style)
                || w.starts_with("i'") && cap_style;
            // Occasionally wrap a word in quotes or brackets.
            let wrap = if wi > 0 && wi + 1 < n && self.rng.chance(0.01) {
                Some(*self.rng.pick(&[("\"", "\""), ("(", ")")]))
            } else {
                None
            };
            if let Some((o, _)) = wrap {
                self.type_str(o);
            }
            // People rarely repeat a word by accident ("the the"); keep it rare.
            let mut w = w;
            if !self.rng.chance(0.03) {
                for _ in 0..6 {
                    if self.last.as_deref() != Some(w.as_str()) {
                        break;
                    }
                    w = if lang == "en" {
                        self.english_word()
                    } else {
                        self.hinglish_word()
                    };
                }
            }
            self.last = Some(w.clone());
            let idx = self.word(wlang, w, capital);
            if let Some((_, c)) = wrap {
                self.type_str(c);
            }
            if self.t >= self.budget {
                break; // time is up: finish this sentence here
            }
            if wi + 1 < n {
                // Between words: a comma now and then, sometimes odd punctuation or spacing.
                let p = self.rng.f();
                if p < 0.07 {
                    self.type_str(",");
                } else if p < 0.08 {
                    self.type_str(" -");
                } else if p < 0.087 {
                    let p = *self.rng.pick(&[";", ":", "..."]);
                    self.type_str(p);
                }
                let sp = self.rng.f();
                if sp < 0.015
                    && !self.words[idx].typed.contains(' ')
                    && self.words[idx].kinds.is_empty()
                    && p >= 0.087
                {
                    self.words[idx].kinds.push("joined".into()); // missing space
                } else if sp < 0.035 {
                    self.type_str("  ");
                } else {
                    self.type_str(" ");
                }
                if self.rng.chance(0.05) {
                    self.pause(300.0, 1200.0); // thinking
                } else if self.rng.chance(0.01) {
                    self.pause(2500.0, 6000.0); // distracted
                }
            }
        }
        let end = if question && self.rng.chance(0.7) {
            *self.rng.pick(&["?", "??", "?!", "?"])
        } else {
            let k = self.rng.weighted(&[50.0, 15.0, 8.0, 8.0, 3.0, 2.0]);
            [".", "", "!", "...", "..", ""][k]
        };
        self.type_str(end);
        if self.rng.chance(0.02) {
            let e = *self.rng.pick(EMOTICONS);
            self.type_str(" ");
            self.type_str(e);
        }
        self.pause(300.0, 1500.0);
    }

    fn newline(&mut self, s: &str) {
        if self.s.no_enter {
            self.type_str(" ");
        } else {
            self.type_str(s);
        }
    }
}

fn capitalize(w: &str) -> String {
    let mut c = w.chars();
    match c.next() {
        Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
        None => String::new(),
    }
}

/// Plans a whole run: text, mistakes and the keystroke timeline.
pub fn plan(s: &Settings) -> Plan {
    let mut rng = Rng::new(s.seed);
    let wpm = s
        .wpm
        .unwrap_or_else(|| rng.range(30.0, 65.0))
        .clamp(5.0, 200.0);
    let mut b = Builder {
        rng,
        s,
        en: load(ENGLISH),
        hi: load(HINGLISH),
        hi_chat: load(HINGLISH_CHAT),
        steps: Vec::new(),
        words: Vec::new(),
        len: 0,
        intended: String::new(),
        t: 0.0,
        base_ms: 60_000.0 / (wpm * 5.0),
        burst_mult: 1.0,
        burst_left: 0,
        prev: None,
        pending_pause: 0.0,
        en_next: load_next(ENGLISH_NEXT),
        hi_next: load_next(HINGLISH_NEXT),
        last: None,
        budget: s.minutes * 60_000.0,
    };
    let budget = b.budget;
    'outer: loop {
        let sentences = 1 + b.rng.weighted(&[20.0, 30.0, 25.0, 15.0, 10.0]);
        for si in 0..sentences {
            b.sentence();
            if b.t >= budget {
                break 'outer;
            }
            if si + 1 < sentences {
                let r = b.rng.f();
                if r < 0.12 {
                    b.newline("\n");
                } else if r < 0.15 {
                    b.type_str("  ");
                } else {
                    b.type_str(" ");
                }
            }
        }
        let r = b.rng.f();
        b.newline(if r < 0.8 {
            "\n\n"
        } else if r < 0.95 {
            "\n"
        } else {
            "\n\n\n"
        });
        b.pause(1000.0, 3000.0);
    }
    Plan {
        planned_ms: b.t,
        steps: b.steps,
        intended: b.intended,
        words: b.words,
        wpm,
    }
}

#[cfg(test)]
/// Replays keys into a buffer: the text a plain text box holds if nothing changes it.
pub fn replay(steps: &[Step]) -> String {
    let mut out = String::new();
    for st in steps {
        match st.key {
            Key::Char(c) => out.push(c),
            Key::Backspace => {
                out.pop();
            }
        }
    }
    out
}

/// The fully correct text: every word as meant, missing spaces restored, split words joined.
pub fn wanted_text(intended: &str, words: &[WordRec]) -> String {
    let chars: Vec<char> = intended.chars().collect();
    let mut out = String::new();
    let mut pos = 0;
    for w in words {
        if w.end > chars.len() {
            break;
        }
        out.extend(&chars[pos..w.start]);
        out.push_str(&w.target);
        if w.kinds.iter().any(|k| k == "joined") {
            out.push(' ');
        }
        pos = w.end;
    }
    out.extend(&chars[pos.min(chars.len())..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(seed: u64, minutes: f64) -> Settings {
        Settings {
            seed,
            minutes,
            ..Settings::default()
        }
    }

    #[test]
    fn same_seed_same_plan_new_seed_new_text() {
        let a = plan(&s(42, 1.0));
        let b = plan(&s(42, 1.0));
        let c = plan(&s(43, 1.0));
        assert_eq!(a.intended, b.intended);
        assert_eq!(a.words, b.words);
        assert_ne!(a.intended, c.intended);
    }

    #[test]
    fn replay_matches_intended_and_offsets_match_words() {
        for seed in 0..40 {
            let p = plan(&s(seed, 0.5));
            assert_eq!(replay(&p.steps), p.intended, "seed {seed}");
            let chars: Vec<char> = p.intended.chars().collect();
            for w in &p.words {
                let got: String = chars[w.start..w.end].iter().collect();
                assert_eq!(got, w.typed, "seed {seed} word {}", w.i);
                assert_eq!(
                    w.kinds.iter().all(|k| k == "joined"),
                    w.typed == w.target,
                    "seed {seed} {:?}",
                    w
                );
            }
        }
    }

    #[test]
    fn duration_roughly_honoured_and_mix_present() {
        let p = plan(&s(7, 2.0));
        assert!(
            p.planned_ms >= 120_000.0 && p.planned_ms < 135_000.0,
            "{}",
            p.planned_ms
        );
        let mut kinds = std::collections::BTreeMap::new();
        for w in &p.words {
            *kinds.entry(w.lang.clone()).or_insert(0) += 1;
            for k in &w.kinds {
                *kinds.entry(k.clone()).or_insert(0) += 1;
            }
        }
        for want in ["en", "hi", "nonsense", "swap"] {
            assert!(
                kinds.get(want).copied().unwrap_or(0) > 0,
                "{want} missing: {kinds:?}"
            );
        }
        assert!(p.intended.contains('\n'));
        assert!(p.intended.is_ascii());
    }

    #[test]
    fn many_runs_cover_every_kind_and_swap_leads() {
        let mut kinds = std::collections::BTreeMap::new();
        for seed in 100..250 {
            for w in plan(&s(seed, 1.0)).words {
                for k in w.kinds {
                    *kinds.entry(k).or_insert(0usize) += 1;
                }
            }
        }
        for k in [
            "swap",
            "neighbor",
            "drop",
            "double",
            "insert",
            "truncated",
            "caps",
            "vowels",
            "apostrophe",
            "joined",
            "split",
        ] {
            assert!(kinds.contains_key(k), "{k} never produced: {kinds:?}");
        }
        let max = kinds.iter().max_by_key(|(_, v)| **v).unwrap().0.clone();
        assert_eq!(max, "swap", "{kinds:?}");
    }

    #[test]
    fn no_enter_mode_has_no_newlines() {
        let p = plan(&Settings {
            no_enter: true,
            ..s(9, 1.0)
        });
        assert!(!p.intended.contains('\n'));
    }

    #[test]
    fn wanted_text_fixes_everything() {
        let p = plan(&s(11, 1.0));
        let w = wanted_text(&p.intended, &p.words);
        for r in &p.words {
            if !r.kinds.is_empty() && r.kinds[0] != "split" {
                assert!(w.contains(&r.target));
            }
        }
    }
}
