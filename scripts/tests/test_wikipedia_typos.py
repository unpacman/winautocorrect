import sys, unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import wikipedia_typos as w  # noqa: E402

FIX = Path(__file__).resolve().parent / "fixtures" / "retf_sample_synthetic.txt"
VOCAB = w.Vocab({"abbreviation", "receive", "received", "receiving", "the", "colorful", "word", "separate", "desperate", "form", "from",
                 "a", "lot", "which", "bar", "foo", "ab", "of", "is", "good", "goodness", "kindness", "darkness", "happiness"})


def compile_text(text, auto_min_len=5):
    rules = w.parse_retf(text)
    return w.compile_retf(rules, VOCAB, auto_min_len)


class Enumerator(unittest.TestCase):
    def test_alternation_and_backreference(self):
        lead, trail, variants, ng = w.enumerate_find(r"\b(A|a)bbrevation\b")
        self.assertTrue(lead and trail and ng == 1)
        toks = w.parse_template("$1bbreviation", ng)
        got = sorted((m, w.apply_template(toks, c)) for m, c in variants)
        self.assertEqual(got, [("Abbrevation", "Abbreviation"), ("abbrevation", "abbreviation")])

    def test_optional_and_class(self):
        _, _, v, _ = w.enumerate_find(r"\bcolou?r[sz]?\b")
        self.assertEqual(sorted(m for m, _ in v), ["color", "colors", "colorz", "colour", "colours", "colourz"])

    def test_rejected_syntax(self):
        for pat in [r"\bwor+d\b", r"\b(a+)+b\b", r"\b.*x\b", r"(?<=a)b", r"(?=a)b", r"\bfoo\s+bar\b", r"a{2,5}", r"^foo", r"foo$", r"\w+ing", r"[^a]x", r"(?i)foo", "of the"]:
            with self.assertRaises(w.Unsupported, msg=pat):
                w.enumerate_find(pat)

    def test_variant_cap_blocks_explosions(self):
        with self.assertRaises(w.Unsupported):
            w.enumerate_find("[a-z][a-z][a-z]")  # 26^3 > cap

    def test_template_rules(self):
        with self.assertRaises(w.Unsupported):
            w.parse_template("$2x", 1)
        with self.assertRaises(w.Unsupported):
            w.parse_template("\\1", 1)
        with self.assertRaises(w.Unsupported):
            w.parse_template("a$", 0)

    def test_case_normalisation(self):
        self.assertEqual(w.norm_case("teh", "the"), ("teh", "the"))
        self.assertEqual(w.norm_case("Teh", "The"), ("teh", "the"))
        self.assertIsNone(w.norm_case("McDonlad", "McDonald"))
        self.assertIsNone(w.norm_case("i", "I"))


class Compile(unittest.TestCase):
    def setUp(self):
        self.pairs, self.skipped = compile_text(FIX.read_text(encoding="utf-8"))
        self.by_typo = {t: (c, tier) for t, c, tier, _ in self.pairs}
        self.reasons = {}
        for r, word, _ in self.skipped:
            self.reasons.setdefault(word, set()).add(r.split(":")[0])

    def test_whole_word_with_backreference_becomes_auto_pair(self):
        self.assertEqual(self.by_typo["abbrevation"], ("abbreviation", "community_misspelling"))

    def test_short_typo_is_uncertain_not_silent(self):
        self.assertEqual(self.by_typo["colorfull"], ("colorful", "community_misspelling"))
        # 'teh' is 3 letters (< 5) so it is aggressive-only
        self.assertEqual(self.by_typo["teh"], ("the", "community_uncertain"))

    def test_prefix_rule_is_expanded_over_real_vocabulary_only(self):
        self.assertEqual(self.by_typo["recieved"], ("received", "community_uncertain"))
        self.assertNotIn("recieveXYZ", self.by_typo)

    def test_rejections_have_reasons(self):
        self.assertIn("substring_rule_no_word_boundary", self.reasons["Substring"])
        self.assertIn("wiki_markup", self.reasons["Wiki"])
        self.assertIn("private_underscore_rule", self.reasons["_private"])
        self.assertIn("multiword_or_context_rule", self.reasons["Context"])
        self.assertIn("unsupported_syntax", self.reasons["Greedy"])
        self.assertIn("unsupported_syntax", self.reasons["Redos"])
        self.assertIn("multiword_or_context_rule", self.reasons["Multi"])
        self.assertIn("typo_is_valid_word", self.reasons["Valid"])

    def test_no_valid_word_is_ever_a_typo_source(self):
        for t, _, _, _ in self.pairs:
            self.assertNotIn(t, VOCAB.set)
        for _, c, _, _ in self.pairs:
            self.assertIn(c, VOCAB.set)

    def test_entities_and_comments(self):
        txt = '<!-- <Typo word="x" find="\\bzzz\\b" replace="the" /> -->\n<Typo word="e" find="\\bteh&lt;ref\\b" replace="the" />'
        pairs, skipped = compile_text(txt)
        self.assertEqual(pairs, [])  # commented rule ignored; entity-decoded '<' is wiki markup
        self.assertEqual([r for r, _, _ in skipped], ["wiki_markup"])

    def test_expansion_is_deterministic(self):
        a = compile_text(FIX.read_text(encoding="utf-8"))
        b = compile_text(FIX.read_text(encoding="utf-8"))
        self.assertEqual(a, b)


class Merge(unittest.TestCase):
    def test_conflicting_rules_drop_the_typo(self):
        pairs, _ = compile_text(FIX.read_text(encoding="utf-8"))
        best, skipped = w.merge(pairs, [], {})
        self.assertNotIn("seperate", best)
        self.assertTrue(any(r == "conflict_between_rules" for r, _, _ in skipped))

    def test_flat_list_confirms_and_upgrades_tier(self):
        pairs = [("teh", "the", "community_uncertain", "Short")]
        best, _ = w.merge(pairs, [{"source": "teh", "replacement": "the"}], {})
        self.assertEqual(best["teh"][1], "community_misspelling")

    def test_core_rules_win(self):
        best, skipped = w.merge([("teh", "the", "community_misspelling", "x")], [], {"teh": "the"})
        self.assertEqual(best, {})
        self.assertEqual(skipped[0][0], "already_in_core_rules")
        best, skipped = w.merge([("teh", "tea", "community_misspelling", "x")], [], {"teh": "the"})
        self.assertEqual(skipped[0][0], "conflicts_with_core_rule")


if __name__ == "__main__":
    unittest.main()
