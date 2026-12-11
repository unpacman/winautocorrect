//! Compares what was meant, what was keyed and what the text box really holds, word by word.

use crate::gen::{wanted_text, WordRec};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Typed with a mistake, and the text box now holds the meant word.
    Fixed,
    /// Typed with a mistake, and it is still there unchanged.
    Missed,
    /// Typed with a mistake, and it was changed into something other than the meant word.
    WrongFix,
    /// Typed correctly and left alone.
    Ok,
    /// Typed correctly but changed anyway (a false correction).
    FalseChange,
    /// A made-up word left alone (good: nothing to fix).
    NonsenseKept,
    /// A made-up word that got changed.
    NonsenseChanged,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct WordResult {
    pub i: usize,
    pub lang: String,
    pub kinds: Vec<String>,
    pub target: String,
    pub typed: String,
    /// What the text box holds for this word (or for its group of words, see `group_words`).
    pub actual: String,
    pub outcome: Outcome,
    /// More than 1 when spacing changed and several words had to be judged together.
    pub group_words: usize,
    /// Right letters, different capitals.
    pub case_differs: bool,
}

#[derive(Default, Serialize, Deserialize, Clone, Debug)]
pub struct Tally {
    pub counts: BTreeMap<String, usize>,
}

impl Tally {
    fn add(&mut self, o: Outcome) {
        *self.counts.entry(format!("{o:?}")).or_insert(0) += 1;
    }
    fn get(&self, o: Outcome) -> usize {
        self.counts.get(&format!("{o:?}")).copied().unwrap_or(0)
    }
    pub fn merge(&mut self, other: &Tally) {
        for (k, v) in &other.counts {
            *self.counts.entry(k.clone()).or_insert(0) += v;
        }
    }
}

#[derive(Default, Serialize, Deserialize, Clone, Debug)]
pub struct Summary {
    pub words: usize,
    pub overall: Tally,
    pub by_kind: BTreeMap<String, Tally>,
    pub by_lang: BTreeMap<String, Tally>,
    /// Words of text that appeared in the box with no word behind them (added by something).
    pub extra_tokens: Vec<String>,
    pub actual_equals_intended: bool,
    pub actual_equals_wanted: bool,
    pub case_only_differences: usize,
}

impl Summary {
    pub fn merge(&mut self, o: &Summary) {
        self.words += o.words;
        self.overall.merge(&o.overall);
        for (k, t) in &o.by_kind {
            self.by_kind.entry(k.clone()).or_default().merge(t);
        }
        for (k, t) in &o.by_lang {
            self.by_lang.entry(k.clone()).or_default().merge(t);
        }
        self.extra_tokens.extend(o.extra_tokens.iter().cloned());
        self.case_only_differences += o.case_only_differences;
    }
}

pub fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Non-whitespace runs as (start, end) char offsets.
fn tokens(chars: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let s = i;
        while i < chars.len() && !chars[i].is_whitespace() {
            i += 1;
        }
        out.push((s, i));
    }
    out
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

struct Group {
    /// Intended token range [a, b) and actual token range [c, d).
    a: usize,
    b: usize,
    c: usize,
    d: usize,
}

/// 0 = same, 2 = looks like the same word changed, 3 = different words (cheaper than drop + add,
/// so equal-length stretches still pair up one to one).
fn sub_cost(a: &str, b: &str) -> u32 {
    if a == b {
        return 0;
    }
    let a: Vec<char> = a
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    let b: Vec<char> = b
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    if a.is_empty() || b.is_empty() {
        return 3;
    }
    if a.starts_with(&b) || b.starts_with(&a) {
        return 2;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            cur[j] = (prev[j - 1] + usize::from(a[i - 1] != b[j - 1]))
                .min(prev[j] + 1)
                .min(cur[j - 1] + 1);
        }
        prev = cur;
    }
    if prev[b.len()] * 2 <= a.len().max(b.len()) {
        2
    } else {
        3
    }
}

