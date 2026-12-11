//! typing-sim: a TEST-ONLY tool for WinAutoCorrect. It types random, messy English + Hinglish
//! text into whatever text box has focus, like a person would, and then saves:
//!   run_<time>_<seed>_intended.txt  exactly what it meant to type (mistakes included)
//!   run_<time>_<seed>_actual.txt    what the text box really holds afterwards
//!   run_<time>_<seed>_details.json  every word: meant spelling, typed spelling, mistake kind
//!   run_<time>_<seed>_score.txt     word-by-word verdict (fixed / missed / wrong / false change)
//! This tool lives on its own branch and is never merged into WinAutoCorrect's main branch.

mod gen;
mod rng;
mod score;
#[cfg(windows)]
mod win;

use gen::{Settings, WordRec};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct TargetInfo {
    pub process: String,
    pub title: String,
    pub window_class: String,
    pub focus_class: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Details {
    pub tool: String,
    pub version: String,
    pub run_id: String,
    pub seed: u64,
    pub started_local: String,
    pub minutes_requested: f64,
    pub wpm: f64,
    pub english_share: f64,
    pub typo_rate: f64,
    pub self_fix_rate: f64,
    pub no_enter: bool,
    /// "test" = keys carry the test-mode marker that AutoCorrect-TestMode.exe treats as typing;
    /// "none" = plain injected keys (the normal WinAutoCorrect ignores these by design).
    pub tag: String,
    pub target: TargetInfo,
    pub typing_ms: u64,
    pub stop_reason: String,
    pub keys_planned: usize,
    pub keys_sent: usize,
    /// Characters the keyboard layout has no key for (sent as raw Unicode instead).
    pub unicode_fallback_keys: usize,
    pub capture_method: String,
    pub capture_note: String,
    pub text_already_in_box_chars: usize,
    pub words: Vec<WordRec>,
}

#[derive(Clone, Debug)]
pub struct Opts {
    pub settings: Settings,
    pub countdown: u64,
    pub tag: String,
    pub capture: String,
    pub out: Option<PathBuf>,
    pub dry_run: bool,
    pub interactive: bool,
}

fn usage() -> &'static str {
    "typing-sim (TEST TOOL for WinAutoCorrect)

Double-click it for a simple menu, or use:
  typing-sim [options]          run one typing test
  typing-sim score [FILES...]   score results (no files = every run in this folder)

Options:
  --minutes N      how long to type (default 1; e.g. 0.5, 5, 15)
  --countdown S    seconds to click into the target box first (default 10)
  --seed N         repeat an earlier run exactly (the seed is in the file names)
  --wpm N          typing speed in words per minute (default: random 30-65 per run)
  --english P      share of sentences that start in English, 0-1 (default 0.5)
  --typos P        share of words typed with a mistake, 0-1 (default 0.2)
  --no-enter       never press Enter (for chat boxes where Enter sends)
  --tag test|none  test (default): keys carry the marker AutoCorrect-TestMode.exe accepts;
                   none: plain injected keys, which the normal WinAutoCorrect ignores
  --capture auto|text|uia|clipboard|none   how to read the box afterwards (default auto)
  --out DIR        where to save files (default: the folder typing-sim.exe is in)
  --dry-run        only make the text files, type nothing
  --yes            no questions, no 'press Enter to close'
Stop at any time: press Esc, or click into another window."
}

