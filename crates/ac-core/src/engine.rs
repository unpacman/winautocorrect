//! Core platform-agnostic `CorrectionEngine`.
//!
//! Pure, deterministic, thread-safe (via immutable `&self` evaluation), and
//! completely decoupled from Windows hooks, focus, clipboard, or GUI state.

use std::sync::Arc;

use crate::builtin_data::build_default_dictionary;
use crate::case_preserve::{apply_case_and_style, normalize_apostrophe, strip_outer_punctuation};
use crate::conflict::{detect_conflicts, ConflictReport};
use crate::dictionary::{CorrectionRule, LayeredDictionary};
use crate::extensions::{ExternalDictProvider, PackValidity};
use crate::fuzzy::find_fuzzy_candidates_with_packs;
use crate::improvements::evaluate_improvements;
use crate::protected::{classify_protected, is_likely_proper_noun};
use crate::types::{
    Candidate, CorrectionDecision, EnginePolicy, IgnoreReason, LabAnalysis, LabTokenSpan,
    MatchSource, WordContext,
};

/// The platform-agnostic autocorrection engine.
#[derive(Debug, Clone)]
pub struct CorrectionEngine {
    pub dictionary: LayeredDictionary,
    pub policy: EnginePolicy,
    pub external_packs: Option<Arc<dyn ExternalDictProvider>>,
}

impl Default for CorrectionEngine {
    fn default() -> Self {
        Self::new(build_default_dictionary(), EnginePolicy::default())
    }
}