/// Word-level alignment of intended vs actual tokens (edit distance, substitution allowed).
fn align(it: &[String], at: &[String]) -> Vec<Group> {
    let (n, m) = (it.len(), at.len());
    // ops: 0 = diag, 1 = up (intended token dropped), 2 = left (extra actual token)
    let mut ops = vec![0u8; (n + 1) * (m + 1)];
    let mut prev: Vec<u32> = (0..=m as u32).map(|j| 2 * j).collect();
    for o in ops.iter_mut().take(m + 1).skip(1) {
        *o = 2;
    }
    for i in 1..=n {
        let mut cur = vec![0u32; m + 1];
        cur[0] = 2 * i as u32;
        ops[i * (m + 1)] = 1;
        for j in 1..=m {
            let sub = prev[j - 1] + sub_cost(&it[i - 1], &at[j - 1]);
            let up = prev[j] + 2;
            let left = cur[j - 1] + 2;
            let (v, o) = if sub <= up && sub <= left {
                (sub, 0)
            } else if up <= left {
                (up, 1)
            } else {
                (left, 2)
            };
            cur[j] = v;
            ops[i * (m + 1) + j] = o;
        }
        prev = cur;
    }
    // Backtrace into (i_idx, j_idx, matched) pairs.
    let mut path: Vec<(Option<usize>, Option<usize>)> = Vec::new();
    let (mut i, mut j) = (n, m);
    while i > 0 || j > 0 {
        match ops[i * (m + 1) + j] {
            0 if i > 0 && j > 0 => {
                path.push((Some(i - 1), Some(j - 1)));
                i -= 1;
                j -= 1;
            }
            1 if i > 0 => {
                path.push((Some(i - 1), None));
                i -= 1;
            }
            _ => {
                path.push((None, Some(j - 1)));
                j -= 1;
            }
        }
    }
    path.reverse();
    // Matched pairs stand alone; runs of differences become hunks.
    let mut groups = Vec::new();
    let (mut ci, mut cj) = (0usize, 0usize);
    let mut k = 0;
    while k < path.len() {
        let (pi, pj) = path[k];
        if let (Some(x), Some(y)) = (pi, pj) {
            if it[x] == at[y] {
                groups.push(Group {
                    a: x,
                    b: x + 1,
                    c: y,
                    d: y + 1,
                });
                ci = x + 1;
                cj = y + 1;
                k += 1;
                continue;
            }
        }
        let (a, c) = (ci, cj);
        while k < path.len() {
            let (pi, pj) = path[k];
            if let (Some(x), Some(y)) = (pi, pj) {
                if it[x] == at[y] {
                    break;
                }
            }
            if let Some(x) = pi {
                ci = x + 1;
            }
            if let Some(y) = pj {
                cj = y + 1;
            }
            k += 1;
        }
        let (b, d) = (ci, cj);
        if b - a == d - c {
            for q in 0..(b - a) {
                groups.push(Group {
                    a: a + q,
                    b: a + q + 1,
                    c: c + q,
                    d: c + q + 1,
                });
            }
        } else {
            groups.push(Group { a, b, c, d });
        }
    }
    groups
}

