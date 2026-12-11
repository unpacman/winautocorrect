"""Release-folder gates for the dual licence texts, NOTICE and the optional AutoHotkey files."""
import hashlib, shutil, sys, tempfile, unittest
from pathlib import Path
ROOT = Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
import package_release as pr

APACHE_2_0_SHA256 = "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30"  # apache.org/licenses/LICENSE-2.0.txt


class LicensingAndAhk(unittest.TestCase):
    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.exe = self.d / "AutoCorrect.exe"
        self.exe.write_bytes(b"MZ")

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def test_repository_licence_texts_are_complete(self):
        self.assertEqual(hashlib.sha256((ROOT / "LICENSE-APACHE").read_bytes()).hexdigest(), APACHE_2_0_SHA256,
                         "LICENSE-APACHE must be the unmodified Apache-2.0 text")
        mit = (ROOT / "LICENSE-MIT").read_text()
        self.assertIn("Permission is hereby granted, free of charge", mit)
        self.assertIn("The above copyright notice and this permission notice shall be included", mit)
        notice = (ROOT / "NOTICE").read_text()
        for must in ["MIT OR Apache-2.0", "Google Books Ngram", "SCOWL", "Dakshina", "Aksharantar", "CC BY-SA 4.0", "OFL"]:
            self.assertIn(must, notice)
        cargo = (ROOT / "Cargo.toml").read_text()
        self.assertIn('license = "MIT OR Apache-2.0"', cargo)

    def test_release_folder_ships_licences_notice_and_ahk_library(self):
        self.assertEqual(pr.main(["--exe", str(self.exe), "--version", "t", "--out", str(self.d / "out"),
                                  "--optional-dir", str(self.d / "none")]), 0)
        folder = self.d / "out" / "WinAutoCorrect-t-portable"
        for rel in ["LICENSE-MIT", "LICENSE-APACHE", "NOTICE", "LICENSES/THIRD_PARTY_NOTICES.md",
                    "integrations/ahk/WinAutoCorrect.ahk", "integrations/ahk/Examples.ahk",
                    "integrations/ahk/README.md", "docs/AUTOHOTKEY.md"]:
            self.assertTrue((folder / rel).is_file(), rel)
        # The CI self-test is not shipped.
        self.assertFalse(list(folder.rglob("ahk_selftest.ahk")))

    def test_ahk_library_has_no_risky_constructs(self):
        lib = (ROOT / "integrations" / "ahk" / "WinAutoCorrect.ahk").read_text(encoding="utf-8")
        self.assertIn("#Requires AutoHotkey v2.0", lib)
        self.assertIn("SPDX-License-Identifier: MIT OR Apache-2.0", lib)
        # No downloads, no registry writes, no hooks or key logging in the shipped library.
        for bad in ["Download(", "RegWrite", "InputHook", "SetWindowsHookEx", "ComObject(\"WinHttp", "Clipboard"]:
            self.assertNotIn(bad, lib, bad)


if __name__ == "__main__":
    unittest.main()