impl CorrectionEngine {
    /// Hinglish shorthand: `lower` typed without (some of) its vowels. Returns the full spelling
    /// when exactly one is far more common than both the shorthand and any other expansion;
    /// otherwise `fallback`.
    #[allow(clippy::too_many_arguments)]
    fn shorthand_or(
        &self,
        fallback: CorrectionDecision,
        raw_token: &str,
        token: &str,
        lower: &str,
        lead: &str,
        trail: &str,
        own_frequency: u32,
        hinglish_context: bool,
    ) -> CorrectionDecision {
        const MAX_ADDED_VOWELS: usize = 3;
        /// The chosen spelling must be this many times more common than the next one that needs
        /// as few added vowels.
        const CLEAR_WINNER: u32 = 3;
        const MAX_SHORTHAND_LEN: usize = 5;
        if !self.policy.improvements.hinglish_shorthand
            || self.policy.weak_word_override_ratio <= 0.0
            // Two letters (`tm`, `hm`, `mr`) are too often an abbreviation or several words.
            || lower.chars().count() < 3
            // Shorthand is how short words are typed (`upr`, `mjhe`, `smjh`); a long spelling one
            // vowel short (`chhodat`) is as often a different word form.
            || lower.chars().count() > MAX_SHORTHAND_LEN
            // Shorthand drops vowels (`upr`, `nhi`, `smjh`): a spelling that already has two or
            // more (`bahot`) is a full spelling, not shorthand.
            || lower.chars().filter(|c| "aeiou".contains(*c)).count() > 1
            // Typed in lower case only, and not an abbreviation (`Mr`, `dr.`, `MRI`).
            || !token.chars().all(|c| c.is_ascii_lowercase())
            || trail.starts_with('.')
        {
            return fallback;
        }
        let Some(packs) = self.external_packs.as_ref() else {
            return fallback;
        };
        // Outside Hindi context, a word missing one vowel may be English chat shorthand (`wht`,
        // `tht`, `nme`, `grl`). A common English word one vowel away is written out instead,
        // when it clearly beats any other; rarer English words (`dent`, `koch`, `beta`) do not
        // count, and a word an explicit rule knows (`pls`, `thx`) is left to that rule.
        // A word an explicit rule knows (`pls`, `thx`, informal rules that only fire at the
        // Aggressive level) is left to that rule outside Hindi context.
        if !hinglish_context && own_frequency == 0 && packs.lookup_rule(lower).is_some() {
            return fallback;
        }
        // Only for a word with no vowel at all, so a Hinglish word (`tak`, `bas`) never turns
        // into English (`take`, `base`); and in Hindi context too: `frm` among Hindi words is
        // still `from`, not the loanword `farm`.
        if !lower.chars().any(|c| "aeiou".contains(c)) {
            let mut english: Vec<(String, u32)> = packs
                .fuzzy_vocab_candidates(lower, 1)
                .into_iter()
                .filter(|(w, _)| {
                    w.chars().count() == lower.chars().count() + 1 && is_vowel_expansion(lower, w)
                })
                .filter_map(|(w, _)| packs.english_frequency(&w).map(|f| (w, f)))
                .filter(|(_, f)| *f >= COMMON_ENGLISH)
                .collect();
            english.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            english.dedup_by(|a, b| a.0 == b.0);
            if let Some((best, f)) = english.first().cloned() {
                let second = english.get(1).map_or(0, |e| e.1);
                if f < CLEAR_WINNER.saturating_mul(second) {
                    return fallback;
                }
                let cased =
                    apply_case_and_style(token, &best, crate::types::CaseMode::CasePreserving);
                return CorrectionDecision::auto_correct(
                    raw_token,
                    format!("{}{}{}", lead, cased, trail),
                    0.9,
                    MatchSource::LanguageImprovement,
                    Some("imp:english_shorthand".to_string()),
                    format!("Chat shorthand: '{}' is '{}' without a vowel.", token, best),
                    Vec::new(),
                );
            }
        }
        let mut expansions: Vec<(String, u32)> = packs
            .romanised_vocab_candidates(lower, MAX_ADDED_VOWELS)
            .into_iter()
            .filter(|(w, _)| w.len() > lower.len() && is_vowel_expansion(lower, w))
            // Vowels go between the typed letters, not after them: an added ending is another
            // word form (`smjh` is `samajh`, not `samjha`).
            .filter(|(w, _)| w.chars().last() == lower.chars().last())
            .collect();
        // Fewest added vowels first (`rhe` -> `rahe`, not `raahe`), then most common.
        expansions.sort_by(|a, b| {
            a.0.len()
                .cmp(&b.0.len())
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a.0.cmp(&b.0))
        });
        expansions.dedup_by(|a, b| a.0 == b.0);
        let Some((best, best_freq)) = expansions.first().cloned() else {
            return fallback;
        };
        let runner_up = expansions
            .iter()
            .skip(1)
            .filter(|e| e.0.len() == best.len())
            .map(|e| e.1)
            .max()
            .unwrap_or(0);
        // Dropping vowels is a deliberate habit, so a smaller margin than for typos is enough.
        let ratio = (self.policy.weak_word_override_ratio / 5.0).max(1.0);
        if (best_freq as f32) < ratio * own_frequency.max(1) as f32
            || best_freq < CLEAR_WINNER.saturating_mul(runner_up)
        {
            return fallback;
        }
        let cased = apply_case_and_style(token, &best, crate::types::CaseMode::CasePreserving);
        CorrectionDecision::auto_correct(
            raw_token,
            format!("{}{}{}", lead, cased, trail),
            0.9,
            MatchSource::LanguageImprovement,
            Some("imp:hinglish_shorthand".to_string()),
            format!(
                "Hinglish shorthand: '{}' is '{}' without vowels, and the full spelling is far more common.",
                token, best
            ),
            Vec::new(),
        )
    }

    /// Whether the previous word is romanised Hindi and not English (`abhi`, `upar`, `diwar`;
    /// not homographs such as `main` or `par`, nor words English shares).
    fn in_hinglish_context(&self, ctx: &WordContext) -> bool {
        let Some(prev) = ctx.previous_word.as_deref() else {
            return false;
        };
        let (_, prev, _) = strip_outer_punctuation(prev);
        let prev = prev.to_lowercase();
        let Some(packs) = self.external_packs.as_ref() else {
            return false;
        };
        !prev.is_empty()
            && !self.dictionary.is_valid_word(&prev)
            && matches!(packs.validity(&prev), PackValidity::Weak { .. })
            && packs.english_frequency(&prev).is_none()
    }

    /// Whether the previous word is English (or there is none and the rest of the sentence is
    /// unknown): `ovre` after `jumped` is a slip of `over`.
    /// `THe` -> `The` for a known word. A three-letter word is fixed only when it is a common
    /// English word (`THe`, `ARe`, `BUt`): rarer short ones are often written that way on purpose
    /// (`MSc`, `BSc`, `IDs`, `MHz`).
    fn double_capital_fix(
        &self,
        raw_token: &str,
        lead: &str,
        token: &str,
        trail: &str,
        lower: &str,
    ) -> Option<CorrectionDecision> {
        if !self.policy.improvements.double_capitalization
            || crate::case_preserve::detect_case_pattern(token)
                != crate::types::CasePattern::DoubleCap
        {
            return None;
        }
        let letters = token.chars().filter(|c| c.is_alphabetic()).count();
        let known = match &self.external_packs {
            Some(p) if letters <= 3 => p
                .english_frequency(lower)
                .is_some_and(|f| f >= COMMON_ENGLISH),
            // Rare English words and tech terms are often cased on purpose (`BTech`, `MTech`);
            // romanised Hindi words have no such forms (`BHai`).
            Some(p) => match p.english_frequency(lower) {
                Some(f) => f >= DOUBLE_CAP_MIN_ENGLISH,
                None => matches!(
                    p.validity(lower),
                    PackValidity::Strong | PackValidity::Weak { noisy: false, .. }
                ),
            },
            None => false,
        } || (letters > 3 && self.dictionary.is_valid_word(lower));
        if !known {
            return None;
        }
        let mut chars = token.chars();
        let first = chars.next()?;
        let fixed: String = std::iter::once(first)
            .chain(chars.flat_map(char::to_lowercase))
            .collect();
        Some(CorrectionDecision::auto_correct(
            raw_token,
            format!("{lead}{fixed}{trail}"),
            0.96,
            MatchSource::LanguageImprovement,
            Some("imp:double_cap".to_string()),
            "Fixed accidental double capitalization on a known word.",
            Vec::new(),
        ))
    }

    /// `hTe` -> `The`: a lowercase letter then a capital then only lowercase letters, where
    /// swapping the first two letters gives a known word. Two-letter words only for a short list
    /// of common words, so units and symbols (`mA`, `kB`, `pH`, `nA`, `dB`) are never touched.
    fn swapped_capital_fix(
        &self,
        raw_token: &str,
        lead: &str,
        token: &str,
        trail: &str,
    ) -> Option<CorrectionDecision> {
        const TWO_LETTER: [&str; 32] = [
            "it", "of", "or", "by", "is", "in", "on", "at", "as", "to", "so", "no", "do", "go",
            "he", "we", "me", "my", "up", "us", "if", "be", "ok", "ek", "ke", "ki", "se", "ne",
            "hi", "ho", "ya", "ab",
        ];
        if !self.policy.improvements.double_capitalization {
            return None;
        }
        let chars: Vec<char> = token.chars().collect();
        if chars.len() < 2
            || !chars[0].is_lowercase()
            || !chars[1].is_uppercase()
            || !chars[2..].iter().all(|c| c.is_lowercase())
        {
            return None;
        }
        let swapped: String = [chars[1], chars[0]]
            .iter()
            .chain(chars[2..].iter())
            .collect();
        let lower = swapped.to_lowercase();
        let known = if chars.len() == 2 {
            TWO_LETTER.contains(&lower.as_str())
        } else {
            self.dictionary.is_valid_word(&lower)
                || self.external_packs.as_ref().is_some_and(|p| {
                    matches!(
                        p.validity(&lower),
                        PackValidity::Strong | PackValidity::Weak { noisy: false, .. }
                    )
                })
        };
        if !known {
            return None;
        }
        Some(CorrectionDecision::auto_correct(
            raw_token,
            format!("{lead}{swapped}{trail}"),
            0.96,
            MatchSource::LanguageImprovement,
            Some("imp:swapped_capital".to_string()),
            "The first two letters were swapped together with the capital.",
            Vec::new(),
        ))
    }

    /// The previous word, lower-cased, when it gives context to this one: an English word in
    /// the same clause (no full stop, comma or other mark after it).
    fn context_word(&self, ctx: &WordContext) -> Option<String> {
        let prev = ctx.previous_word.as_deref()?;
        let (_, bare, trail) = strip_outer_punctuation(prev);
        if !trail.is_empty() || bare.is_empty() || !self.after_english(ctx) {
            return None;
        }
        Some(bare.to_lowercase())
    }

    /// Bigram tie-break between candidates the word alone leaves open (`the staet` -> state,
    /// `to staet` -> start): the pick must follow the previous word far more often than every
    /// other one-edit candidate does. Unlisted pairs count as just under the list's cut-off.
    fn context_pick(&self, ctx: &WordContext, candidates: &[Candidate]) -> Option<usize> {
        let prev = self.context_word(ctx)?;
        let packs = self.external_packs.as_ref()?;
        let mut scored: Vec<(usize, u32)> = candidates
            .iter()
            .enumerate()
            .take(CONTEXT_CANDIDATES)
            .filter(|(_, c)| c.edit_distance == 1)
            .map(|(i, c)| {
                let f = packs
                    .english_bigram_frequency(&prev, &c.replacement.to_lowercase())
                    .unwrap_or(0);
                (i, f)
            })
            .collect();
        scored.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let &(best, b1) = scored.first()?;
        let b2 = scored
            .get(1)
            .map(|x| x.1)
            .unwrap_or(0)
            .max(BIGRAM_LIST_FLOOR);
        let c = &candidates[best];
        let slip_like = is_typing_slip(c)
            || is_extra_key_slip(c)
            || c.score >= self.policy.high_confidence_threshold;
        (slip_like
            && c.score >= self.policy.moderate_confidence_threshold
            && b1 as u64 >= CONTEXT_LEAD * b2 as u64)
            .then_some(best)
    }

    /// A real word typed for another one a slip away (`turn of` -> turn off, `one fo` is no
    /// word): only when the previous word is English, the typed pair is not a listed phrase, and
    /// exactly one slip of the word follows the previous word very often. Never at the
    /// Conservative level, never in careful mode (a dictionary guess, not a rule).
    fn real_word_fix(
        &self,
        raw_token: &str,
        token: &str,
        lower: &str,
        lead: &str,
        trail: &str,
        ctx: &WordContext,
    ) -> Option<CorrectionDecision> {
        if !self.policy.enable_fuzzy_matching
            || REAL_WORD_SCORE < self.policy.high_confidence_threshold
            || self.in_hinglish_context(ctx)
            || !lower.chars().all(|c| c.is_ascii_lowercase())
            || token.chars().skip(1).any(|c| c.is_uppercase())
        {
            return None;
        }
        let prev = self.context_word(ctx)?;
        let packs = self.external_packs.as_ref()?;
        // Only English words are second-guessed, never the commonest ones (`no`, `in`, `is`
        // are meant far more often than slipped into), and never a pair English uses.
        if packs.english_frequency(lower)? >= JOINED_FUNCTION_WORD {
            return None;
        }
        if packs.english_bigram_frequency(&prev, lower).is_some() {
            return None;
        }
        let mut policy = self.policy.clone();
        policy.min_fuzzy_word_len = 2;
        let candidates = find_fuzzy_candidates_with_packs(
            lower,
            &self.dictionary.built_in_vocab,
            self.external_packs.as_deref(),
            &policy,
            10,
        );
        let mut scored: Vec<(&Candidate, u32)> = candidates
            .iter()
            .filter(|c| {
                c.replacement != lower
                    && (is_typing_slip(c) || is_extra_key_slip(c))
                    && packs.english_frequency(&c.replacement).is_some()
            })
            .map(|c| {
                let f = packs
                    .english_bigram_frequency(&prev, &c.replacement)
                    .unwrap_or(0);
                (c, f)
            })
            .collect();
        scored.sort_by_key(|b| std::cmp::Reverse(b.1));
        let &(best, b1) = scored.first()?;
        let b2 = scored
            .get(1)
            .map(|x| x.1)
            .unwrap_or(0)
            .max(BIGRAM_LIST_FLOOR);
        if (b1 as u64) < REAL_WORD_LEAD * BIGRAM_LIST_FLOOR as u64
            || (b1 as u64) < CONTEXT_LEAD * b2 as u64
        {
            return None;
        }
        let cased = apply_case_and_style(
            token,
            &best.replacement,
            crate::types::CaseMode::CasePreserving,
        );
        Some(CorrectionDecision::auto_correct(
            raw_token,
            format!("{lead}{cased}{trail}"),
            REAL_WORD_SCORE,
            MatchSource::FuzzyDictionary,
            Some("ctx:real_word".to_string()),
            format!(
                "'{} {}' is no common phrase, while '{} {}' is very common: {}.",
                prev, lower, prev, best.replacement, best.rationale
            ),
            Vec::new(),
        ))
    }

    /// Step 7b: a two- or three-letter word, unknown everywhere, typed right after an English
    /// word, that is one key slip from exactly one of the commonest English words (or the word
    /// before picks it out). Short Hindi shorthand (`hm`, `kr`, `tm`) is not touched: it is a
    /// listed spelling, so it never reaches this step, and a Hindi word before it switches this off.
    fn short_word_slip(
        &self,
        raw_token: &str,
        token: &str,
        lower: &str,
        lead: &str,
        trail: &str,
        ctx: &WordContext,
    ) -> Option<CorrectionDecision> {
        let len = lower.chars().count();
        if !(2..=3).contains(&len)
            || SHORT_SLIP_SCORE < self.policy.high_confidence_threshold
            || !self.policy.enable_fuzzy_matching
            || !lower.chars().all(|c| c.is_ascii_lowercase())
            || token.chars().skip(1).any(|c| c.is_uppercase())
            || self.in_hinglish_context(ctx)
            || !self.after_english(ctx)
        {
            return None;
        }
        let packs = self.external_packs.as_ref()?;
        let min = if len == 2 {
            SHORT_SLIP_MIN_2
        } else {
            SHORT_SLIP_MIN_3
        };
        let mut policy = self.policy.clone();
        policy.min_fuzzy_word_len = 2;
        let candidates: Vec<Candidate> = find_fuzzy_candidates_with_packs(
            lower,
            &self.dictionary.built_in_vocab,
            self.external_packs.as_deref(),
            &policy,
            10,
        )
        .into_iter()
        .filter(|c| {
            (is_typing_slip(c) || is_extra_key_slip(c))
                && packs
                    .english_frequency(&c.replacement)
                    .is_some_and(|f| f >= min)
        })
        .collect();
        let pick = match candidates.len() {
            0 => return None,
            1 => 0,
            _ => {
                let mut by_freq: Vec<(usize, u32)> = candidates
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (i, packs.english_frequency(&c.replacement).unwrap_or(0)))
                    .collect();
                by_freq.sort_by_key(|x| std::cmp::Reverse(x.1));
                if by_freq[0].1 as u64 >= SHORT_SLIP_LEAD * by_freq[1].1 as u64 {
                    by_freq[0].0
                } else {
                    self.context_pick(ctx, &candidates)?
                }
            }
        };
        let c = &candidates[pick];
        let cased = apply_case_and_style(
            token,
            &c.replacement,
            crate::types::CaseMode::CasePreserving,
        );
        Some(CorrectionDecision::auto_correct(
            raw_token,
            format!("{lead}{cased}{trail}"),
            SHORT_SLIP_SCORE,
            MatchSource::FuzzyDictionary,
            Some("imp:short_word_slip".to_string()),
            format!(
                "'{}' is one key slip from the very common word '{}': {}.",
                token, c.replacement, c.rationale
            ),
            Vec::new(),
        ))
    }

    fn after_english(&self, ctx: &WordContext) -> bool {
        let Some(prev) = ctx.previous_word.as_deref() else {
            return false;
        };
        let (_, prev, _) = strip_outer_punctuation(prev);
        let prev = prev.to_lowercase();
        !prev.is_empty()
            && (self.dictionary.is_valid_word(&prev)
                || self
                    .external_packs
                    .as_ref()
                    .is_some_and(|p| p.english_frequency(&prev).is_some()))
    }

    /// Short forms written out only right after a Hindi word. Original list, chosen from how often
    /// each form means one word in real Hinglish chat (hinglishNorm corpus, used for measurement
    /// only): `kr` is `kar` 174 times in 178, `k` is `ke` in most Hindi contexts, while `h`
    /// (hai / hain / other) and `b` (bhi / be / boy) are too mixed and stay as typed.
    fn hinglish_context_word(
        &self,
        raw_token: &str,
        token: &str,
        lower: &str,
        lead: &str,
        trail: &str,
        ctx: &WordContext,
    ) -> Option<CorrectionDecision> {
        const CONTEXT_FORMS: [(&str, &str); 7] = [
            ("k", "ke"),
            ("kr", "kar"),
            ("pr", "par"),
            ("tm", "tum"),
            ("hm", "hum"),
            ("mt", "mat"),
            // English `see` after a Hindi word is nearly always the postposition (`upar se`).
            ("see", "se"),
        ];
        if !self.policy.improvements.hinglish_shorthand
            || !token.chars().all(|c| c.is_ascii_lowercase())
        {
            return None;
        }
        let (_, full) = CONTEXT_FORMS.iter().find(|(short, _)| *short == lower)?;
        if !self.in_hinglish_context(ctx) {
            return None;
        }
        Some(CorrectionDecision::auto_correct(
            raw_token,
            format!("{}{}{}", lead, full, trail),
            0.9,
            MatchSource::LanguageImprovement,
            Some("imp:hinglish_context".to_string()),
            format!(
                "After the Hindi word '{}', '{}' is the short form of '{}'.",
                ctx.previous_word.as_deref().unwrap_or_default(),
                token,
                full
            ),
            Vec::new(),
        ))
    }

    /// Step 5 for a spelling the packs know only weakly (see [`PackValidity::Weak`]): keep it,
    /// unless an unambiguous, high-confidence word one edit away is far more common.
    #[allow(clippy::too_many_arguments)]
    fn weak_word_decision(
        &self,
        raw_token: &str,
        token: &str,
        lower: &str,
        lead: &str,
        trail: &str,
        own_frequency: u32,
        collision: CollisionOverride,
    ) -> CorrectionDecision {
        let keep = || {
            CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::ValidDictionaryWord,
                format!("'{}' is a valid dictionary word.", token),
            )
        };
        let ratio = self.policy.weak_word_override_ratio;
        if ratio <= 0.0 || !self.policy.enable_fuzzy_matching {
            return keep();
        }
        // A known spelling is only overridden by a single-edit neighbour, so short words may use
        // every kind of edit here (`upr` -> `upar`), not just letter swaps.
        // English first: among English words a listed collision spelling is read as an English
        // slip, so two-letter ones (`ou`, `fr`, `eh`) are looked at too.
        let english_slip = collision == CollisionOverride::Slip;
        let mut policy = self.policy.clone();
        policy.min_fuzzy_word_len = policy
            .min_fuzzy_word_len
            .min(if english_slip { 2 } else { 3 });
        let candidates = find_fuzzy_candidates_with_packs(
            lower,
            &self.dictionary.built_in_vocab,
            self.external_packs.as_deref(),
            &policy,
            10,
        );
        // Never "fix" a known spelling by dropping a letter (`upr` -> `up`, `rhe` -> `re`): the
        // noise these lists hold is swapped or missing letters, not extra ones. Among English
        // words an extra key next to the right one is a slip too (`pof` -> of, `salle` -> sale).
        let typed_len = lower.chars().count();
        let is_english = |w: &str| {
            self.dictionary.is_valid_word(w)
                || self
                    .external_packs
                    .as_ref()
                    .is_some_and(|p| p.english_frequency(w).is_some())
        };
        let candidates: Vec<Candidate> = candidates
            .into_iter()
            .filter(|c| {
                c.replacement.chars().count() >= typed_len
                    || (english_slip
                        && is_english(&c.replacement)
                        && (is_typing_slip(c) || is_extra_key_slip(c)))
            })
            .collect();
        let Some(top) = candidates.first() else {
            return self.shorthand_or(
                keep(),
                raw_token,
                token,
                lower,
                lead,
                trail,
                own_frequency,
                false,
            );
        };
        // Overriding a known spelling needs a clear winner by frequency, not just by score:
        // `yarr` stays (yard and yarn are both plausible, and it is also Hinglish for yaar).
        let unambiguous = candidates.len() < 2
            // A listed spelling is only overridden on the strict test (`yarr` stays).
            || dominates_all(
                &candidates,
                self.policy.frequency_dominance_ratio.max(1.0),
                true,
                false,
            );
        let far_more_common = top.frequency as f32 >= ratio * own_frequency.max(1) as f32;
        // A spelling seen almost never is noise itself (`abih`, seen 11 times). Otherwise only a
        // spelling from the list of English collisions (`ovre`, `fxo`) may become an English word:
        // the extended list is full of real names and variants one letter from English
        // (`reinhart`, `vejar`), and Hinglish has many valid variants one letter apart
        // (`bhejwane` / `bhejwana`).
        let english_target = self
            .external_packs
            .as_ref()
            .is_some_and(|p| p.english_frequency(&top.replacement).is_some())
            || self.dictionary.is_valid_word(&top.replacement);
        // A noise spelling becomes a romanised word only by undoing a letter swap: other single
        // edits between rare romanised spellings (`sheshank` / `shashank`) are as often two real
        // names or variants as a typo.
        let swap_of_rare_spelling = own_frequency <= NOISE_FREQUENCY
            && top
                .rationale
                .starts_with("adjacent character transposition");
        let collision_ok = match collision {
            CollisionOverride::Never => false,
            CollisionOverride::SwapOnly => top
                .rationale
                .starts_with("adjacent character transposition"),
            CollisionOverride::Slip => true,
        };
        let acceptable_target = (collision_ok && english_target)
            || (own_frequency <= NOISE_FREQUENCY && english_target && is_typing_slip(top))
            || swap_of_rare_spelling;
        if top.edit_distance != 1
            || top.score < self.policy.high_confidence_threshold
            || !unambiguous
            || !far_more_common
            || !acceptable_target
        {
            return self.shorthand_or(
                keep(),
                raw_token,
                token,
                lower,
                lead,
                trail,
                own_frequency,
                false,
            );
        }
        let cased = apply_case_and_style(
            token,
            &top.replacement,
            crate::types::CaseMode::CasePreserving,
        );
        let replacement = format!("{}{}{}", lead, cased, trail);
        CorrectionDecision::auto_correct(
            raw_token,
            replacement,
            top.score,
            MatchSource::FuzzyDictionary,
            None,
            format!(
                "'{}' is only a rare romanised spelling; '{}' is one slip away and {}x more common: {}.",
                token,
                top.replacement,
                (top.frequency / own_frequency.max(1)),
                top.rationale
            ),
            candidates,
        )
    }

    pub fn new(dictionary: LayeredDictionary, policy: EnginePolicy) -> Self {
        Self {
            dictionary,
            policy,
            external_packs: None,
        }
    }

    pub fn with_external_packs(mut self, packs: Arc<dyn ExternalDictProvider>) -> Self {
        self.external_packs = Some(packs);
        self
    }

    /// Evaluates a single word token and returns a fully explainable `CorrectionDecision`.
    ///
    /// Evaluation pipeline (strictly preserving false-positive prevention):
    /// 1. User exception check (blocks all corrections).
    /// 2. Protected token check (URLs, emails, paths, numbers, acronyms, code identifiers).
    /// 3. Explicit rules in precedence order: App-Specific -> User -> Built-In.
    /// 4. Optional language improvements (double-cap, unambiguous contractions, diacritics, repeats, safe affixes).
    /// 5. Valid word check (user-accepted words & built-in vocabulary -> untouched).
    /// 6. Mid-sentence proper noun guard (unknown Title Case word mid-sentence -> untouched).
    /// 7. Conservative fuzzy dictionary matching with 3-tier confidence & ambiguity margin.
    pub fn evaluate_word(&self, raw_token: &str, ctx: &WordContext) -> CorrectionDecision {
        use unicode_normalization::{is_nfc_quick, IsNormalized, UnicodeNormalization};
        // Unicode NFC: a token typed with combining marks (e.g. `cafe` + U+0301) must
        // match NFC dictionary entries (`café`). Only the *lookup form* is normalized;
        // `original` always stays the raw typed text so that actuation deletes exactly
        // the characters the user typed.
        if is_nfc_quick(raw_token.chars()) == IsNormalized::Yes {
            return keep_double_capital_abbreviation(self.evaluate_word_normalized(raw_token, ctx));
        }
        let nfc: String = raw_token.nfc().collect();
        let mut decision = self.evaluate_word_normalized(&nfc, ctx);
        decision.original = raw_token.to_string();
        keep_double_capital_abbreviation(decision)
    }

    fn evaluate_word_normalized(&self, raw_token: &str, ctx: &WordContext) -> CorrectionDecision {
        let (lead, token, trail) = strip_outer_punctuation(raw_token);
        if token.is_empty() {
            return CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::EmptyOrTooShort,
                "Token contains no word characters.",
            );
        }

        let norm = normalize_apostrophe(token);
        let lower = norm.to_lowercase();

        // 1. User exceptions always win
        if self.dictionary.is_exception(&lower) {
            return CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::UserException,
                format!("'{}' is listed in user exceptions.", token),
            );
        }

        // 1b. Explicit case-sensitive App/User rules may override protected tokens (as documented in protected.rs)
        if let Some(app_exe) = ctx.app_exe.as_deref() {
            if let Some(rule) = self.dictionary.lookup_app_rule(app_exe, token) {
                if rule.case_mode == crate::types::CaseMode::CaseSensitive {
                    return self.decision_from_rule(
                        raw_token,
                        lead,
                        token,
                        trail,
                        rule,
                        MatchSource::AppSpecificRule,
                    );
                }
            }
        }
        if let Some(rule) = self.dictionary.lookup_user_rule(token) {
            if rule.case_mode == crate::types::CaseMode::CaseSensitive {
                return self.decision_from_rule(
                    raw_token,
                    lead,
                    token,
                    trail,
                    rule,
                    MatchSource::UserRule,
                );
            }
        }

        // 1c. Hinglish sentence context: right after a Hindi word, a few very common short forms
        // and one English look-alike are written out (`diwar k upr see` -> `diwar ke upar se`).
        if let Some(d) = self.hinglish_context_word(raw_token, token, &lower, lead, trail, ctx) {
            return d;
        }

        // 1d. The first two letters swapped, capital included (`hTe`, `uOr`, `tI`). Mixed case
        // would otherwise read as a code identifier, but this exact shape plus a known word once
        // the two letters are swapped back is a typing slip.
        if !self.dictionary.is_user_accepted(&lower) {
            if let Some(decision) = self.swapped_capital_fix(raw_token, lead, token, trail) {
                return decision;
            }
        }

        // 2. Protected tokens (URLs, emails, paths, numbers, code identifiers, acronyms)
        if let Some(reason) = classify_protected(token, ctx) {
            return CorrectionDecision::no_change(
                raw_token,
                reason.clone(),
                format!("Skipped protected token ({:?}).", reason),
            );
        }

        // 3. Explicit rules: App-Specific -> User -> User-Accepted -> Homograph Guard -> Built-In -> External Packs
        if let Some(app_exe) = ctx.app_exe.as_deref() {
            if let Some(rule) = self.dictionary.lookup_app_rule(app_exe, token) {
                return self.decision_from_rule(
                    raw_token,
                    lead,
                    token,
                    trail,
                    rule,
                    MatchSource::AppSpecificRule,
                );
            }
        }
        if let Some(rule) = self.dictionary.lookup_user_rule(token) {
            return self.decision_from_rule(
                raw_token,
                lead,
                token,
                trail,
                rule,
                MatchSource::UserRule,
            );
        }
        // User-accepted words block built-in rules and fuzzy matching (so user can override built-in rules by adding the word)
        if self.dictionary.is_user_accepted(&lower) {
            return CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::UserAcceptedWord,
                format!("'{}' is in your accepted user vocabulary.", token),
            );
        }
        // Shift held a moment too long (`THe`, `STart`): only the case changes, so this is safe for
        // every known word, including ones only a language pack knows and homographs (`the`).
        if let Some(decision) = self.double_capital_fix(raw_token, lead, token, trail, &lower) {
            return decision;
        }
        // Cross-lingual homograph guards in mounted language packs block built-in/pack/fuzzy rewrites
        if let Some(packs) = &self.external_packs {
            if packs.is_homograph_guarded(&lower) {
                return CorrectionDecision::no_change(
                    raw_token,
                    IgnoreReason::ValidDictionaryWord,
                    format!(
                        "'{}' is protected by a cross-lingual homograph guard.",
                        token
                    ),
                );
            }
        }
        if let Some(rule) = self.dictionary.lookup_built_in_rule(token) {
            return self.decision_from_rule(
                raw_token,
                lead,
                token,
                trail,
                rule,
                MatchSource::BuiltInRule,
            );
        }
        if let Some(packs) = &self.external_packs {
            // Community (Wikipedia-derived) rules are generic data; they must never rewrite a word that
            // another mounted pack (for example Hinglish) vouches for. The noisy romanised lists only
            // vouch weakly: a spelling they share with English typos (`beeing`, `caling`) or saw
            // almost never is the typo the community list says it is.
            let vouched = |w: &str| {
                self.dictionary.is_valid_word(w)
                    || match packs.validity(w) {
                        PackValidity::NotFound => false,
                        PackValidity::Strong | PackValidity::Weak { noisy: false, .. } => true,
                        PackValidity::Weak {
                            frequency,
                            english_collision,
                            ..
                        } => !english_collision && frequency > NOISE_FREQUENCY,
                    }
            };
            // Nor a word that is plainly Hinglish typed without vowels (`gya` is `gaya`, not `gay`).
            let hinglish_shorthand = |w: &str| {
                self.shorthand_or(
                    CorrectionDecision::no_change(raw_token, IgnoreReason::NoCandidateFound, ""),
                    raw_token,
                    token,
                    w,
                    lead,
                    trail,
                    0,
                    true,
                )
                .rule_id
                .as_deref()
                    == Some("imp:hinglish_shorthand")
            };
            if let Some(rule) = packs.lookup_rule(&lower).filter(|r| {
                self.rule_allowed(r)
                    && !(is_community_category(r.category.as_deref())
                        && (vouched(&lower) || hinglish_shorthand(&lower)))
            }) {
                return self.decision_from_rule(
                    raw_token,
                    lead,
                    token,
                    trail,
                    &rule,
                    MatchSource::BuiltInRule,
                );
            }
        }

        // 3b. Stretched short words are expression, not typos (`hiii`, `tooo`, `plzzz`, `sooo`);
        // explicit rules above still apply:
        // a letter held for 3+ characters in a word that is tiny without it. (`bloood` is
        // longer and still gets fixed.)
        if is_stretched_short_word(&lower) {
            return CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::EmptyOrTooShort,
                format!("'{}' is a stretched word, kept as typed.", token),
            );
        }

        // 4. Optional language improvements (double-cap, contractions, diacritics, repeats, safe affixes)
        if let Some(mut decision) =
            evaluate_improvements(token, &lower, &self.dictionary, &self.policy.improvements)
        {
            if let Some(rep) = decision.replacement.take() {
                let full_rep = format!("{}{}{}", lead, rep, trail);
                decision.original = raw_token.to_string();
                decision.replacement = Some(full_rep);
            }
            return decision;
        }

        // 5. Valid dictionary word (built-in OR mounted language pack) -> NEVER modify without an
        //    explicit rule. Exception: a spelling known only from the large romanised-Hindi lists
        //    ("weak") gives way to a far more common word one typing slip away.
        let pack_validity = if self.dictionary.is_valid_word(&lower) {
            PackValidity::Strong
        } else {
            self.external_packs
                .as_ref()
                .map_or(PackValidity::NotFound, |p| p.validity(&lower))
        };
        match pack_validity {
            PackValidity::Strong => {
                if let Some(fix) = self.real_word_fix(raw_token, token, &lower, lead, trail, ctx) {
                    return fix;
                }
                return CorrectionDecision::no_change(
                    raw_token,
                    IgnoreReason::ValidDictionaryWord,
                    format!("'{}' is a valid dictionary word.", token),
                );
            }
            PackValidity::Weak {
                frequency,
                noisy,
                english_collision,
            } => {
                if !noisy {
                    // A curated Hinglish spelling: only shorthand is ever written out.
                    let keep = CorrectionDecision::no_change(
                        raw_token,
                        IgnoreReason::ValidDictionaryWord,
                        format!("'{}' is a valid dictionary word.", token),
                    );
                    return self.shorthand_or(
                        keep,
                        raw_token,
                        token,
                        &lower,
                        lead,
                        trail,
                        frequency,
                        self.in_hinglish_context(ctx),
                    );
                }
                return self.weak_word_decision(
                    raw_token,
                    token,
                    &lower,
                    lead,
                    trail,
                    frequency,
                    // Among English words a collision spelling is an English slip (`jumped
                    // ovre`); among Hindi ones it is Hindi (`uss ladki`, `meko bata`).
                    // With no word before it, only a letter swap counts (`ovre` -> over).
                    match (
                        english_collision && !self.in_hinglish_context(ctx),
                        ctx.previous_word.is_none(),
                    ) {
                        (false, _) => CollisionOverride::Never,
                        (true, true) => CollisionOverride::SwapOnly,
                        (true, false) if self.after_english(ctx) => CollisionOverride::Slip,
                        (true, false) => CollisionOverride::Never,
                    },
                );
            }
            PackValidity::NotFound => {}
        }

        // 5b. The possessive of a known word (`the user's`, `the creators'`) is right as typed:
        //     dropping the apostrophe (`users`) only looks like a fix.
        if let Some(stem) = possessive_stem(&lower) {
            // An everyday word or a listed term of four letters or more (`repo's`), not a short
            // abbreviation (`lst's` is a slip of let's).
            let known = self.dictionary.is_valid_word(stem)
                || self.external_packs.as_ref().is_some_and(|p| {
                    p.english_frequency(stem)
                        .is_some_and(|f| f >= JOINED_PART_MIN)
                        || matches!(p.validity(stem), PackValidity::Weak { noisy: false, .. })
                        || (stem.chars().count() >= 4
                            && matches!(p.validity(stem), PackValidity::Strong))
                });
            if known {
                return CorrectionDecision::no_change(
                    raw_token,
                    IgnoreReason::ValidDictionaryWord,
                    format!("'{}' is the possessive of a known word.", token),
                );
            }
        }

        // 6. Unknown proper noun mid-sentence -> leave untouched, unless it is plainly a capitalised
        //    common English word with swapped letters (`Cotnact`, `Nwe`): real names are rarely
        //    a letter swap of a common word that is far more common than every rival.
        if is_likely_proper_noun(token, ctx) && !self.capitalised_swap_of_common_word(&lower) {
            return CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::ProtectedProperNoun,
                format!("'{}' appears to be a mid-sentence proper noun.", token),
            );
        }

        // 7. Fuzzy dictionary spellchecking (3-tier confidence + ambiguity margin)
        if !self.policy.enable_fuzzy_matching {
            return CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::FeatureDisabled,
                "Fuzzy matching is disabled by policy.",
            );
        }

        // Right after a Hindi word, an unknown word is far more often Hinglish typed without
        // vowels (`mujhe smjh`) than a slip of an English word (`smh`).
        if self.in_hinglish_context(ctx) {
            let shorthand = self.shorthand_or(
                CorrectionDecision::no_change(raw_token, IgnoreReason::NoCandidateFound, ""),
                raw_token,
                token,
                &lower,
                lead,
                trail,
                0,
                true,
            );
            if shorthand.kind == crate::types::DecisionKind::AutoCorrect {
                return shorthand;
            }
        }

        // A word an explicit rule knows but the policy holds back (`upto`, informal forms that
        // only fire at the Aggressive level) is known, not a typo: no guessing.
        if self
            .external_packs
            .as_ref()
            .is_some_and(|p| p.lookup_rule(&lower).is_some())
        {
            return CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::NoCandidateFound,
                format!("'{}' has a rule that this level does not apply.", token),
            );
        }

        let candidates = find_fuzzy_candidates_with_packs(
            &lower,
            &self.dictionary.built_in_vocab,
            self.external_packs.as_deref(),
            &self.policy,
            10,
        );
        // 7a. Two words typed without the space between them (`withthe`, `basedon`, `phirse`):
        //     split them when both halves are everyday words and no single word fits better.
        if let Some(split) = self.joined_words_fix(
            raw_token,
            token,
            &lower,
            lead,
            trail,
            candidates.first(),
            self.in_hinglish_context(ctx),
        ) {
            return split;
        }
        // 7b. A two- or three-letter slip of one of the commonest English words, after an
        //     English word (`the fhe` -> the, `number oc` -> of, `it wzs` -> was).
        if let Some(fix) = self.short_word_slip(raw_token, token, &lower, lead, trail, ctx) {
            return fix;
        }
        // Three letters with at most one vowel (`yha`, `hlo`, `bkl`): a letter swap to a rare
        // English word (`yah`, `hol`, `blk`) is a worse guess than Hinglish or chat shorthand
        // (`yaha`), so shorthand goes first unless the swap gives a common word (`adn` -> and).
        // The same holds for any word with no vowel at all (`smjh` is `samajh`, not `smh`).
        let vowels = lower.chars().filter(|c| "aeiou".contains(*c)).count();
        let three_letters = lower.chars().count() == 3 && vowels <= 1;
        if (three_letters || vowels == 0)
            && !candidates.first().is_some_and(|c| {
                self.external_packs
                    .as_ref()
                    .and_then(|p| p.english_frequency(&c.replacement))
                    .is_some_and(|f| f >= COMMON_ENGLISH)
                    || self.dictionary.is_valid_word(&c.replacement)
            })
        {
            let shorthand = self.shorthand_or(
                CorrectionDecision::no_change(raw_token, IgnoreReason::NoCandidateFound, ""),
                raw_token,
                token,
                &lower,
                lead,
                trail,
                0,
                false,
            );
            if shorthand.kind == crate::types::DecisionKind::AutoCorrect {
                return shorthand;
            }
            if three_letters && !candidates.is_empty() {
                return CorrectionDecision::no_change(
                    raw_token,
                    IgnoreReason::LowConfidence,
                    format!("'{}' is too short to guess from a letter swap.", token),
                );
            }
        }
        let Some(top) = candidates.first() else {
            let none = CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::NoCandidateFound,
                "No sufficiently close dictionary candidate found.",
            );
            // Unknown everywhere: it may still be Hinglish typed without vowels (`smjh`).
            return self.shorthand_or(none, raw_token, token, &lower, lead, trail, 0, false);
        };

        let formatted_candidates: Vec<Candidate> = candidates
            .iter()
            .map(|c| {
                let mut cloned = c.clone();
                let cased = apply_case_and_style(
                    token,
                    &c.replacement,
                    crate::types::CaseMode::CasePreserving,
                );
                cloned.replacement = format!("{}{}{}", lead, cased, trail);
                cloned
            })
            .collect();

        let top_score = top.score;
        let second_score = candidates.get(1).map(|c| c.score).unwrap_or(0.0);
        let margin = top_score - second_score;
        // Romanised Hindi has many valid spellings one letter apart, so a Hindi target gets the
        // strict test; the allowance for rivals that are no slip is for English targets.
        let english_top = self.dictionary.is_valid_word(&top.replacement)
            || self
                .external_packs
                .as_ref()
                .is_some_and(|p| p.english_frequency(&top.replacement).is_some());
        let english_context = self.after_english(ctx) && !self.in_hinglish_context(ctx);
        let is_ambiguous = candidates.len() >= 2
            && margin < self.policy.ambiguity_margin
            // A close runner-up is no real doubt when the best match is a common typing slip
            // and far more common than every rival (`bronw` -> brown, not brow or bronx).
            // After an English word, an extra neighbouring key counts as a slip too (`foer`).
            && !((is_typing_slip(top) || (english_context && is_extra_key_slip(top)))
                && dominates_all(
                    &candidates,
                    self.policy.frequency_dominance_ratio,
                    !english_top,
                    english_context,
                ))
            // Swapped letters win close calls (the owner's habit: `dotsi` is dosti, `logn` is
            // long): a best-ranked swap is only in doubt against another comparably common swap.
            && !swap_wins_close_call(&candidates, !english_top);

        // Tier 1: High confidence AND unambiguous
        if top_score >= self.policy.high_confidence_threshold && !is_ambiguous {
            let replacement = formatted_candidates[0].replacement.clone();
            return CorrectionDecision::auto_correct(
                raw_token,
                replacement,
                top_score,
                MatchSource::FuzzyDictionary,
                None,
                format!(
                    "High-confidence fuzzy match ({:.2}, margin {:.2}): {}.",
                    top_score, margin, top.rationale
                ),
                formatted_candidates,
            );
        }

        // Tier 1b: close candidates the previous word tells apart (`the staet` -> state).
        if is_ambiguous && top_score >= self.policy.moderate_confidence_threshold {
            if let Some(i) = self.context_pick(ctx, &candidates) {
                let c = &candidates[i];
                return CorrectionDecision::auto_correct(
                    raw_token,
                    formatted_candidates[i].replacement.clone(),
                    c.score,
                    MatchSource::FuzzyDictionary,
                    Some("ctx:bigram".to_string()),
                    format!(
                        "Close candidates; '{}' follows '{}' far more often: {}.",
                        c.replacement,
                        ctx.previous_word.as_deref().unwrap_or_default(),
                        c.rationale
                    ),
                    formatted_candidates,
                );
            }
        }

        // Tier 2: Moderate confidence (or high score but ambiguous) -> suggest ONLY if suggestions enabled
        if top_score >= self.policy.moderate_confidence_threshold {
            if self.policy.suggestions_enabled {
                let reason_text = if is_ambiguous {
                    format!(
                        "Ambiguous candidates (top {:.2} vs second {:.2}); suggesting instead of auto-correcting.",
                        top_score, second_score
                    )
                } else {
                    format!(
                        "Moderate-confidence fuzzy match ({:.2}); suggesting instead of auto-correcting.",
                        top_score
                    )
                };
                return CorrectionDecision::suggest(
                    raw_token,
                    top_score,
                    MatchSource::FuzzyDictionary,
                    reason_text,
                    formatted_candidates,
                );
            } else {
                let ignore = if is_ambiguous {
                    IgnoreReason::AmbiguousCandidates
                } else {
                    IgnoreReason::LowConfidence
                };
                return CorrectionDecision {
                    original: raw_token.to_string(),
                    replacement: None,
                    kind: crate::types::DecisionKind::NoChange,
                    confidence: crate::types::ConfidenceTier::Moderate,
                    confidence_score: top_score,
                    source: Some(MatchSource::FuzzyDictionary),
                    rule_id: None,
                    ignore_reason: Some(ignore),
                    explanation: format!(
                        "Left untouched (score {:.2}, ambiguous={}); suggestions are disabled.",
                        top_score, is_ambiguous
                    ),
                    candidates: formatted_candidates,
                };
            }
        }

        // Tier 3: Low confidence -> untouched
        CorrectionDecision::no_change(
            raw_token,
            IgnoreReason::LowConfidence,
            format!(
                "Top candidate score ({:.2}) is below moderate threshold.",
                top_score
            ),
        )
    }

    /// Category gating: informal expansions and uncertain community rules only fire when the policy allows them.
    fn rule_allowed(&self, rule: &crate::dictionary::CorrectionRule) -> bool {
        match rule.category.as_deref() {
            Some("informal_expansion") => self.policy.allow_informal_expansion,
            Some("community_uncertain") => self.policy.allow_uncertain_community_rules,
            _ => true,
        }
    }

    fn decision_from_rule(
        &self,
        raw_token: &str,
        lead: &str,
        token: &str,
        trail: &str,
        rule: &CorrectionRule,
        source: MatchSource,
    ) -> CorrectionDecision {
        let formatted_core = apply_case_and_style(token, &rule.replacement, rule.case_mode);
        let full_replacement = format!("{}{}{}", lead, formatted_core, trail);

        if full_replacement == raw_token {
            return CorrectionDecision::no_change(
                raw_token,
                IgnoreReason::ValidDictionaryWord,
                format!("Matched rule '{}' produced identical text.", rule.id),
            );
        }

        let cand = Candidate {
            replacement: full_replacement.clone(),
            score: 1.0,
            edit_distance: 1,
            source,
            rule_id: Some(rule.id.clone()),
            rationale: format!(
                "explicit rule '{}' ({} -> {})",
                rule.id, rule.source, rule.replacement
            ),
            frequency: 0,
        };

        CorrectionDecision::auto_correct(
            raw_token,
            full_replacement,
            1.0,
            source,
            Some(rule.id.clone()),
            format!("Applied explicit rule '{}'.", rule.id),
            vec![cand],
        )
    }

    /// Runs conflict detection across all active rules (app + user + built-in).
    pub fn check_conflicts(&self) -> ConflictReport {
        let mut all_rules = Vec::with_capacity(
            self.dictionary.app_rules.len()
                + self.dictionary.user_rules.len()
                + self.dictionary.built_in_rules.len(),
        );
        all_rules.extend(self.dictionary.app_rules.iter().cloned());
        all_rules.extend(self.dictionary.user_rules.iter().cloned());
        all_rules.extend(self.dictionary.built_in_rules.iter().cloned());
        detect_conflicts(&all_rules, Some(&self.dictionary.built_in_vocab))
    }

    /// Evaluates an entire multi-word text snippet for the **Correction Laboratory**
    /// (GUI and CLI), returning span-annotated decisions and the resulting corrected text.
    pub fn analyze_text(&self, text: &str, app_exe: Option<&str>) -> LabAnalysis {
        let mut corrected = String::with_capacity(text.len());
        let mut spans = Vec::new();
        let mut at_sentence_start = true;
        let mut prev_word: Option<String> = None;

        let mut idx = 0;
        let bytes = text.as_bytes();
        while idx < bytes.len() {
            // Copy whitespace verbatim (optionally collapsing double spaces if enabled)
            let ws_start = idx;
            while idx < bytes.len() {
                let ch = text[idx..].chars().next().unwrap_or(' ');
                if ch.is_whitespace() {
                    idx += ch.len_utf8();
                } else {
                    break;
                }
            }
            if idx > ws_start {
                let ws = &text[ws_start..idx];
                if self.policy.improvements.double_spaces && ws == "  " {
                    corrected.push(' ');
                } else {
                    corrected.push_str(ws);
                }
                if ws.contains('\n') {
                    at_sentence_start = true;
                }
                continue;
            }

            // Read non-whitespace token
            let tok_start = idx;
            while idx < bytes.len() {
                let ch = text[idx..].chars().next().unwrap_or(' ');
                if ch.is_whitespace() {
                    break;
                }
                idx += ch.len_utf8();
            }
            let raw_tok = &text[tok_start..idx];
            let delimiter = text[idx..].chars().next();

            let ctx = WordContext {
                at_sentence_start,
                previous_word: prev_word.clone(),
                app_exe: app_exe.map(|s| s.to_string()),
                delimiter,
            };

            let decision = self.evaluate_word(raw_tok, &ctx);
            let emitted = match decision.kind {
                crate::types::DecisionKind::AutoCorrect => {
                    decision.replacement.as_deref().unwrap_or(raw_tok)
                }
                _ => raw_tok,
            };
            corrected.push_str(emitted);

            at_sentence_start =
                emitted.ends_with('.') || emitted.ends_with('!') || emitted.ends_with('?');
            prev_word = Some(emitted.to_string());

            spans.push(LabTokenSpan {
                byte_start: tok_start,
                byte_end: idx,
                decision,
            });
        }

        LabAnalysis {
            original_text: text.to_string(),
            corrected_text: corrected,
            token_decisions: spans,
        }
    }
}