pub fn score(intended: &str, actual: &str, words: &[WordRec]) -> (Vec<WordResult>, Summary) {
    let intended = normalize_newlines(intended);
    let actual = normalize_newlines(actual);
    let ic: Vec<char> = intended.chars().collect();
    let ac: Vec<char> = actual.chars().collect();
    let itok = tokens(&ic);
    let atok = tokens(&ac);
    let its: Vec<String> = itok
        .iter()
        .map(|&(s, e)| ic[s..e].iter().collect())
        .collect();
    let ats: Vec<String> = atok
        .iter()
        .map(|&(s, e)| ac[s..e].iter().collect())
        .collect();
    let mut groups = align(&its, &ats);
    let span = |g: &Group| -> Option<(usize, usize)> {
        if g.a == g.b {
            None
        } else {
            Some((itok[g.a].0, itok[g.b - 1].1))
        }
    };
    // Merge neighbouring groups while a word crosses between them (split words, odd spacing).
    let mut merged: Vec<Group> = Vec::new();
    for g in groups.drain(..) {
        if let (Some(last), Some((gs, _))) = (merged.last_mut(), span(&g)) {
            if let Some((_, le)) = if last.a == last.b {
                None
            } else {
                Some((itok[last.a].0, itok[last.b - 1].1))
            } {
                if words
                    .iter()
                    .any(|w| w.start < le && w.end > gs && w.start < gs)
                {
                    last.b = g.b;
                    last.d = g.d;
                    continue;
                }
            }
        }
        merged.push(g);
    }
    let mut results: Vec<WordResult> = Vec::new();
    let mut sum = Summary {
        words: 0,
        ..Default::default()
    };
    let words_wanted = wanted_text(&intended, words);
    sum.actual_equals_intended = squash(&actual) == squash(&intended);
    sum.actual_equals_wanted = squash(&actual) == squash(&words_wanted);
    let mut seen = vec![false; words.len()];
    for g in &merged {
        let actual_g = if g.c == g.d {
            String::new()
        } else {
            ac[atok[g.c].0..atok[g.d - 1].1].iter().collect::<String>()
        };
        let Some((s, e)) = span(g) else {
            sum.extra_tokens.push(squash(&actual_g));
            continue;
        };
        let members: Vec<&WordRec> = words
            .iter()
            .filter(|w| w.end > s && w.start < e && !seen[w.i])
            .collect();
        for w in &members {
            seen[w.i] = true;
        }
        if members.is_empty() {
            continue;
        }
        let typed_g: String = ic[s..e].iter().collect();
        let mut want_g = String::new();
        let mut pos = s;
        for w in &members {
            let ws = w.start.max(s);
            if ws > pos {
                want_g.extend(&ic[pos..ws]);
            }
            want_g.push_str(&w.target);
            if w.kinds.iter().any(|k| k == "joined") {
                want_g.push(' ');
            }
            pos = w.end.min(e).max(pos);
        }
        if pos < e {
            want_g.extend(&ic[pos..e]);
        }
        let (a, t, wt) = (squash(&actual_g), squash(&typed_g), squash(&want_g));
        let has_caps = members.iter().any(|w| w.kinds.iter().any(|k| k == "caps"));
        let eq_want = a == wt || (!has_caps && a.eq_ignore_ascii_case(&wt));
        let eq_typed = a == t || (!has_caps && a.eq_ignore_ascii_case(&t));
        let case_differs =
            a != wt && a != t && (a.eq_ignore_ascii_case(&wt) || a.eq_ignore_ascii_case(&t));
        for w in &members {
            let flawed = !w.kinds.is_empty();
            let o = if w.lang == "nonsense" {
                if eq_want || eq_typed {
                    Outcome::NonsenseKept
                } else {
                    Outcome::NonsenseChanged
                }
            } else if flawed {
                if eq_want {
                    Outcome::Fixed
                } else if eq_typed {
                    Outcome::Missed
                } else {
                    Outcome::WrongFix
                }
            } else if eq_want || eq_typed {
                Outcome::Ok
            } else {
                Outcome::FalseChange
            };
            if case_differs {
                sum.case_only_differences += 1;
            }
            sum.words += 1;
            sum.overall.add(o);
            sum.by_lang.entry(w.lang.clone()).or_default().add(o);
            if flawed {
                for k in &w.kinds {
                    sum.by_kind.entry(k.clone()).or_default().add(o);
                }
            } else {
                sum.by_kind.entry("(none)".into()).or_default().add(o);
            }
            results.push(WordResult {
                i: w.i,
                lang: w.lang.clone(),
                kinds: w.kinds.clone(),
                target: w.target.clone(),
                typed: w.typed.clone(),
                actual: if members.len() == 1 {
                    strip_like(&a, &t, &w.typed)
                } else {
                    a.clone()
                },
                outcome: o,
                group_words: members.len(),
                case_differs,
            });
        }
    }
    results.sort_by_key(|r| r.i);
    (results, sum)
}

/// Trims the punctuation around a word the same way it surrounds it in the typed token, so the
/// report shows "teh -> the" instead of "teh, -> the,".
fn strip_like(actual: &str, typed_tok: &str, typed_word: &str) -> String {
    if let Some(p) = typed_tok.find(typed_word) {
        let pre = &typed_tok[..p];
        let post = &typed_tok[p + typed_word.len()..];
        if let Some(x) = actual.strip_prefix(pre) {
            if let Some(y) = x.strip_suffix(post) {
                return y.to_string();
            }
        }
    }
    actual.to_string()
}

fn pct(n: usize, d: usize) -> String {
    if d == 0 {
        "-".into()
    } else {
        format!("{:.1}%", 100.0 * n as f64 / d as f64)
    }
}