fn parse(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        settings: Settings {
            seed: random_seed(),
            ..Settings::default()
        },
        countdown: 10,
        tag: "test".into(),
        capture: "auto".into(),
        out: None,
        dry_run: false,
        interactive: false,
    };
    let mut i = 0;
    let num = |i: usize| -> Result<f64, String> {
        args.get(i + 1)
            .ok_or(format!("{} needs a value", args[i]))?
            .parse::<f64>()
            .map_err(|_| format!("{} needs a number", args[i]))
    };
    while i < args.len() {
        match args[i].as_str() {
            "--minutes" => {
                o.settings.minutes = num(i)?;
                i += 1;
            }
            "--countdown" => {
                o.countdown = num(i)? as u64;
                i += 1;
            }
            "--seed" => {
                o.settings.seed = num(i)? as u64;
                i += 1;
            }
            "--wpm" => {
                o.settings.wpm = Some(num(i)?);
                i += 1;
            }
            "--english" => {
                o.settings.english_share = num(i)?.clamp(0.0, 1.0);
                i += 1;
            }
            "--typos" => {
                o.settings.typo_rate = num(i)?.clamp(0.0, 1.0);
                i += 1;
            }
            "--no-enter" => o.settings.no_enter = true,
            "--tag" => {
                o.tag = args.get(i + 1).cloned().unwrap_or_default();
                i += 1;
                if o.tag != "test" && o.tag != "none" {
                    return Err("--tag must be test or none".into());
                }
            }
            "--capture" => {
                o.capture = args.get(i + 1).cloned().unwrap_or_default();
                i += 1;
                if !["auto", "text", "uia", "clipboard", "none"].contains(&o.capture.as_str()) {
                    return Err("--capture must be auto, text, uia, clipboard or none".into());
                }
            }
            "--out" => {
                o.out = args.get(i + 1).map(PathBuf::from);
                i += 1;
            }
            "--dry-run" => o.dry_run = true,
            "--yes" => {}
            other => return Err(format!("unknown option {other}")),
        }
        i += 1;
    }
    if !(o.settings.minutes > 0.0 && o.settings.minutes <= 240.0) {
        return Err("--minutes must be between 0 and 240".into());
    }
    Ok(o)
}

fn random_seed() -> u64 {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1);
    let x = t ^ (u64::from(std::process::id()) << 32) ^ (&t as *const u64 as u64);
    let mut r = rng::Rng::new(x);
    // Short enough to read out loud, big enough never to repeat by chance in practice.
    r.next_u64() % 1_000_000_000
}