fn is_community_category(category: Option<&str>) -> bool {
    matches!(
        category,
        Some("community_misspelling") | Some("community_uncertain")
    )
}

/// True when `full` is `short` with only vowels (a, e, i, o, u) added: `upr` -> `upar`.
/// Bigram context: candidates looked at, the lead the pick needs over the runner-up, and the
/// count an unlisted pair is taken to have (the 120k-pair list ends near 220,000 after scaling).
const CONTEXT_CANDIDATES: usize = 6;
const CONTEXT_LEAD: u64 = 10;
const BIGRAM_LIST_FLOOR: u32 = 220_000;
/// A real word is replaced only when the slip-free pair is this many times the list's cut-off.
const REAL_WORD_LEAD: u64 = 50;
const REAL_WORD_SCORE: f32 = 0.86;
/// Short-word slips: target must be among the commonest English words (two letters typed:
/// `of`, `to`, `in` level; three: `was`, `how`, `the` level), and lead every other such target.
const SHORT_SLIP_MIN_2: u32 = 100_000_000;
const SHORT_SLIP_MIN_3: u32 = 30_000_000;
const SHORT_SLIP_LEAD: u64 = 10;
const SHORT_SLIP_SCORE: f32 = 0.86;

/// When a spelling from the English-collision list may become an English word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CollisionOverride {
    Never,
    SwapOnly,
    Slip,
}