pub fn render(title: &str, sum: &Summary, results: Option<&[WordResult]>) -> String {
    use Outcome::*;
    let o = &sum.overall;
    let flawed = o.get(Fixed) + o.get(Missed) + o.get(WrongFix);
    let clean = o.get(Ok) + o.get(FalseChange);
    let nons = o.get(NonsenseKept) + o.get(NonsenseChanged);
    let mut r = String::new();
    let _ = writeln!(r, "{title}");
    let _ = writeln!(r, "{}", "=".repeat(title.len().min(78)));
    let _ = writeln!(r, "Words checked: {}", sum.words);
    let _ = writeln!(r);
    let _ = writeln!(r, "Words typed WITH a mistake: {flawed}");
    let _ = writeln!(
        r,
        "  fixed to the meant word : {:>5}  ({})",
        o.get(Fixed),
        pct(o.get(Fixed), flawed)
    );
    let _ = writeln!(
        r,
        "  left as typed (missed)  : {:>5}  ({})",
        o.get(Missed),
        pct(o.get(Missed), flawed)
    );
    let _ = writeln!(
        r,
        "  changed to a wrong word : {:>5}  ({})",
        o.get(WrongFix),
        pct(o.get(WrongFix), flawed)
    );
    let _ = writeln!(r, "Words typed correctly: {clean}");
    let _ = writeln!(
        r,
        "  left alone (good)       : {:>5}  ({})",
        o.get(Ok),
        pct(o.get(Ok), clean)
    );
    let _ = writeln!(
        r,
        "  changed anyway (bad)    : {:>5}  ({})",
        o.get(FalseChange),
        pct(o.get(FalseChange), clean)
    );
    let _ = writeln!(r, "Made-up (nonsense) words: {nons}");
    let _ = writeln!(
        r,
        "  left alone (good)       : {:>5}  ({})",
        o.get(NonsenseKept),
        pct(o.get(NonsenseKept), nons)
    );
    let _ = writeln!(
        r,
        "  changed                 : {:>5}  ({})",
        o.get(NonsenseChanged),
        pct(o.get(NonsenseChanged), nons)
    );
    if sum.case_only_differences > 0 {
        let _ = writeln!(
            r,
            "Capital-letter-only differences (counted as same word): {}",
            sum.case_only_differences
        );
    }
    if !sum.extra_tokens.is_empty() {
        let _ = writeln!(
            r,
            "Text in the box that was never typed: {:?}",
            sum.extra_tokens
        );
    }
    let _ = writeln!(r);
    let _ = writeln!(
        r,
        "By kind of mistake            words  fixed   missed  wrong"
    );
    for (k, t) in &sum.by_kind {
        if k == "(none)" {
            continue;
        }
        let n = t.get(Fixed) + t.get(Missed) + t.get(WrongFix);
        let _ = writeln!(
            r,
            "  {:<27} {:>5}  {:>6}  {:>6}  {:>6}",
            kind_label(k),
            n,
            pct(t.get(Fixed), n),
            pct(t.get(Missed), n),
            pct(t.get(WrongFix), n)
        );
    }
    let _ = writeln!(r);
    let _ = writeln!(
        r,
        "By language        words  fixed(of mistakes)  false changes(of correct words)"
    );
    for (k, t) in &sum.by_lang {
        let n = t.get(Fixed) + t.get(Missed) + t.get(WrongFix);
        let c = t.get(Ok) + t.get(FalseChange);
        let total: usize = t.counts.values().sum();
        let _ = writeln!(
            r,
            "  {:<16} {:>5}  {:>18}  {:>14}",
            lang_label(k),
            total,
            pct(t.get(Fixed), n),
            pct(t.get(FalseChange), c)
        );
    }
    if let Some(res) = results {
        for (title, want) in [
            (
                "Changed anyway although typed correctly (false changes)",
                FalseChange,
            ),
            ("Changed to a wrong word", WrongFix),
            ("Mistakes left as typed (missed)", Missed),
            ("Made-up words that got changed", NonsenseChanged),
            ("Fixed", Fixed),
        ] {
            let list: Vec<&WordResult> = res.iter().filter(|w| w.outcome == want).collect();
            if list.is_empty() {
                continue;
            }
            let _ = writeln!(r);
            let _ = writeln!(r, "{title} ({}):", list.len());
            let _ = writeln!(
                r,
                "  {:<22} {:<22} {:<22} kind",
                "meant", "typed", "now in the box"
            );
            for w in list {
                let g = if w.group_words > 1 {
                    format!(" (judged with {} words around it)", w.group_words - 1)
                } else {
                    String::new()
                };
                let _ = writeln!(
                    r,
                    "  {:<22} {:<22} {:<22} {}{} [{}]",
                    w.target,
                    w.typed,
                    w.actual,
                    w.kinds.join("+"),
                    g,
                    lang_label(&w.lang)
                );
            }
        }
    }
    r
}

fn kind_label(k: &str) -> String {
    match k {
        "swap" => "swapped letters (teh)",
        "neighbor" => "wrong key next door",
        "drop" => "missing letter",
        "double" => "doubled letter",
        "insert" => "extra letter",
        "truncated" => "word not finished",
        "caps" => "two capitals (THe)",
        "vowels" => "vowels left out (nhi)",
        "apostrophe" => "apostrophe left out",
        "joined" => "missing space after",
        "split" => "space inside word",
        other => other,
    }
    .to_string()
}

