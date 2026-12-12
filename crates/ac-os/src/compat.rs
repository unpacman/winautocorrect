//! Application compatibility profiles, password-field lock, and temporary app pause.
//!
//! Upholds Invariant 4 (privacy/security) and Invariant 5 (compatibility awareness):
//! - Password managers and secure/password fields are ALWAYS excluded (non-overridable).
//! - IDEs, code editors, terminals, and games (fullscreen, or a game-engine window) are disabled by default (user-overridable).
//! - Remote desktop / VM clients default to conservative/disabled.
//! - Elevated windows are skipped cleanly when running unelevated (never bypassing UAC).

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

use ac_storage::config::{AppCompatMode, CompatibilityConfig};

use crate::traits::ActiveWindowInfo;

/// Broad application category used for default compatibility policies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppCategory {
    PasswordManager,
    SecureInputControl,
    Terminal,
    CodeEditorOrIde,
    RemoteDesktopOrVm,
    FullscreenGame,
    ElevatedApp,
    StandardDesktop,
}

/// Evaluated compatibility verdict for the current foreground window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompatDecision {
    pub category: AppCategory,
    pub mode: AppCompatMode,
    pub paused_temporarily: bool,
    pub reason: String,
}

impl CompatDecision {
    pub fn allows_autocorrect(&self) -> bool {
        !self.paused_temporarily && self.mode != AppCompatMode::Disabled
    }
}

const PASSWORD_MANAGERS: &[&str] = &[
    "keepass.exe",
    "keepassxc.exe",
    "1password.exe",
    "bitwarden.exe",
    "lastpass.exe",
    "dashlane.exe",
    "enpass.exe",
    "roboform.exe",
    "nordpass.exe",
    "protonpass.exe",
];

const TERMINALS: &[&str] = &[
    "windowsterminal.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "conhost.exe",
    "wt.exe",
    "mintty.exe",
    "wezterm-gui.exe",
    "alacritty.exe",
    "kitty.exe",
    "putty.exe",
    "git-bash.exe",
];

/// Code editors and IDEs, Notepad++ included. Default: careful mode (`disable_in_ides` false),
/// i.e. explicit rules and only the most certain dictionary fixes; they used to be fully off,
/// which silently disabled autocorrect in Notepad++ for prose (owner's typing-test runs).
const CODE_EDITORS_IDES: &[&str] = &[
    "code.exe",
    "code - insiders.exe",
    "devenv.exe",
    "idea64.exe",
    "clion64.exe",
    "rustrover64.exe",
    "pycharm64.exe",
    "webstorm64.exe",
    "goland64.exe",
    "rider64.exe",
    "sublime_text.exe",
    "notepad++.exe",
    "zed.exe",
    "cursor.exe",
    "windsurf.exe",
    "neovide.exe",
    "vim.exe",
    "gvim.exe",
];

const REMOTE_DESKTOP_VMS: &[&str] = &[
    "mstsc.exe",
    "msrdc.exe",
    "vmware.exe",
    "vmware-vmx.exe",
    "virtualboxvm.exe",
    "vmconnect.exe",
    "anydesk.exe",
    "teamviewer.exe",
    "parsec.exe",
    "rustdesk.exe",
    "vncviewer.exe",
];

/// Thread-safe compatibility profile evaluator with temporary per-app pause set.
#[derive(Debug, Default)]
pub struct CompatManager {
    paused_exes: RwLock<HashSet<String>>,
}