fn is_stretched_short_word(lower: &str) -> bool {
    let chars: Vec<char> = lower.chars().collect();
    let mut stretched = false;
    let mut collapsed = 0usize;
    let mut i = 0;
    while i < chars.len() {
        let mut j = i;
        while j < chars.len() && chars[j] == chars[i] {
            j += 1;
        }
        stretched |= j - i >= 3;
        collapsed += 1;
        i = j;
    }
    stretched && collapsed <= 3
}

fn is_vowel_expansion(short: &str, full: &str) -> bool {
    let mut s = short.chars().peekable();
    for c in full.chars() {
        if s.peek() == Some(&c) {
            s.next();
        } else if !matches!(c, 'a' | 'e' | 'i' | 'o' | 'u') {
            return false;
        }
    }
    s.peek().is_none()
}

/// Typing slips (as labelled by the fuzzy matcher) that people really make: neighbouring
/// letters swapped, a neighbouring key hit, or a letter left out. Counting left-out letters as
/// rivals keeps word forms apart (`capturs`: capture or captures).
/// About the 2,000th most common English word, on the packs' frequency scale (`girl` 11.6M,
/// `then` 46M pass; `beta` 3.8M, `dent` 0.4M do not).
const COMMON_ENGLISH: u32 = 6_000_000;
/// Least English frequency for a case-only fix of a 4+ letter word (pack scale: above the tech
/// terms' 37,500, below every everyday word).
const DOUBLE_CAP_MIN_ENGLISH: u32 = 50_000;