fn lang_label(k: &str) -> &str {
    match k {
        "en" => "English",
        "hi" => "Hinglish",
        "nonsense" => "made-up",
        "number" => "number",
        o => o,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gen::{plan, Settings};

    fn w(i: usize, lang: &str, target: &str, typed: &str, kinds: &[&str], start: usize) -> WordRec {
        WordRec {
            i,
            lang: lang.into(),
            target: target.into(),
            typed: typed.into(),
            kinds: kinds.iter().map(|s| s.to_string()).collect(),
            self_fixed: false,
            start,
            end: start + typed.chars().count(),
        }
    }

    #[test]
    fn hand_made_example() {
        // "i saw teh cat, nhi pata xyzzu"
        let intended = "i saw teh cat, nhi pata blorpa";
        let words = vec![
            w(0, "en", "i", "i", &[], 0),
            w(1, "en", "saw", "saw", &[], 2),
            w(2, "en", "the", "teh", &["swap"], 6),
            w(3, "en", "cat", "cat", &[], 10),
            w(4, "hi", "nahi", "nhi", &["vowels"], 15),
            w(5, "hi", "pata", "pata", &[], 19),
            w(6, "nonsense", "blorpa", "blorpa", &[], 24),
        ];
        let actual = "I saw the cat, nhi pta blorp";
        let (res, sum) = score(intended, actual, &words);
        let o: Vec<Outcome> = res.iter().map(|r| r.outcome).collect();
        assert_eq!(
            o,
            vec![
                Outcome::Ok,
                Outcome::Ok,
                Outcome::Fixed,
                Outcome::Ok,
                Outcome::Missed,
                Outcome::FalseChange,
                Outcome::NonsenseChanged
            ]
        );
        assert_eq!(res[2].actual, "the");
        assert!(sum.case_only_differences >= 1);
    }

    #[test]
    fn joined_and_split_words() {
        let intended = "goodmorning yaar th e end";
        let words = vec![
            w(0, "en", "good", "good", &["joined"], 0),
            w(1, "en", "morning", "morning", &[], 4),
            w(2, "hi", "yaar", "yaar", &[], 12),
            w(3, "en", "the", "th e", &["split"], 17),
            w(4, "en", "end", "end", &[], 22),
        ];
        let (res, _) = score(intended, "good morning yaar the end", &words);
        let o: Vec<Outcome> = res.iter().map(|r| r.outcome).collect();
        assert_eq!(o[0], Outcome::Fixed);
        assert_eq!(o[2], Outcome::Ok);
        assert_eq!(o[3], Outcome::Fixed);
        assert_eq!(o[4], Outcome::Ok);
        let (res, _) = score(intended, intended, &words);
        assert_eq!(res[0].outcome, Outcome::Missed);
        assert_eq!(res[3].outcome, Outcome::Missed);
    }

    #[test]
    fn untouched_text_is_all_missed_or_ok_and_perfect_text_all_fixed() {
        for seed in 0..25 {
            let p = plan(&Settings {
                seed,
                minutes: 0.5,
                ..Settings::default()
            });
            let (res, sum) = score(&p.intended, &p.intended, &p.words);
            assert_eq!(res.len(), p.words.len(), "seed {seed}");
            assert!(sum.actual_equals_intended);
            for r in &res {
                assert!(
                    matches!(
                        r.outcome,
                        Outcome::Ok | Outcome::Missed | Outcome::NonsenseKept
                    ),
                    "seed {seed} {r:?}"
                );
            }
            let wanted = wanted_text(&p.intended, &p.words);
            let (res, sum) = score(&p.intended, &wanted.replace('\n', "\r\n"), &p.words);
            assert!(sum.actual_equals_wanted, "seed {seed}");
            for r in &res {
                assert!(
                    matches!(
                        r.outcome,
                        Outcome::Ok | Outcome::Fixed | Outcome::NonsenseKept
                    ),
                    "seed {seed} {r:?}"
                );
            }
        }
    }

    #[test]
    fn stopped_early_and_garbled_actual_do_not_panic() {
        let p = plan(&Settings {
            seed: 5,
            minutes: 0.5,
            ..Settings::default()
        });
        let half: String = p.intended.chars().take(p.intended.len() / 2).collect();
        let _ = score(&half, "", &p.words);
        let _ = score(&p.intended, "completely different words here", &p.words);
        let _ = score(&p.intended, &half, &p.words);
    }
}
