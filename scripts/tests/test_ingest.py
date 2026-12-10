import json, os, sys, tempfile, unittest
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import ingest_hinglish_corpora as ing


def pairs():
    return [
        ("नहीं", "nahi", "good_source", 0.9), ("नहीं", "nahin", "good_source", 0.5), ("नहीं", "nhi", "good_source", 0.2),
        ("क्या", "kya", "good_source", 1.0), ("क्या", "kyaa", "good_source", 0.3),
        ("रेयर", "rare", "good_source", 1.0),                    # too rare in the corpus
        ("शब्द", "shabd", "Dakshina Dataset", 1.0),              # always rejected
        ("शब्द", "shabd", "unaudited_source", 1.0),               # not allow-listed
        ("हैं", "hain!", "good_source", 1.0),                    # bad token (punctuation)
        ("हैं", "ह\u0948\u0902", "good_source", 1.0),            # Devanagari output must never pass
    ]


class T(unittest.TestCase):
    def test_gates_and_ranking(self):
        freq = {"नहीं": 1000, "क्या": 5000, "रेयर": 1, "शब्द": 99, "हैं": 400}
        rows, st = ing.build(pairs(), freq, ["good_source"], min_freq=3, top_k=10)
        names = [r[0] for r in rows]
        self.assertEqual(names, ["kya", "nahi"], "ranked by native frequency, rare word dropped")
        self.assertEqual(st["rejected_dakshina"], 1)
        self.assertEqual(st["rejected_source_not_allowed"], 1)
        self.assertEqual(st["rejected_non_latin_or_bad_token"], 2)
        variants = {r[0]: [v for v, _ in r[2].most_common()] for r in rows}
        self.assertEqual(variants["nahi"], ["nahin", "nhi"])

    def test_cli_refuses_without_allowlist_and_revisions_and_never_writes_devanagari(self):
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            (d / "ak.jsonl").write_text("\n".join(json.dumps({"native word": n, "english word": r, "source": s, "score": sc}) for n, r, s, sc in pairs()), encoding="utf-8")
            (d / "ic.txt").write_text("क्या नहीं क्या नहीं क्या क्या क्या नहीं\n" * 3, encoding="utf-8")
            out = d / "out.tsv"
            base = ["--aksharantar", str(d / "ak.jsonl"), "--indiccorp", str(d / "ic.txt"), "--out", str(out), "--min-freq", "1"]
            self.assertEqual(ing.main(base), 2, "no allow-list -> refuse")
            self.assertEqual(ing.main(base + ["--allow-source", "good_source"]), 2, "no revisions -> refuse")
            rc = ing.main(base + ["--allow-source", "good_source", "--aksharantar-revision", "abc", "--indiccorp-revision", "def"])
            self.assertEqual(rc, 0)
            text = out.read_text(encoding="utf-8")
            self.assertFalse(any("\u0900" <= ch <= "\u097F" for ch in text.split("\n", 2)[2]), "no Devanagari in data rows")
            self.assertIn("kya\t", text)
            self.assertIn("abc", text.split("\n")[1], "provenance recorded")


if __name__ == "__main__":
    unittest.main()


class WikiTests(unittest.TestCase):
    def test_gates(self):
        import ingest_wikipedia_misspellings as w
        vocab = {"receive", "the", "their", "form", "from"}
        rules, st = w.parse(["recieve->receive", "teh->the", "form->from", "thier->their, there", "abc->zzzz", "x y->z", "# c", "recieve->receive"], vocab)
        got = {r["source"]: r["replacement"] for r in rules}
        self.assertEqual(got, {"recieve": "receive", "teh": "the"})
        self.assertEqual((st["source_is_valid_word"], st["ambiguous"], st["target_not_valid"]), (1, 1, 1))