/// A romanised spelling the corpus saw at most this often is treated as likely typing noise.
const NOISE_FREQUENCY: u32 = 20;

/// Least frequency of each half of a split joined word (pack scale; Hinglish `hansi` 95k and
/// `chalao` 150k pass).
const JOINED_PART_MIN: u32 = 50_000;
/// Least frequency of an English half (`browse` 16.8M, `yet` 15.3M pass; stems such as `mar`,
/// `vas`, `rec` and rare words such as `insula` do not).
const JOINED_ENGLISH_MIN: u32 = 1_000_000;
/// Short words that also start longer words (`inbalance`, `forhead`, `asign`, `myraid`,
/// `nowere`): with an English content word after them the token is far more often a misspelt
/// single word than two words.
const JOINED_PREFIX_LIKE_EXTRA: &[&str] = &[
    "auto", "back", "self", "multi", "semi", "non", "anti", "micro", "macro", "super", "hyper",
    "post", "mid", "down", "cross", "counter", "co", "de", "ex", "head", "hand", "home", "work",
    "life", "under", "up",
];
const JOINED_PREFIX_LIKE: &[&str] = &[
    "in", "for", "by", "as", "my", "no", "is", "be", "can", "un", "re", "an", "at", "on", "to",
    "up", "out", "over", "under", "inter", "new", "trans", "con", "pro", "pre", "dis", "mis",
    "sub", "fore", "with", "per", "par",
];
/// Short words that also end longer words (`rentor`, `minian`, `presidental`, `represention`,
/// `believeable`): after an English content word they are a misspelt ending, not a word.
const JOINED_SUFFIX_LIKE: &[&str] = &[
    "or", "an", "al", "our", "ion", "ions", "ate", "ated", "ant", "able", "ably", "ability",
    "ible", "full", "fully", "ring", "rings", "less", "ness", "ship", "ment", "ties", "ended",
    "ending", "ends", "ing", "at", "as", "us", "is", "it", "ward", "wards", "ally", "ive", "rated",
    "rates", "rating", "arise", "arising", "ism", "ist", "ists", "ity", "her", "hers", "age",
    "ages", "ice", "led", "ling", "son", "sons", "one", "ones", "end", "men", "man", "time",
    "times", "here", "hood", "hip",
];
/// A word this frequent is a function word (`the`, `of`, `on`, `my`, Hinglish `ke`, `se`).
/// A short joined token is split only when one half is such a word, so names and brands made
/// of two content words (`hotmail`) stay whole.
const JOINED_FUNCTION_WORD: u32 = 100_000_000;
/// From this many letters, two everyday content words may be split too (`justbrowse`).
const JOINED_LONG_TOKEN: usize = 10;
/// Least frequency of each half of a long split without a function word.
const JOINED_CONTENT_MIN: u32 = 1_000_000;
/// The best split (and the split against a one-word fix) must win by this factor.
const JOINED_MARGIN: u32 = 4;
/// Below the Conservative level and careful mode (0.92), so neither splits words.
const JOINED_SCORE: f32 = 0.88;