fn out_dir(o: &Opts) -> PathBuf {
    if let Some(d) = &o.out {
        return d.clone();
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn local_stamp() -> String {
    #[cfg(windows)]
    {
        win::local_stamp()
    }
    #[cfg(not(windows))]
    {
        let s = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        format!("utc{s}")
    }
}

fn crlf(s: &str) -> String {
    s.replace('\n', "\r\n")
}

fn write_file(p: &Path, s: &str) -> std::io::Result<()> {
    std::fs::write(p, s.as_bytes())
}

fn ask(prompt: &str, default: &str) -> String {
    print!("{prompt} [{default}]: ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    let t = line.trim();
    if t.is_empty() {
        default.to_string()
    } else {
        t.to_string()
    }
}

fn pause_before_close() {
    print!("\nPress Enter to close this window.");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = real_main(args);
    std::process::exit(code);
}

fn real_main(args: Vec<String>) -> i32 {
    if args
        .iter()
        .any(|a| a == "--help" || a == "-h" || a == "help" || a == "/?")
    {
        println!("{}", usage());
        return 0;
    }
    if args.first().map(String::as_str) == Some("score") {
        let mut out = None;
        let mut files = Vec::new();
        let mut i = 1;
        while i < args.len() {
            if args[i] == "--out" {
                out = args.get(i + 1).map(PathBuf::from);
                i += 2;
                continue;
            }
            files.push(PathBuf::from(&args[i]));
            i += 1;
        }
        let dir = out.unwrap_or_else(|| {
            out_dir(&Opts {
                out: None,
                ..parse(&[]).unwrap()
            })
        });
        return score_cmd(&dir, &files);
    }
    let interactive = args.is_empty();
    let mut o = match parse(&args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}\n\n{}", usage());
            return 2;
        }
    };
    o.interactive = interactive;
    if interactive {
        println!("WinAutoCorrect typing tester {VERSION}  (a test tool)");
        println!("-----------------------------------------------------");
        println!("  1  Run a typing test");
        println!("  2  Score all results in this folder");
        println!("  3  Quit");
        match ask("Choose 1, 2 or 3", "1").as_str() {
            "2" => {
                let c = score_cmd(&out_dir(&o), &[]);
                pause_before_close();
                return c;
            }
            "1" => {}
            _ => return 0,
        }
        loop {
            let m = ask(
                "How many minutes should it type? (for example 1, 5 or 15)",
                "1",
            );
            match m.parse::<f64>() {
                Ok(v) if v > 0.0 && v <= 240.0 => {
                    o.settings.minutes = v;
                    break;
                }
                _ => println!("Please type a number like 1, 5 or 15."),
            }
        }
        if ask(
            "Will it type into a chat box where Enter SENDS the message? (y/n)",
            "n",
        )
        .to_ascii_lowercase()
        .starts_with('y')
        {
            o.settings.no_enter = true;
        }
    }
    let code = run(&o);
    if interactive {
        pause_before_close();
    }
    code
}

fn run(o: &Opts) -> i32 {
    let dir = out_dir(o);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("Cannot use folder {}: {e}", dir.display());
        return 1;
    }
    let stamp = local_stamp();
    let seed = o.settings.seed;
    let run_id = format!("run_{stamp}_{seed}");
    let plan = gen::plan(&o.settings);
    let mut details = Details {
        tool: "typing-sim".into(),
        version: VERSION.into(),
        run_id: run_id.clone(),
        seed,
        started_local: stamp.clone(),
        minutes_requested: o.settings.minutes,
        wpm: (plan.wpm * 10.0).round() / 10.0,
        english_share: o.settings.english_share,
        typo_rate: o.settings.typo_rate,
        self_fix_rate: o.settings.self_fix_rate,
        no_enter: o.settings.no_enter,
        tag: o.tag.clone(),
        target: TargetInfo::default(),
        typing_ms: 0,
        stop_reason: String::new(),
        keys_planned: plan.steps.len(),
        keys_sent: 0,
        unicode_fallback_keys: 0,
        capture_method: "none".into(),
        capture_note: String::new(),
        text_already_in_box_chars: 0,
        words: plan.words.clone(),
    };
    println!(
        "Run {run_id}: about {:.1} min, {} words, {:.0} words/min.",
        plan.planned_ms / 60000.0,
        plan.words.len(),
        plan.wpm
    );
    let (intended, actual): (String, Option<String>) = if o.dry_run {
        details.stop_reason = "dry_run".into();
        (plan.intended.clone(), None)
    } else {
        #[cfg(windows)]
        {
            match win::type_and_capture(o, &plan, &mut details) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("\nStopped: {e}");
                    return 1;
                }
            }
        }
        #[cfg(not(windows))]
        {
            eprintln!("Typing works only on Windows. Use --dry-run here.");
            return 1;
        }
    };
    // Only words that were fully typed count.
    let n = intended.chars().count();
    details.words.retain(|w| w.end <= n);
    let base = dir.join(&run_id);
    let p_int = PathBuf::from(format!("{}_intended.txt", base.display()));
    let p_act = PathBuf::from(format!("{}_actual.txt", base.display()));
    let p_json = PathBuf::from(format!("{}_details.json", base.display()));
    let p_score = PathBuf::from(format!("{}_score.txt", base.display()));
    let mut ok = write_file(&p_int, &crlf(&intended)).is_ok();
    if let Some(a) = &actual {
        ok &= write_file(&p_act, &crlf(&score::normalize_newlines(a))).is_ok();
    }
    ok &= write_file(
        &p_json,
        &serde_json::to_string_pretty(&details).unwrap_or_default(),
    )
    .is_ok();
    if !ok {
        eprintln!("Could not write the result files into {}", dir.display());
        return 1;
    }
    println!("\nSaved in {}:", dir.display());
    println!("  {}", p_int.file_name().unwrap().to_string_lossy());
    if actual.is_some() {
        println!("  {}", p_act.file_name().unwrap().to_string_lossy());
    }
    println!("  {}", p_json.file_name().unwrap().to_string_lossy());
    if let Some(a) = &actual {
        if a.trim().is_empty() && !intended.trim().is_empty() {
            println!(
                "\nWARNING: the text box could not be read ({}). The _actual file is empty,",
                details.capture_method
            );
            println!("so this run cannot be scored. Notepad or WordPad always work.");
            return 3;
        }
        let (res, sum) = score::score(&intended, a, &details.words);
        let title = format!(
            "Score for {run_id} (typed into {})",
            if details.target.process.is_empty() {
                "?"
            } else {
                &details.target.process
            }
        );
        let mut text = score::render(&title, &sum, Some(&res));
        text.push_str(&format!(
            "\nStopped because: {}. Text read back by: {}. {}\n",
            details.stop_reason, details.capture_method, details.capture_note
        ));
        let _ = write_file(&p_score, &crlf(&text));
        println!("  {}", p_score.file_name().unwrap().to_string_lossy());
        println!();
        println!("{}", text.lines().take(16).collect::<Vec<_>>().join("\n"));
    }
    0
}

