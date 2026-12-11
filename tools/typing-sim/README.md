# typing-sim: random human-like typing tester for WinAutoCorrect

**Test tool only.** It lives on its own branch and is never merged into WinAutoCorrect's main
branch.

When you start it, it counts down so you can click into a text box, then types random, messy
English + Hinglish text into it like a person would: misspelled words (mostly swapped letters,
like `cancle`), wrong neighbouring keys, missing or doubled letters, unfinished words, made-up
words, Hinglish chat shorthand (`nhi`), missing apostrophes, missing spaces, odd punctuation,
line breaks and paragraphs. Speed varies per run (30-65 words a minute) with bursts, pauses
and overlapping key presses. Every run is new; the seed in the file names repeats a run exactly.

## Files it writes (next to `typing-sim.exe`)

| File | What it holds |
|---|---|
| `run_<date-time>_<seed>_intended.txt` | exactly what it meant to type, mistakes included |
| `run_<date-time>_<seed>_actual.txt` | what the text box really held afterwards |
| `run_<date-time>_<seed>_details.json` | every word: meant spelling, typed spelling, kind of mistake; settings, target window, how the box was read |
| `run_<date-time>_<seed>_score.txt` | word by word: fixed / missed / changed to a wrong word / correct word changed anyway |
| `results_summary.txt` | all runs in the folder added together (menu option 2, or `typing-sim score`) |

## Why there is a test-mode WinAutoCorrect

Typed-by-a-program keys are marked "injected" by Windows. The normal WinAutoCorrect ignores all
injected keys from other programs on purpose, so a tester like this cannot drive the normal build
(you can see that with `--tag none`: nothing gets corrected). `AutoCorrect-TestMode.exe` is the
same program built with the `test-mode` feature: it treats keys carrying this tester's marker as
real typing, still ignores every other program's injected keys, writes a small `ci_trace.log`
(names of outcomes only, never typed text) and never touches the "start with Windows" entry.

## Options

Run `typing-sim --help`. Main ones: `--minutes N`, `--countdown S`, `--seed N`, `--wpm N`,
`--english P`, `--typos P`, `--no-enter`, `--capture auto|text|uia|clipboard|none`, `--dry-run`.

## How the text box is read back

1. Standard edit boxes (Notepad, WordPad and most classic programs): asks the box for its text
   (`WM_GETTEXT`). No keys, no clipboard.
2. Otherwise UI Automation (works in many modern apps and browsers).
3. Last resort: Ctrl+A, Ctrl+C, then puts your clipboard back (text, files and pictures stored as
   data come back; a few rare clipboard formats held as Windows graphics handles do not).

## Safety

- Esc stops it at once. Clicking into another window also stops it at once.
- It refuses to type into command windows, File Explorer or the desktop.
- `--no-enter` (or answering "y" in the menu) never presses Enter, for chat boxes where Enter sends.
- It cannot type into a program running as administrator unless it is also run as administrator.

## Limits

- Use an empty box. If the box already holds text, that text is cut off the results only when
  the new text was added at its end.
- Only keys the keyboard layout has are typed as real keys; anything else is sent as raw
  Unicode, which WinAutoCorrect cannot see (counted in `unicode_fallback_keys`; 0 with the
  US/UK/India English layouts because the text is plain ASCII).
- Word scoring compares texts, so it cannot tell a correction made by WinAutoCorrect from one
  made by another tool (Windows' own autocorrect, an AutoHotkey script). Turn the others off for
  a clean measurement.
- The Hinglish text is less natural than the English (few Hinglish word-pair lists exist).