impl CorrectionEngine {
    /// How common `part` is as a word of its own (0 when it is no everyday word).
    fn joined_part_frequency(&self, part: &str) -> u32 {
        // One letter is too often a prefix or a stray key (`aclaim`, `ilogical`, `similari`).
        if part.chars().count() < 2 {
            return 0;
        }
        let Some(packs) = self.external_packs.as_ref() else {
            return 0;
        };
        if let Some(f) = packs.english_frequency(part) {
            // English halves must be everyday words, not stems (`mar`, `vas`, `rec`, `hor`).
            return if f >= JOINED_ENGLISH_MIN { f } else { 0 };
        }
        match packs.validity(part) {
            PackValidity::Weak {
                frequency,
                noisy: false,
                ..
            } => frequency,
            _ => 0,
        }
    }

    /// Step 7a: `withthe` -> `with the`. The token is unknown everywhere; it splits into two
    /// everyday words in exactly one clearly best way, and no one-word fix is anywhere near as
    /// common as the halves.
    #[allow(clippy::too_many_arguments)]
    fn joined_words_fix(
        &self,
        raw_token: &str,
        token: &str,
        lower: &str,
        lead: &str,
        trail: &str,
        best_fuzzy: Option<&Candidate>,
        hinglish_context: bool,
    ) -> Option<CorrectionDecision> {
        if JOINED_SCORE < self.policy.high_confidence_threshold {
            return None;
        }
        let chars: Vec<char> = lower.chars().collect();
        // Plain words only; the first letter may be a capital (sentence start).
        if chars.len() < 4
            || !chars.iter().all(|c| c.is_ascii_lowercase() || *c == '\'')
            || token.chars().skip(1).any(|c| c.is_uppercase())
            || chars[0] == '\''
        {
            return None;
        }
        let mut best: Option<(usize, u32)> = None;
        let mut runner_up = 0u32;
        for i in 1..chars.len() {
            let left: String = chars[..i].iter().collect();
            let right: String = chars[i..].iter().collect();
            if left.contains('\'') || right.starts_with('\'') {
                continue;
            }
            let (fl, fr) = (
                self.joined_part_frequency(&left),
                self.joined_part_frequency(&right),
            );
            let weakest = fl.min(fr);
            if weakest < JOINED_PART_MIN {
                continue;
            }
            let english = |w: &str| {
                self.external_packs
                    .as_ref()
                    .and_then(|p| p.english_frequency(w))
                    .is_some()
            };
            if (JOINED_PREFIX_LIKE.contains(&left.as_str())
                || JOINED_PREFIX_LIKE_EXTRA.contains(&left.as_str()))
                && fr < JOINED_FUNCTION_WORD
                && english(&right)
            {
                continue;
            }
            if JOINED_SUFFIX_LIKE.contains(&right.as_str())
                && fr < JOINED_FUNCTION_WORD
                && (fl < JOINED_FUNCTION_WORD || right.chars().count() <= 3)
                && english(&left)
            {
                continue;
            }

            // After a Hindi word an English content half is unlikely (`abhi dowar` is a slip
            // of `diwar`, not `do war`); only Hindi words and the commonest English ones.
            if hinglish_context
                && ((english(&left) && fl < JOINED_FUNCTION_WORD)
                    || (english(&right) && fr < JOINED_FUNCTION_WORD))
            {
                continue;
            }
            let has_function_word = fl.max(fr) >= JOINED_FUNCTION_WORD;
            let long_content = chars.len() >= JOINED_LONG_TOKEN && weakest >= JOINED_CONTENT_MIN;
            if !has_function_word && !long_content {
                continue;
            }
            match best {
                Some((_, b)) if b >= weakest => runner_up = runner_up.max(weakest),
                Some((_, b)) => {
                    runner_up = runner_up.max(b);
                    best = Some((i, weakest));
                }
                None => best = Some((i, weakest)),
            }
        }
        let (at, weakest) = best?;
        // `nothe`: `not he` and `no the` are both plausible, so neither is applied.
        if runner_up.saturating_mul(JOINED_MARGIN) > weakest {
            return None;
        }
        // A one-word fix about as common as the halves is the likelier reading (`toof` stays
        // with the fuzzy matcher when it finds a common word).
        let token_chars: Vec<char> = token.chars().collect();
        let left: String = token_chars[..at].iter().collect();
        let right: String = token_chars[at..].iter().collect();
        if let Some(c) = best_fuzzy.filter(|c| {
            // Only a one-word fix the matcher is sure of competes; a half of the split
            // itself (`basedon` -> based) is no rival.
            c.score >= self.policy.high_confidence_threshold
                && !c.replacement.eq_ignore_ascii_case(&left)
                && !c.replacement.eq_ignore_ascii_case(&right)
        }) {
            // A sure typing slip of one word (`menat` -> meant, `expectand` -> expectant), or
            // a sure one-letter fix to a word in everyday use (`todar` -> toda, `laein` -> lain,
            // not `to dar`, `lae in`), beats a split; any other sure fix only when it is about as
            // common as the halves.
            if is_typing_slip(c) || (c.edit_distance == 1 && c.frequency >= JOINED_PART_MIN) {
                return None;
            }
            let f = self.joined_part_frequency(&c.replacement);
            if f.saturating_mul(JOINED_MARGIN) > weakest {
                return None;
            }
        }
        let replacement = format!("{lead}{left} {right}{trail}");
        Some(CorrectionDecision::auto_correct(
            raw_token,
            replacement,
            JOINED_SCORE,
            // A dictionary guess, not a rule: careful mode (code editors) leaves it alone.
            MatchSource::FuzzyDictionary,
            Some("imp:joined_words".to_string()),
            format!(
                "'{}' is two everyday words typed without the space between them.",
                token
            ),
            Vec::new(),
        ))
    }