fn score_cmd(dir: &Path, files: &[PathBuf]) -> i32 {
    let mut jsons: Vec<PathBuf> = Vec::new();
    if files.is_empty() {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with("run_") && name.ends_with("_details.json") {
                    jsons.push(e.path());
                }
            }
        }
    } else {
        for f in files {
            let s = f.to_string_lossy();
            let stem = s
                .trim_end_matches("_intended.txt")
                .trim_end_matches("_actual.txt")
                .trim_end_matches("_details.json")
                .trim_end_matches("_score.txt")
                .to_string();
            jsons.push(PathBuf::from(format!("{stem}_details.json")));
        }
    }
    jsons.sort();
    jsons.dedup();
    if jsons.is_empty() {
        println!("No runs found in {}.", dir.display());
        return 1;
    }
    let mut total = score::Summary::default();
    let mut lines = String::new();
    let mut scored = 0;
    for j in &jsons {
        let stem = j
            .to_string_lossy()
            .trim_end_matches("_details.json")
            .to_string();
        let (Ok(js), Ok(int)) = (
            std::fs::read_to_string(j),
            std::fs::read_to_string(format!("{stem}_intended.txt")),
        ) else {
            println!("skip {stem}: files missing");
            continue;
        };
        let Ok(act) = std::fs::read_to_string(format!("{stem}_actual.txt")) else {
            println!("skip {stem}: no _actual.txt");
            continue;
        };
        let Ok(d) = serde_json::from_str::<Details>(&js) else {
            println!("skip {stem}: details file unreadable");
            continue;
        };
        if act.trim().is_empty() {
            println!("skip {stem}: _actual.txt is empty");
            continue;
        }
        let (res, sum) = score::score(&int, &act, &d.words);
        let text = score::render(&format!("Score for {}", d.run_id), &sum, Some(&res));
        let _ = write_file(Path::new(&format!("{stem}_score.txt")), &crlf(&text));
        let o = &sum.overall;
        let get = |k: &str| o.counts.get(k).copied().unwrap_or(0);
        let fl = get("Fixed") + get("Missed") + get("WrongFix");
        let cl = get("Ok") + get("FalseChange");
        lines.push_str(&format!(
            "{:<34} {:>5.1} min {:>5} words  fixed {:>5}/{:<5} false changes {:>3}/{:<5} into {}\n",
            d.run_id,
            d.typing_ms as f64 / 60000.0,
            sum.words,
            get("Fixed"),
            fl,
            get("FalseChange"),
            cl,
            d.target.process
        ));
        total.merge(&sum);
        scored += 1;
    }
    let mut report = score::render(&format!("All runs together ({scored} runs)"), &total, None);
    report.push_str("\nRuns:\n");
    report.push_str(&lines);
    let p = dir.join("results_summary.txt");
    let _ = write_file(&p, &crlf(&report));
    println!("{report}");
    println!("Saved {} (and a _score.txt for each run).", p.display());
    0
}