impl CompatManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn toggle_pause_app(&self, process_name: &str) -> bool {
        let key = process_name.to_ascii_lowercase();
        let mut guard = self.paused_exes.write();
        if guard.contains(&key) {
            guard.remove(&key);
            false
        } else {
            guard.insert(key);
            true
        }
    }

    pub fn is_app_paused(&self, process_name: &str) -> bool {
        let key = process_name.to_ascii_lowercase();
        self.paused_exes.read().contains(&key)
    }

    pub fn clear_pauses(&self) {
        self.paused_exes.write().clear();
    }

    /// Evaluates whether autocorrection is permitted in `window` under `cfg`.
    pub fn evaluate(&self, window: &ActiveWindowInfo, cfg: &CompatibilityConfig) -> CompatDecision {
        let exe = window.process_name.to_ascii_lowercase();

        // 1. NON-OVERRIDABLE SAFETY LOCK: Secure/password input controls
        if window.is_password_field {
            return CompatDecision {
                category: AppCategory::SecureInputControl,
                mode: AppCompatMode::Disabled,
                paused_temporarily: false,
                reason: "Focused control is a password/secure input field (always excluded)."
                    .into(),
            };
        }

        // 2. NON-OVERRIDABLE SAFETY LOCK: Known password managers
        if PASSWORD_MANAGERS.contains(&exe.as_str()) {
            return CompatDecision {
                category: AppCategory::PasswordManager,
                mode: AppCompatMode::Disabled,
                paused_temporarily: false,
                reason: format!("'{}' is a password manager (always excluded).", exe),
            };
        }

        // 3. UAC boundary: elevated target windows cannot safely receive unelevated SendInput
        if window.is_elevated {
            return CompatDecision {
                category: AppCategory::ElevatedApp,
                mode: AppCompatMode::Disabled,
                paused_temporarily: false,
                reason: "Target window is elevated (UAC boundary respected).".into(),
            };
        }

        // 4. Temporary pause in current app
        if self.is_app_paused(&exe) {
            return CompatDecision {
                category: classify_category(
                    &exe,
                    window.is_fullscreen || is_game_engine_window(&window.window_class),
                ),
                mode: AppCompatMode::Disabled,
                paused_temporarily: true,
                reason: format!("Autocorrect is temporarily paused in '{}'.", exe),
            };
        }

        // 5. Explicit user exclusion list
        if cfg
            .excluded_exes
            .iter()
            .any(|e| e.eq_ignore_ascii_case(&exe))
        {
            return CompatDecision {
                category: classify_category(
                    &exe,
                    window.is_fullscreen || is_game_engine_window(&window.window_class),
                ),
                mode: AppCompatMode::Disabled,
                paused_temporarily: false,
                reason: format!("'{}' is in user exclusions.", exe),
            };
        }

        // 6. Explicit per-executable user override
        if let Some(&override_mode) = cfg.exe_overrides.get(&exe) {
            return CompatDecision {
                category: classify_category(
                    &exe,
                    window.is_fullscreen || is_game_engine_window(&window.window_class),
                ),
                mode: override_mode,
                paused_temporarily: false,
                reason: format!(
                    "Applied user per-app override ({:?}) for '{}'.",
                    override_mode, exe
                ),
            };
        }

        // 7. Category defaults
        let category = classify_category(
            &exe,
            window.is_fullscreen || is_game_engine_window(&window.window_class),
        );
        match category {
            AppCategory::Terminal => {
                let mode = if cfg.disable_in_terminals {
                    AppCompatMode::Disabled
                } else {
                    AppCompatMode::Conservative
                };
                CompatDecision {
                    category,
                    mode,
                    paused_temporarily: false,
                    reason: "Terminal default compatibility profile.".into(),
                }
            }
            AppCategory::CodeEditorOrIde => {
                let mode = if cfg.disable_in_ides {
                    AppCompatMode::Disabled
                } else {
                    AppCompatMode::Conservative
                };
                CompatDecision {
                    category,
                    mode,
                    paused_temporarily: false,
                    reason: "Code editor / IDE default compatibility profile.".into(),
                }
            }
            AppCategory::RemoteDesktopOrVm => CompatDecision {
                category,
                mode: cfg.rdp_vm_mode,
                paused_temporarily: false,
                reason: "Remote Desktop / VM compatibility profile.".into(),
            },
            AppCategory::FullscreenGame => {
                let mode = if cfg.disable_in_fullscreen_games {
                    AppCompatMode::Disabled
                } else {
                    AppCompatMode::Conservative
                };
                CompatDecision {
                    category,
                    mode,
                    paused_temporarily: false,
                    reason: "Fullscreen application / game compatibility profile.".into(),
                }
            }
            AppCategory::StandardDesktop
            | AppCategory::PasswordManager
            | AppCategory::SecureInputControl
            | AppCategory::ElevatedApp => CompatDecision {
                category: AppCategory::StandardDesktop,
                mode: AppCompatMode::Full,
                paused_temporarily: false,
                reason: "Standard desktop application (full autocorrection).".into(),
            },
        }
    }
}

/// Window classes of game engines. Games often run in a window, where WASD and other held
/// keys can spell out a "typo" (an AutoCorrect2 user's RimWorld camera jumped when holding
/// A+S fired a fix's Backspace). A game window counts as a game even when it is not fullscreen.
const GAME_ENGINE_WINDOW_CLASSES: &[&str] = &[
    "UnityWndClass",
    "UnrealWindow",
    "SDL_app",
    "GLFW30",
    "Valve001",
    "CryENGINE",
    "LWJGL",
    "GLUT",
];

fn is_game_engine_window(window_class: &str) -> bool {
    GAME_ENGINE_WINDOW_CLASSES
        .iter()
        .any(|c| c.eq_ignore_ascii_case(window_class))
}

fn classify_category(exe_lower: &str, is_fullscreen: bool) -> AppCategory {
    if TERMINALS.contains(&exe_lower) {
        AppCategory::Terminal
    } else if CODE_EDITORS_IDES.contains(&exe_lower) {
        AppCategory::CodeEditorOrIde
    } else if REMOTE_DESKTOP_VMS.contains(&exe_lower) {
        AppCategory::RemoteDesktopOrVm
    } else if is_fullscreen {
        AppCategory::FullscreenGame
    } else {
        AppCategory::StandardDesktop
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windowed_game_engines_count_as_games() {
        assert!(is_game_engine_window("UnityWndClass"));
        assert!(is_game_engine_window("unrealwindow"));
        assert!(!is_game_engine_window("Notepad"));
        assert!(!is_game_engine_window("Chrome_WidgetWin_1"));
        assert_eq!(
            classify_category("rimworldwin64.exe", is_game_engine_window("UnityWndClass")),
            AppCategory::FullscreenGame
        );
    }

    #[test]
    fn code_editors_get_careful_mode_by_default() {
        use crate::traits::ActiveWindowInfo;
        assert_eq!(
            classify_category("notepad.exe", false),
            AppCategory::StandardDesktop
        );
        let cfg = ac_storage::config::AppConfig::default().compatibility;
        assert!(
            !cfg.disable_in_ides,
            "code editors default to careful mode, not off"
        );
        let m = CompatManager::new();
        for exe in ["notepad++.exe", "code.exe", "devenv.exe"] {
            assert_eq!(classify_category(exe, false), AppCategory::CodeEditorOrIde);
            let win = ActiveWindowInfo {
                process_name: exe.into(),
                ..ActiveWindowInfo::default()
            };
            let d = m.evaluate(&win, &cfg);
            assert_eq!(d.mode, AppCompatMode::Conservative, "{exe}");
            assert!(d.allows_autocorrect());
        }
        let mut off = cfg.clone();
        off.disable_in_ides = true;
        let win = ActiveWindowInfo {
            process_name: "notepad++.exe".into(),
            ..ActiveWindowInfo::default()
        };
        assert!(!m.evaluate(&win, &off).allows_autocorrect());
    }
}