    fn capitalised_swap_of_common_word(&self, lower: &str) -> bool {
        if !self.policy.enable_fuzzy_matching || lower.chars().count() < 3 {
            return false;
        }
        let mut policy = self.policy.clone();
        policy.min_fuzzy_word_len = policy.min_fuzzy_word_len.min(3);
        let candidates = find_fuzzy_candidates_with_packs(
            lower,
            &self.dictionary.built_in_vocab,
            self.external_packs.as_deref(),
            &policy,
            10,
        );
        let Some(top) = candidates.first() else {
            return false;
        };
        // A swap of three letters or more (`Nwe`), or from four letters any one-key slip
        // (`Sudy`, `Titls`): names one slip from a very common word are rare.
        let slip = top
            .rationale
            .starts_with("adjacent character transposition")
            || (lower.chars().count() >= 4 && (is_typing_slip(top) || is_extra_key_slip(top)));
        top.edit_distance == 1
            && slip
            && self
                .external_packs
                .as_ref()
                .and_then(|p| p.english_frequency(&top.replacement))
                .is_some_and(|f| f >= COMMON_ENGLISH)
            && dominates_all(
                &candidates,
                self.policy.frequency_dominance_ratio,
                true,
                false,
            )
    }
}

/// The best candidate undoes a swap of two neighbouring letters, it already ranks first, and no
/// other swap at one edit is even a tenth as common.
/// `strict` (a romanised-Hindi target, where many variants sit one letter apart): the swap must
/// also be at least as common as every other one-edit rival.
fn swap_wins_close_call(candidates: &[Candidate], strict: bool) -> bool {
    let Some(top) = candidates.first() else {
        return false;
    };
    // Only for a common English word (`long`, `state`): a swap that lands on a rare word or a
    // name (`hamsa` -> hamas, `wilst` -> wilts) is as often a dropped letter of something else.
    if strict || top.frequency < COMMON_ENGLISH {
        return false;
    }
    let is_swap = |c: &Candidate| {
        c.edit_distance == 1 && c.rationale.starts_with("adjacent character transposition")
    };
    is_swap(top)
        && candidates[1..]
            .iter()
            .filter(|c| is_swap(c))
            .all(|c| top.frequency as f32 >= 10.0 * c.frequency.max(1) as f32)
        && candidates[1..]
            .iter()
            .filter(|c| c.edit_distance == 1)
            .all(|c| top.frequency >= c.frequency)
}

