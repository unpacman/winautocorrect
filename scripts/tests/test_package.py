import shutil, sys, tempfile, unittest
from pathlib import Path
ROOT = Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
import package_release as pr


class PackageGates(unittest.TestCase):
    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.exe = self.d / "AutoCorrect.exe"
        self.exe.write_bytes(b"MZ")

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def run_pkg(self, optional_dir):
        return pr.main(["--exe", str(self.exe), "--version", "t", "--out", str(self.d / "out"), "--optional-dir", str(optional_dir)])

    def test_clean_package_has_core_packs_checksums_and_no_secrets(self):
        self.assertEqual(self.run_pkg(self.d / "none"), 0)
        folder = self.d / "out" / "WinAutoCorrect-t-portable"
        for rel in ["AutoCorrect.exe", "START_HERE.txt", "SHA256SUMS.txt", "Dictionaries/Languages/en-US.acpack",
                    "Dictionaries/Languages/hi-Latn.acpack", "Dictionaries/Languages/en-US-rules.acpack",
                    "Dictionaries/Languages/en-US-tech.acpack", "Dictionaries/Languages/en-US-med.acpack",
                    "LICENSES/data/SCOWL_Copyright.txt", "LICENSES/data/MEDICAL_SOURCES.md", "docs/UserGuide.md"]:
            self.assertTrue((folder / rel).is_file(), rel)
        self.assertFalse(list(folder.rglob("update_private*")))
        self.assertFalse((folder / "docs" / "agent_prompts").exists(), "internal agent prompts are not shipped")
        sums = (folder / "SHA256SUMS.txt").read_text()
        self.assertIn("Dictionaries/Languages/en-US.acpack", sums)

    def test_optional_pack_may_not_impersonate_a_core_pack(self):
        opt = self.d / "opt"
        opt.mkdir()
        shutil.copy(ROOT / "Dictionaries/Languages/hi-Latn.acpack", opt / "hi-Latn.acpack")
        with self.assertRaises(SystemExit):
            self.run_pkg(opt)

    def test_optional_pack_must_be_named_after_its_language_code(self):
        opt = self.d / "opt"
        opt.mkdir()
        shutil.copy(ROOT / "Dictionaries/Languages/hi-Latn.acpack", opt / "something-else.acpack")
        with self.assertRaises(SystemExit):
            self.run_pkg(opt)

    def test_missing_exe_is_refused(self):
        self.exe.unlink()
        with self.assertRaises(SystemExit):
            self.run_pkg(self.d / "none")


if __name__ == "__main__":
    unittest.main()