fn is_typing_slip(c: &Candidate) -> bool {
    c.edit_distance == 1
        && (c.rationale.starts_with("adjacent character transposition")
            || c.rationale.starts_with("keyboard-adjacent substitution")
            || c.rationale.starts_with("missing doubled letter")
            || c.rationale.starts_with("extra doubled letter")
            || c.rationale.starts_with("single character omission"))
}

/// `user's` -> `user`, `creators'` -> `creators` (straight or curly apostrophe).
fn possessive_stem(lower: &str) -> Option<&str> {
    for suffix in ["'s", "\u{2019}s"] {
        if let Some(stem) = lower.strip_suffix(suffix) {
            return (!stem.is_empty()).then_some(stem);
        }
    }
    for mark in ['\'', '\u{2019}'] {
        if let Some(stem) = lower.strip_suffix(mark) {
            return (stem.len() > 1 && stem.ends_with('s')).then_some(stem);
        }
    }
    None
}

/// A key next to the right one pressed as well (`viewq`, `thbe`, `foer`). Counted as a typing
/// slip only among English words: in romanised Hindi an extra letter is as often part of the
/// spelling (`bheta`, `rahnge` are Hindi, not `beta`, `range`).
fn is_extra_key_slip(c: &Candidate) -> bool {
    c.edit_distance == 1 && c.rationale.starts_with("extra neighbouring key")
}

/// The best candidate must be `ratio` times more common than EVERY other candidate with as few
/// edits, or be the only typing slip among comparably common ones (`fxo` -> `fox`, not `foo`).
/// `strict`: every rival must be clearly rarer, with no allowance for rivals that are no slip.
/// An unknown word that starts with two capitals (`DPhil`, `MRes`) is usually an abbreviation
/// written that way on purpose. A dictionary guess may keep both letters (`THsi` -> `This`) but
/// never drop or change one of them (`DPhil` -> `Dhil`).
fn keep_double_capital_abbreviation(decision: CorrectionDecision) -> CorrectionDecision {
    if decision.kind != crate::types::DecisionKind::AutoCorrect
        || decision.source != Some(MatchSource::FuzzyDictionary)
    {
        return decision;
    }
    let (_, token, _) = strip_outer_punctuation(&decision.original);
    if crate::case_preserve::detect_case_pattern(token) != crate::types::CasePattern::DoubleCap {
        return decision;
    }
    let head: String = token.chars().take(2).flat_map(char::to_lowercase).collect();
    // The same capital twice (`HHave`, `SSochti`) is a key bounce, not an abbreviation.
    if head.chars().next() == head.chars().nth(1) {
        return decision;
    }
    let keeps_head = decision.replacement.as_deref().is_some_and(|r| {
        let (_, r, _) = strip_outer_punctuation(r);
        r.to_lowercase().starts_with(&head)
    });
    if keeps_head {
        return decision;
    }
    CorrectionDecision::no_change(
        &decision.original,
        IgnoreReason::ProtectedAcronym,
        format!(
            "'{}' starts with two capitals and looks like an abbreviation; left as typed.",
            token
        ),
    )
}

fn dominates_all(candidates: &[Candidate], ratio: f32, strict: bool, extra_key: bool) -> bool {
    let Some(top) = candidates.first() else {
        return false;
    };
    let mut rivals = candidates[1..]
        .iter()
        .filter(|c| c.edit_distance <= top.edit_distance);
    let beats = |c: &Candidate| top.frequency as f32 >= ratio * c.frequency.max(1) as f32;
    if rivals.clone().all(beats) {
        return true;
    }
    // Otherwise the best candidate must be a typing slip (swapped letters, a neighbouring key,
    // a missing or a missing doubled letter), and:
    // - every rival that is ALSO a slip must be clearly rarer: 10x (`trian`: train 15x trina;
    //   `yarr`: yard and yarn are too close to call);
    // - a rival that is no slip at all (an arbitrary letter changed, a letter added) may be up
    //   to 4x as common (`fevr`: fever, not fear; `acros`: across, not acres; `diwra`: diwar,
    //   not diwya), unless there are many of them: a word with neighbours all around (`pook`:
    //   look, book, took, cook, hook) stays a guess, so then they must be 10x rarer too.
    const SLIP_RIVAL_LEAD: f32 = 10.0;
    const NON_SLIP_RIVAL_ALLOWANCE: f32 = 4.0;
    const MAX_TOLERATED_NON_SLIP_RIVALS: usize = 3;
    // Romanised Hindi has many valid spellings one extra letter apart (`aare` / `aarre`), so an
    // extra letter only counts as a slip for English targets.
    let is_typing_slip = |c: &Candidate| {
        (is_typing_slip(c) || (extra_key && !strict && is_extra_key_slip(c)))
            && !(strict
                && (c.rationale.starts_with("extra doubled letter")
                    || c.rationale.starts_with("extra neighbouring key")))
    };
    if !is_typing_slip(top) {
        return false;
    }
    let top_is_swap = top
        .rationale
        .starts_with("adjacent character transposition");
    let lead = |c: &Candidate, k: f32| top.frequency as f32 >= k * c.frequency.max(1) as f32;
    let non_slip = rivals.clone().filter(|c| !is_typing_slip(c)).count();
    // Fast typists most often get the ORDER of letters wrong (the owner's own habit: `cancle`
    // is cancel, not candle), so for an English target a swap only has to be the more common
    // against a rival that needs some other slip.
    rivals.clone().filter(|c| is_typing_slip(c)).all(|c| {
        let rival_is_swap = c.rationale.starts_with("adjacent character transposition");
        lead(
            c,
            match (strict, top_is_swap, rival_is_swap) {
                (false, true, false) => 1.0,
                (false, true, true) => SLIP_RIVAL_LEAD,
                _ => ratio,
            },
        )
    }) && rivals.all(|c| {
        is_typing_slip(c)
            || if !strict && non_slip <= MAX_TOLERATED_NON_SLIP_RIVALS {
                NON_SLIP_RIVAL_ALLOWANCE * top.frequency as f32 >= c.frequency.max(1) as f32
            } else if strict && top_is_swap {
                // A letter swap is the most telling slip: against a single rival that is no slip
                // it only has to be the more common (`diwra`: diwar, not diwya), against several a
                // 3x lead (`fxo`: fox, not foo, fro or flo).
                lead(c, if non_slip <= 1 { 1.0 } else { 3.0 })
            } else {
                lead(c, SLIP_RIVAL_LEAD)
            }
    })
}
