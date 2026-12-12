//! Responsive, high-DPI Windows desktop GUI built with statically linked `eframe`/`egui`.
//!
//! Closing the GUI window unloads GPU/UI resources cleanly while the background
//! engine and tray host remain active.

pub mod model;
pub mod transfer_panel;

use eframe::egui;
use std::sync::Arc;

use ac_core::DecisionKind;
use ac_service::AppService;

use crate::model::{SettingsSection, StagedSettingsModel};
use crate::transfer_panel::TransferPanel;

/// Launches the configuration & Correction Laboratory window.
pub fn run_settings_window(service: Arc<AppService>) -> Result<(), String> {
    run_settings_window_at(service, None)
}

/// The WinAutoCorrect icon (64 px RGBA, from `scripts/make_icons.py`) for the window's title
/// bar and taskbar button.
fn app_icon() -> egui::IconData {
    const RGBA: &[u8] = include_bytes!("../../../assets/icon/app_64.rgba");
    egui::IconData {
        rgba: RGBA.to_vec(),
        width: 64,
        height: 64,
    }
}

/// Opens the settings window, optionally starting on a specific section.
pub fn run_settings_window_at(
    service: Arc<AppService>,
    section: Option<SettingsSection>,
) -> Result<(), String> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("WinAutoCorrect — Settings & Correction Laboratory")
            .with_inner_size([920.0, 620.0])
            .with_min_inner_size([640.0, 440.0])
            .with_clamp_size_to_monitor_size(true)
            .with_resizable(true)
            .with_icon(app_icon()),
        // Without this Windows cascades new windows from the top-left, so on 1024x768 / 1366x768
        // screens the right and bottom edges (Apply/Cancel buttons) could be off-screen.
        centered: true,
        // OpenGL is the default (light, fast). When it cannot start (Remote Desktop, VMs, old
        // drivers) the launcher re-runs this window with AC_GUI_RENDERER=wgpu: Direct3D 12, which
        // falls back to the WARP software rasteriser when no GPU is present.
        renderer: if std::env::var("AC_GUI_RENDERER").as_deref() == Ok("wgpu") {
            eframe::Renderer::Wgpu
        } else {
            eframe::Renderer::Glow
        },
        ..Default::default()
    };

    eframe::run_native(
        "WinAutoCorrect",
        options,
        Box::new(move |cc| {
            install_system_fallback_fonts(&cc.egui_ctx);
            polish_style(&cc.egui_ctx);
            let mut app = AutoCorrectGuiApp::new(service);
            if let Some(sec) = section {
                app.model.active_section = sec;
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| format!("GUI initialization failed: {}", e))
}

/// Largest system font file we are willing to read (guards against odd/huge files).
const MAX_SYSTEM_FONT_BYTES: u64 = 48 * 1024 * 1024;

/// Adds Windows system fonts as LOWEST-priority fallbacks so scripts missing from egui's
/// bundled fonts (notably Devanagari for the `hi-IN` UI) can render. System fonts are read at
/// runtime, never redistributed. If none can be read, the bundled fonts are used unchanged.
///
/// STATUS: compiled only; whether text shapes correctly must be checked on Windows
/// (see docs/WINDOWS_TEST_CHECKLIST.md, section G).
fn install_system_fallback_fonts(ctx: &egui::Context) {
    let Some(windir) = std::env::var_os("WINDIR").or_else(|| std::env::var_os("SystemRoot")) else {
        return;
    };
    let fonts_dir = std::path::Path::new(&windir).join("Fonts");
    // (display name, candidate file names in priority order)
    const CANDIDATES: &[(&str, &[&str])] =
        &[("system-nirmala-ui", &["Nirmala.ttc", "Nirmala.ttf"])];
    for (name, files) in CANDIDATES {
        for file in *files {
            let path = fonts_dir.join(file);
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_SYSTEM_FONT_BYTES {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            ctx.add_font(egui::epaint::text::FontInsert::new(
                name,
                egui::FontData::from_owned(bytes),
                vec![
                    egui::epaint::text::InsertFontFamily {
                        family: egui::FontFamily::Proportional,
                        priority: egui::epaint::text::FontPriority::Lowest,
                    },
                    egui::epaint::text::InsertFontFamily {
                        family: egui::FontFamily::Monospace,
                        priority: egui::epaint::text::FontPriority::Lowest,
                    },
                ],
            ));
            break;
        }
    }
}

struct AutoCorrectGuiApp {
    service: Arc<AppService>,
    model: StagedSettingsModel,
    new_rule_id: String,
    new_rule_src: String,
    new_rule_rep: String,
    new_word: String,
    mcp_token_display: Option<(String, String)>,
    transfer: TransferPanel,
    new_personal_word: String,
    confirm_restore: Option<String>,
    update_job: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    updating: std::sync::Arc<std::sync::atomic::AtomicBool>,
    new_excluded_exe: String,
    new_override_exe: String,
    new_override_mode: ac_storage::AppCompatMode,
}

fn compat_mode_label(m: ac_storage::AppCompatMode) -> &'static str {
    match m {
        ac_storage::AppCompatMode::Full => "Correct normally",
        ac_storage::AppCompatMode::Conservative => "Only sure fixes (explicit rules)",
        ac_storage::AppCompatMode::Disabled => "Off",
    }
}

const COMPAT_MODES: [ac_storage::AppCompatMode; 3] = [
    ac_storage::AppCompatMode::Full,
    ac_storage::AppCompatMode::Conservative,
    ac_storage::AppCompatMode::Disabled,
];

/// Turns `C:\Apps\Notepad.EXE` or `notepad` into `notepad.exe`.
pub fn normalize_exe_input(raw: &str) -> Option<String> {
    let name = raw.trim().trim_matches('"');
    let name = name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(name)
        .trim()
        .to_ascii_lowercase();
    if name.is_empty() {
        return None;
    }
    let name = if name.contains('.') {
        name
    } else {
        format!("{name}.exe")
    };
    ac_storage::is_valid_exe_name(&name).then_some(name)
}

/// Visual affordance fixes found in the real-window screenshots: text boxes were white on a white
/// panel with no border (invisible), and `small` hint text was too tiny to read comfortably.
fn polish_style(ctx: &egui::Context) {
    ctx.all_styles_mut(|st| {
        let border = egui::Stroke::new(1.0, egui::Color32::from_gray(150));
        st.visuals.widgets.inactive.bg_stroke = border;
        st.visuals.widgets.noninteractive.bg_stroke =
            egui::Stroke::new(1.0, egui::Color32::from_gray(190));
        if let Some(small) = st.text_styles.get_mut(&egui::TextStyle::Small) {
            small.size = small.size.max(11.5);
        }
    });
}

impl AutoCorrectGuiApp {
    fn new(service: Arc<AppService>) -> Self {
        let cfg = service.config.read().clone();
        let mut model = StagedSettingsModel::from_config(cfg);
        model.run_laboratory(&service);
        Self {
            service,
            model,
            new_rule_id: String::new(),
            new_rule_src: String::new(),
            new_rule_rep: String::new(),
            new_word: String::new(),
            mcp_token_display: None,
            transfer: TransferPanel::new(),
            new_personal_word: String::new(),
            confirm_restore: None,
            update_job: Default::default(),
            updating: Default::default(),
            new_excluded_exe: String::new(),
            new_override_exe: String::new(),
            new_override_mode: ac_storage::AppCompatMode::Conservative,
        }
    }
}

impl eframe::App for AutoCorrectGuiApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        // One switch controls every tooltip (Appearance -> show tooltips; default on).
        let tooltip_delay = if self.model.draft.appearance.show_tooltips {
            0.35
        } else {
            f32::MAX
        };
        ui.ctx()
            .all_styles_mut(|st| st.interaction.tooltip_delay = tooltip_delay);
        // Drag and drop: a file dropped anywhere on the window opens Import / Export with its
        // path filled in, ready for Preview Import (nothing is applied without the buttons).
        if let Some(path) = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .find(|p| !p.as_os_str().is_empty())
        }) {
            self.model.active_section = SettingsSection::ImportExport;
            self.transfer.path = path.display().to_string();
        }
        // Appearance previews live from the staged values (Cancel reverts them).
        ctx.set_theme(match self.model.draft.appearance.theme {
            ac_storage::ThemeMode::System => egui::ThemePreference::System,
            ac_storage::ThemeMode::Light => egui::ThemePreference::Light,
            ac_storage::ThemeMode::Dark => egui::ThemePreference::Dark,
        });
        let zoom = self.model.draft.appearance.font_scale.clamp(0.75, 2.5);
        if (ctx.zoom_factor() - zoom).abs() > 0.001 {
            ctx.set_zoom_factor(zoom);
        }

        // First-run opt-in Windows startup prompt (never enabled silently)
        if self.model.first_run_prompt_visible {
            egui::Window::new("Welcome to WinAutoCorrect")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label("Would you like WinAutoCorrect to start automatically when you sign in to Windows?");
                    ui.small("You can change this anytime in Startup & Portability or from the system tray. No Windows service or admin rights are used.");
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Yes, start with Windows").on_hover_text("Adds a startup entry for your user account only (no administrator rights). You can turn it off any time under Startup & Portability.").clicked() {
                            self.model.draft.startup.start_with_windows = true;
                            self.model.draft.general.first_run_prompt_completed = true;
                            self.model.first_run_prompt_visible = false;
                            let _ = self.model.apply(&self.service);
                        }
                        if ui.button("No, launch manually").on_hover_text("Do not start automatically; launch the app yourself when you want it.").clicked() {
                            self.model.draft.startup.start_with_windows = false;
                            self.model.draft.general.first_run_prompt_completed = true;
                            self.model.first_run_prompt_visible = false;
                            let _ = self.model.apply(&self.service);
                        }
                    });
                });
        }

        // Destructive-action confirmation modal for Restore Defaults
        if self.model.confirm_restore_defaults {
            egui::Window::new("Confirm Restore Defaults")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label("Reset all settings sections back to factory defaults? (A pre-change backup will be created when you click Apply.)");
                    ui.horizontal(|ui| {
                        if ui.button("Restore Defaults").on_hover_text("Reset every setting to its default (staged until you press Apply). Your personal dictionary is not affected.").clicked() {
                            self.model.restore_all_defaults();
                        }
                        if ui.button("Cancel").on_hover_text("Discard your staged changes and keep the current settings.").clicked() {
                            self.model.confirm_restore_defaults = false;
                        }
                    });
                });
        }

        // Left navigation sidebar
        egui::Panel::left("nav_panel")
            .resizable(true)
            .default_size(190.0)
            .min_size(150.0)
            .show(ui, |ui| {
                ui.heading("WinAutoCorrect");
                ui.small("Offline • Portable • Conservative");
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for &sec in SettingsSection::ALL {
                        let selected = self.model.active_section == sec;
                        if ui.selectable_label(selected, sec.label()).clicked() {
                            self.model.active_section = sec;
                        }
                    }
                });
            });

        // Bottom transactional action bar (Apply / Cancel / Reset Section / Restore Defaults)
        egui::Panel::bottom("action_bar").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if self.model.has_unsaved_changes() {
                    ui.colored_label(
                        egui::Color32::from_rgb(217, 119, 6),
                        "● Unsaved staged changes",
                    );
                } else {
                    ui.label("All settings saved.");
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let apply_btn = ui
                        .add_enabled(self.model.has_unsaved_changes(), egui::Button::new("Apply"))
                        .on_hover_text("Check and save all changed settings. They take effect without a restart.")
                        .on_disabled_hover_text("Nothing to apply: no setting was changed.");
                    if apply_btn.clicked() {
                        let _ = self.model.apply(&self.service);
                    }
                    if ui
                        .add_enabled(
                            self.model.has_unsaved_changes(),
                            egui::Button::new("Cancel"),
                        )
                        .on_hover_text("Throw away the changes you have not applied yet.")
                        .clicked()
                    {
                        self.model.cancel();
                    }
                    if ui.button("Reset Section").on_hover_text("Revert only this section's staged edits.").clicked() {
                        self.model.reset_active_section();
                    }
                    if ui.button("Restore Defaults").on_hover_text("Reset every setting to its default (staged until you press Apply). Your personal dictionary is not affected.").clicked() {
                        self.model.confirm_restore_defaults = true;
                    }
                });
            });
            ui.add_space(4.0);
        });

        // Main scrollable content area
        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(err) = &self.model.error_banner {
                ui.colored_label(egui::Color32::RED, err);
            }
            if let Some(msg) = &self.model.status_banner {
                ui.colored_label(egui::Color32::from_rgb(16, 130, 80), msg);
            }
            ui.heading(self.model.active_section.label());
            ui.separator();

            egui::ScrollArea::vertical().show(ui, |ui| match self.model.active_section {
                SettingsSection::General => {
                    ui.checkbox(&mut self.model.draft.general.enabled, "Enable system-wide autocorrection").on_hover_text("Master switch. When off, the app corrects nothing anywhere.");
                    ui.label("Portable: every setting, dictionary and backup is stored next to AutoCorrect.exe. Nothing is written to AppData, and the registry is touched only for the optional start-with-Windows entry.");
                    ui.small(format!("Folder: {}", self.service.paths.root.display()));
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("Left-click on the tray icon:");
                        let cur = self.model.draft.general.tray_left_click;
                        let label = |a: ac_storage::TrayLeftClickAction| match a {
                            ac_storage::TrayLeftClickAction::OpenSettings => "Open Settings",
                            ac_storage::TrayLeftClickAction::ToggleEnabled => "Turn autocorrect on/off",
                            ac_storage::TrayLeftClickAction::OpenLaboratory => "Open the Correction Lab",
                        };
                        egui::ComboBox::from_id_salt("tray_left_click")
                            .selected_text(label(cur))
                            .show_ui(ui, |ui| {
                                for a in [
                                    ac_storage::TrayLeftClickAction::OpenSettings,
                                    ac_storage::TrayLeftClickAction::ToggleEnabled,
                                    ac_storage::TrayLeftClickAction::OpenLaboratory,
                                ] {
                                    ui.selectable_value(&mut self.model.draft.general.tray_left_click, a, label(a)).on_hover_text("What one left click on the tray icon does. Right-click always opens the menu.");
                                }
                            })
                            .response
                            .on_hover_text("What one left click on the tray icon does. Right-click always opens the menu.");
                    });
                }
                SettingsSection::Autocorrection => {
                    ui.label("Correction aggressiveness (applies when you press Apply):");
                    ui.horizontal(|ui| {
                        for level in ac_core::Aggressiveness::ALL {
                            let selected = self.model.draft.engine.aggressiveness == level;
                            if ui.selectable_label(selected, level.label()).on_hover_text(match level { ac_core::Aggressiveness::Conservative => "Fewest changes: only very confident fixes.", ac_core::Aggressiveness::Balanced => "Default: clear fixes only; unsure words are left alone.", ac_core::Aggressiveness::Aggressive => "Fixes more typos and informal shorthand (thx -> thanks), with a higher chance of mistakes." }).clicked() && !selected {
                                level.apply_to(&mut self.model.draft.engine);
                            }
                        }
                    });
                    ui.small("Conservative: fewest changes. Balanced: default. Aggressive: corrects more, including informal shorthand like thx -> thanks, with a higher chance of mistakes.");
                    ui.separator();
                    ui.checkbox(&mut self.model.draft.engine.enable_fuzzy_matching, "Enable conservative fuzzy typo detection").on_hover_text("Also fix typos that have no explicit rule, but only when exactly one word is a clear match. Off = explicit rules only.");
                    ui.add(
                        egui::Slider::new(&mut self.model.draft.engine.high_confidence_threshold, 0.70..=0.98)
                            .text("High-confidence threshold"),
                    )
                    .on_hover_text("How sure the engine must be before it silently corrects a typo (0.70-0.98). Higher = fewer, safer changes. Prefer the aggressiveness buttons above.");
                    ui.separator();
                    ui.label("Optional Language Improvements (independently toggleable):");
                    let imps = &mut self.model.draft.engine.improvements;
                    ui.checkbox(&mut imps.double_capitalization, "Fix accidental double capitalization (THis -> This)").on_hover_text("Turns THis into This. Only touches words starting with two capitals followed by lowercase.");
                    ui.checkbox(&mut imps.missing_contraction_apostrophes, "Restore unambiguous contraction apostrophes (dont -> don't)").on_hover_text("Turns dont into don't. Only for forms that cannot be a different word.");
                    ui.checkbox(&mut imps.repeated_characters, "Collapse accidental 3+ repeated letters (hellooo -> hello)").on_hover_text("Turns hellooo into hello. Only when the shorter spelling is a real word.");
                    ui.checkbox(&mut imps.safe_affix_rules, "Safe suffix rules with explicit exceptions (-ign -> -ing)").on_hover_text("Turns -ign endings into -ing (e.g. runnign) with a list of exceptions such as sign, design, align.");
                    ui.checkbox(&mut imps.hinglish_shorthand, "Write out Hinglish shorthand (upr -> upar, nhi -> nahi)").on_hover_text("Adds the missing vowels to Hinglish words typed as consonants only, when the full spelling is much more common. Turn off if you write shorthand on purpose.");
                    ui.checkbox(&mut imps.common_diacritics, "Restore common diacritics (cafe -> café)").on_hover_text("Turns cafe into café for common loanwords.");
                    ui.checkbox(&mut imps.double_spaces, "Collapse accidental double spaces").on_hover_text("Replaces two spaces in a row with one.");
                }
                SettingsSection::Dictionary => {
                    ui.heading("Correction Laboratory (Live Sandbox)");
                    ui.label("Test how the engine evaluates text, rules, confidence, and protected tokens before saving:");
                    ui.horizontal(|ui| {
                        ui.label("Simulated app:");
                        ui.text_edit_singleline(&mut self.model.lab_app_exe).on_hover_text("Optional program name (e.g. notepad.exe) to test how app-specific rules would behave.");
                        if ui.button("Analyze").on_hover_text("Test the correction engine on the text above without changing anything.").clicked() {
                            self.model.run_laboratory(&self.service);
                        }
                    });
                    ui.text_edit_multiline(&mut self.model.lab_input);
                    if let Some(res) = &self.model.lab_result {
                        ui.add_space(6.0);
                        ui.label(format!("Corrected output: {}", res.corrected_text));
                        for span in &res.token_decisions {
                            let d = &span.decision;
                            let tag = match d.kind {
                                DecisionKind::AutoCorrect => format!(
                                    "[AUTO {:.2}] {} -> {} ({})",
                                    d.confidence_score,
                                    d.original,
                                    d.replacement.as_deref().unwrap_or(""),
                                    d.explanation
                                ),
                                DecisionKind::Suggest => format!(
                                    "[SUGGEST {:.2}] {} ({})",
                                    d.confidence_score, d.original, d.explanation
                                ),
                                DecisionKind::NoChange => {
                                    format!("[KEEP] {} ({})", d.original, d.explanation)
                                }
                            };
                            ui.small(tag);
                        }
                    }
                    ui.separator();
                    ui.heading("Quick Add User Word / Rule");
                    ui.horizontal(|ui| {
                        ui.label("Word:");
                        ui.text_edit_singleline(&mut self.new_word).on_hover_text("A word to add to your personal dictionary.");
                        if ui.button("Add Word").on_hover_text("Add this word to your personal dictionary so it is never corrected.").clicked()
                            && self.service.add_user_word(&self.new_word).is_ok() {
                                self.new_word.clear();
                                self.model.run_laboratory(&self.service);
                            }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Rule ID:");
                        ui.text_edit_singleline(&mut self.new_rule_id).on_hover_text("A short name for this rule.");
                        ui.label("From:");
                        ui.text_edit_singleline(&mut self.new_rule_src).on_hover_text("The text to replace (one word).");
                        ui.label("To:");
                        ui.text_edit_singleline(&mut self.new_rule_rep).on_hover_text("What to replace it with.");
                        if ui.button("Add Rule").on_hover_text("Add your own correction (e.g. omw -> on my way). Rejected if it conflicts or would change a valid word.").clicked() {
                            let rule = ac_core::CorrectionRule::new(
                                self.new_rule_id.clone(),
                                self.new_rule_src.clone(),
                                self.new_rule_rep.clone(),
                            );
                            if self.service.add_user_rule(rule).is_ok() {
                                self.new_rule_id.clear();
                                self.new_rule_src.clear();
                                self.new_rule_rep.clear();
                                self.model.run_laboratory(&self.service);
                            }
                        }
                    });
                }
                SettingsSection::Languages => {
                    ui.heading("Languages and dictionary packs");
                    ui.small("Every pack is ON by default and switches on its own (press Apply). The language box is a master switch for all packs of that language; English and Hinglish never affect each other.");
                    let packs = self.service.list_packs();
                    for code in self.service.available_languages() {
                        let mut lang_on = !self.model.draft.disabled_languages.contains(&code);
                        let label = match code.as_str() {
                            "en-US" => "English (en-US)".to_string(),
                            "hi-Latn" => "Hinglish - Hindi in Latin letters (hi-Latn)".to_string(),
                            other => other.to_string(),
                        };
                        if ui
                            .checkbox(&mut lang_on, egui::RichText::new(label).strong())
                            .on_hover_text("Master switch: turns every pack of this language on or off at once (press Apply). Other languages are not affected.")
                            .changed()
                        {
                            self.model.draft.disabled_languages.retain(|c| c != &code);
                            if !lang_on {
                                self.model.draft.disabled_languages.push(code.clone());
                            }
                        }
                        ui.indent(("packs", code.clone()), |ui| {
                            for pk in packs.iter().filter(|p| p.language == code) {
                                let mut on = !self.model.draft.disabled_packs.contains(&pk.code);
                                let kind = if pk.auxiliary { "protects spellings" } else { "corrects" };
                                let text = format!(
                                    "{} - {} ({} words, {} rules; licence {})",
                                    pk.display_name, kind, pk.vocab_words, pk.rules, pk.license
                                );
                                if ui
                                    .add_enabled(lang_on, egui::Checkbox::new(&mut on, text))
                                    .on_hover_text(if pk.optional {
                                        "Turn this pack on or off (press Apply). It carries its own licence, different from the core app: keep its attribution if you redistribute."
                                    } else {
                                        "Turn this pack on or off (press Apply). Other packs, even of the same language, are not affected."
                                    })
                                    .changed()
                                {
                                    self.model.draft.disabled_packs.retain(|c| c != &pk.code);
                                    if !on {
                                        self.model.draft.disabled_packs.push(pk.code.clone());
                                    }
                                }
                            }
                        });
                    }
                    ui.separator();
                    ui.heading("Installed dictionaries (loaded now)");
                    for (code, rev, lic) in self.service.language_packs() {
                        ui.label(format!("{code}: revision {rev} - licence: {lic}"))
                            .on_hover_text("A language dictionary that is loaded right now. The revision increases with each installed update.");
                    }
                    let aux = self.service.auxiliary_packs();
                    if !aux.is_empty() {
                        ui.add_space(4.0);
                        ui.label("Extra packs (loaded now)");
                        for a in aux {
                            ui.label(format!(
                                "{}: extends {} - licence: {}",
                                a.code,
                                a.parent_language.as_deref().unwrap_or("-"),
                                a.license
                            ))
                            .on_hover_text("An extra pack of its language: extra correction rules, or a list that protects real words from wrong corrections.");
                        }
                    }
                    let st = self.service.update_state();
                    ui.small(format!(
                        "Last update check: {} - {}",
                        st.last_check_unix.map_or("never".to_string(), |t| format!("unix time {t}")),
                        st.last_result.clone().unwrap_or_else(|| "no result yet".into())
                    ));
                    ui.separator();
                    ui.heading("Dictionary updates (optional, never automatic unless you enable it)");
                    ui.small("The app works fully offline. Updates are signed, verified, and only ADD to your dictionaries; your personal words and rules are never touched.");
                    ui.horizontal(|ui| {
                        ui.label("Update source (https):");
                        ui.add(egui::TextEdit::singleline(&mut self.model.draft.updates.manifest_url).hint_text("https://.../manifest.json").desired_width(320.0))
                            .on_hover_text("Where the signed update manifest is published. Only https:// addresses are accepted. Press Apply to save.");
                    });
                    let mut key = self.model.draft.updates.trusted_public_keys.first().cloned().unwrap_or_default();
                    ui.horizontal(|ui| {
                        ui.label("Trusted publisher key:");
                        if ui.add(egui::TextEdit::singleline(&mut key).hint_text("base64 Ed25519 public key").desired_width(320.0))
                            .on_hover_text("Updates are only accepted if signed by this key. Get it from the dictionary publisher. Press Apply to save.")
                            .changed()
                        {
                            let k = key.trim().to_string();
                            self.model.draft.updates.trusted_public_keys = if k.is_empty() { Vec::new() } else { vec![k] };
                        }
                    });
                    ui.checkbox(&mut self.model.draft.updates.auto_update_enabled, "Check for updates automatically once a month")
                        .on_hover_text("Off by default. When on, one check per interval runs only while you are idle and memory is free. Independent of the manual button below.");
                    ui.add_enabled_ui(self.model.draft.updates.auto_update_enabled, |ui| {
                        ui.add(egui::Slider::new(&mut self.model.draft.updates.check_interval_days, 7..=90).text("Days between checks"))
                            .on_hover_text("How often the automatic check may run (7-90 days, default 30).");
                    });
                    ui.horizontal(|ui| {
                        let busy = self.updating.load(std::sync::atomic::Ordering::Relaxed);
                        let configured = !self.service.config.read().updates.manifest_url.is_empty();
                        if ui
                            .add_enabled(!busy && configured, egui::Button::new(if busy { "Updating..." } else { "Check for updates now" }))
                            .on_hover_text("Contacts the update source once, installs any newer signed dictionary, and applies it live. Save the source and key with Apply first.")
                            .clicked()
                        {
                            self.updating.store(true, std::sync::atomic::Ordering::Relaxed);
                            let svc = self.service.clone();
                            let job = self.update_job.clone();
                            let flag = self.updating.clone();
                            std::thread::spawn(move || {
                                let t = ac_update::UreqTransport::new();
                                let msg = match svc.dictionary_update(&t, None, false) {
                                    Ok(r) if r.any_updated() => format!("Updated: {}", r.updated_languages().join(", ")),
                                    Ok(_) => "Everything is already up to date.".to_string(),
                                    Err(e) => format!("Update failed (nothing was changed): {e}"),
                                };
                                if let Ok(mut g) = job.lock() {
                                    *g = Some(msg);
                                }
                                flag.store(false, std::sync::atomic::Ordering::Relaxed);
                            });
                        }
                        if !configured {
                            ui.small("Set the update source and key above, then press Apply.");
                        }
                    });
                    if let Ok(mut g) = self.update_job.lock() {
                        if let Some(m) = g.take() {
                            self.model.status_banner = Some(m);
                        }
                    }
                    ui.separator();
                    ui.heading("Revert updates");
                    for (code, l) in st.languages.clone() {
                        ui.horizontal(|ui| {
                            ui.label(format!("{code}: revision {}", l.active_revision));
                            if l.previous_revision.is_some()
                                && ui.small_button("Roll back").on_hover_text("Switch back to the previous updated revision (press again to switch forward).").clicked()
                            {
                                self.model.status_banner = Some(match self.service.dictionary_rollback(&code) {
                                    Ok(r) => format!("{code} is now at revision {r}."),
                                    Err(e) => format!("Roll back failed: {e}"),
                                });
                            }
                            if ui.small_button("Use shipped dictionary").on_hover_text("Remove the update and go back to the dictionary that came with the app.").clicked() {
                                self.model.status_banner = Some(match self.service.dictionary_reset_to_shipped(&code) {
                                    Ok(()) => format!("{code} now uses the shipped dictionary."),
                                    Err(e) => format!("Reset failed: {e}"),
                                });
                            }
                        });
                    }
                    if st.languages.is_empty() {
                        ui.small("No updates installed: you are using the dictionaries that shipped with the app.");
                    }
                }
                SettingsSection::Backups => {
                    ui.heading("Backups & one-click restore");
                    ui.small("A backup of your settings, personal dictionary and dictionary-update state is taken before every change an AI agent makes through the MCP server, and before imports and updates.");
                    ui.add(egui::Slider::new(&mut self.model.draft.mcp.backups_to_keep, 1..=50).text("Backups kept for agent changes"))
                        .on_hover_text("How many rolling backups to keep for changes made through the MCP server (default 4). When the limit is reached the oldest is deleted. Press Apply to save.");
                    ui.horizontal(|ui| {
                        if ui.button("Create backup now").on_hover_text("Take a manual backup that is never deleted automatically.").clicked() {
                            self.model.status_banner = Some(match self.service.create_backup("manual_gui", true) {
                                Ok(m) => format!("Backup created: {}", m.id),
                                Err(e) => format!("Backup failed: {e}"),
                            });
                        }
                    });
                    ui.separator();
                    let list = self.service.list_backups().unwrap_or_default();
                    if list.is_empty() {
                        ui.label("No backups yet.");
                    }
                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        for b in &list {
                            ui.horizontal(|ui| {
                                let who = if b.label.starts_with("mcp:") { "AI agent change" } else { "app" };
                                ui.label(format!("{}  [{}]  {} file(s)", b.label, who, b.files.len()))
                                    .on_hover_text(format!("Backup id: {}. Contains: {}", b.id, b.files.join(", ")));
                                if self.confirm_restore.as_deref() == Some(b.id.as_str()) {
                                    if ui.button("Click again to confirm").on_hover_text("Restores this state. The current state is backed up first, so you can undo the restore.").clicked() {
                                        self.model.status_banner = Some(match self.service.restore_backup(&b.id) {
                                            Ok(m) => {
                                                let cfg = self.service.config.read().clone();
                                                self.model.committed = cfg.clone();
                                                self.model.draft = cfg;
                                                format!("Restored '{}'. Your previous state was backed up first.", m.label)
                                            }
                                            Err(e) => format!("Restore failed: {e}"),
                                        });
                                        self.confirm_restore = None;
                                    }
                                } else if ui.button("Restore").on_hover_text("Go back to this saved state (asks for confirmation).").clicked() {
                                    self.confirm_restore = Some(b.id.clone());
                                }
                                if ui.small_button("Delete").on_hover_text("Permanently delete this backup.").clicked() {
                                    let _ = self.service.delete_backup(&b.id);
                                }
                            });
                        }
                    });
                }
                SettingsSection::ImportExport => {
                    ui.label("Export or import your settings and dictionary. Relative names are saved in the portable Exports folder. You can also drop an export file onto this window.");
                    ui.horizontal(|ui| {
                        ui.label("File:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.transfer.path)
                                .hint_text("bundle.json or full path")
                                .desired_width(320.0),
                        ).on_hover_text("File name or full path. A plain name is saved in the portable Exports folder.");
                    });
                    ui.horizontal(|ui| {
                        ui.label("Password (optional, encrypts the bundle):");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.transfer.password)
                                .password(true)
                                .desired_width(200.0),
                        ).on_hover_text("Optional. Encrypts the export; needed again to import it. Never stored or shown.");
                    });
                    ui.small("The password is never stored or shown, and is cleared after each action.");
                    ui.separator();
                    ui.label("Export contents:");
                    ui.checkbox(&mut self.transfer.include_settings, "Settings").on_hover_text("Include your settings in the export.");
                    ui.checkbox(&mut self.transfer.include_user_words, "My words").on_hover_text("Include your personal dictionary.");
                    ui.checkbox(&mut self.transfer.include_user_rules, "My rules").on_hover_text("Include your personal correction rules.");
                    ui.checkbox(&mut self.transfer.include_app_rules, "App-specific rules").on_hover_text("Include per-application rules.");
                    ui.checkbox(&mut self.transfer.include_exceptions, "Exceptions").on_hover_text("Include words you asked to keep exactly as typed.");
                    ui.horizontal(|ui| {
                        if ui.button("Export").on_hover_text("Save the selected items to a file (never overwrites an existing file). Add a password to encrypt it.").clicked() {
                            self.transfer.export(&self.service);
                        }
                        if ui.button("Preview Import").on_hover_text("Show what an import would add or change without touching anything.").clicked() {
                            self.transfer.preview_import(&self.service);
                        }
                        let can_apply = self.transfer.preview.is_some();
                        if ui
                            .add_enabled(can_apply, egui::Button::new("Apply Import"))
                            .on_hover_text("Add the previewed items to your settings and dictionary. A backup is taken first.")
                            .on_disabled_hover_text("Run Preview Import first.")
                            .clicked()
                        {
                            let unsaved = self.model.has_unsaved_changes();
                            if self.transfer.apply_import(&self.service, unsaved) {
                                let cfg = self.service.config.read().clone();
                                self.model.committed = cfg.clone();
                                self.model.draft = cfg;
                                self.model.run_laboratory(&self.service);
                            }
                        }
                    });
                    if let Some(e) = &self.transfer.error {
                        ui.colored_label(egui::Color32::RED, e);
                    }
                    if let Some(m) = &self.transfer.message {
                        ui.colored_label(egui::Color32::from_rgb(16, 130, 80), m);
                    }
                    if let Some(p) = &self.transfer.preview {
                        for w in &p.warnings {
                            ui.small(format!("Warning: {w}"));
                        }
                    }
                }
                SettingsSection::Suggestions => {
                    ui.checkbox(
                        &mut self.model.draft.engine.suggestions_enabled,
                        "Enable unobtrusive suggestions popup (OFF by default)",
                    )
                    .on_hover_text("Shows moderate-confidence candidates near the caret when reliable caret geometry is available. Silent autocorrect stays the default.");
                    ui.add_space(4.0);
                    ui.label("When a word looks wrong but the fix is not certain, a small box appears under the text cursor with up to three choices. Press Ctrl+1, Ctrl+2 or Ctrl+3 to use one, or just keep typing to ignore it. Backspace right after picking one restores what you typed.");
                    ui.small("The box only appears in programs that tell Windows where the text cursor is (Notepad, WordPad, most classic programs). In some browsers and modern apps it cannot be placed, so nothing is shown there and your text is left alone. It disappears after 8 seconds. Ctrl+1..3 are only taken while the box is visible.");
                }
                SettingsSection::AppExclusions => {
                    ui.label("Password managers and secure password controls are ALWAYS excluded and cannot be overridden.");
                    ui.checkbox(&mut self.model.draft.compatibility.disable_in_ides, "Switch off completely in code editors & IDEs (Notepad++ included)").on_hover_text("Unticked (default): careful mode there - only explicit rules and the most certain dictionary fixes, so code is rarely touched. Ticked: no autocorrect at all in those programs.");
                    ui.checkbox(&mut self.model.draft.compatibility.disable_in_terminals, "Disable in terminals & shells (recommended)").on_hover_text("Recommended: shells and terminals treat typed text as commands.");
                    ui.checkbox(&mut self.model.draft.compatibility.disable_in_fullscreen_games, "Disable in fullscreen games (recommended)").on_hover_text("Recommended: avoids interfering with games and anti-cheat.");
                    ui.horizontal(|ui| {
                        ui.label("Remote Desktop and virtual machines:");
                        let cur = self.model.draft.compatibility.rdp_vm_mode;
                        egui::ComboBox::from_id_salt("rdp_vm_mode")
                            .selected_text(compat_mode_label(cur))
                            .show_ui(ui, |ui| {
                                for m in COMPAT_MODES {
                                    ui.selectable_value(&mut self.model.draft.compatibility.rdp_vm_mode, m, compat_mode_label(m)).on_hover_text("How autocorrect behaves inside Remote Desktop / VM windows.");
                                }
                            })
                            .response
                            .on_hover_text("Typing into a remote or virtual machine travels through another computer's keyboard handling, so corrections there are risky. Off is the default.");
                    });
                    ui.small("Tip: the tray menu's \"Pause / resume in current app\" (or its shortcut) turns autocorrect off in one program until you resume it or restart the app.");
                    ui.separator();
                    ui.heading("Programs where autocorrect is always off");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.new_excluded_exe).hint_text("e.g. notepad.exe").desired_width(220.0)).on_hover_text("The program's file name, as shown in Task Manager > Details. A full path or a name without .exe also works.");
                        if ui.button("Add").on_hover_text("Never autocorrect in this program (takes effect after Apply).").clicked() {
                            match normalize_exe_input(&self.new_excluded_exe) {
                                Some(exe) => {
                                    let list = &mut self.model.draft.compatibility.excluded_exes;
                                    if !list.contains(&exe) {
                                        list.push(exe);
                                        list.sort();
                                    }
                                    self.new_excluded_exe.clear();
                                    self.model.error_banner = None;
                                }
                                None => self.model.error_banner = Some("Enter a program file name such as notepad.exe.".into()),
                            }
                        }
                    });
                    let mut remove_excl: Option<usize> = None;
                    for (i, exe) in self.model.draft.compatibility.excluded_exes.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(exe);
                            if ui.small_button("Remove").on_hover_text("Allow autocorrect in this program again (after Apply).").clicked() {
                                remove_excl = Some(i);
                            }
                        });
                    }
                    if let Some(i) = remove_excl {
                        self.model.draft.compatibility.excluded_exes.remove(i);
                    }
                    if self.model.draft.compatibility.excluded_exes.is_empty() {
                        ui.small("None yet.");
                    }
                    ui.separator();
                    ui.heading("Per-program settings");
                    ui.small("Overrides the defaults above for one program, e.g. allow autocorrect in one code editor, or only explicit-rule fixes in a chat app.");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.new_override_exe).hint_text("e.g. code.exe").desired_width(180.0)).on_hover_text("The program's file name, as shown in Task Manager > Details.");
                        egui::ComboBox::from_id_salt("new_override_mode")
                            .selected_text(compat_mode_label(self.new_override_mode))
                            .show_ui(ui, |ui| {
                                for m in COMPAT_MODES {
                                    ui.selectable_value(&mut self.new_override_mode, m, compat_mode_label(m)).on_hover_text("Behaviour for this program.");
                                }
                            })
                            .response
                            .on_hover_text("Correct normally, only sure fixes from explicit rules, or off.");
                        if ui.button("Add").on_hover_text("Add or replace the setting for this program (takes effect after Apply).").clicked() {
                            match normalize_exe_input(&self.new_override_exe) {
                                Some(exe) => {
                                    self.model.draft.compatibility.exe_overrides.insert(exe, self.new_override_mode);
                                    self.new_override_exe.clear();
                                    self.model.error_banner = None;
                                }
                                None => self.model.error_banner = Some("Enter a program file name such as code.exe.".into()),
                            }
                        }
                    });
                    let mut keys: Vec<String> = self.model.draft.compatibility.exe_overrides.keys().cloned().collect();
                    keys.sort();
                    let mut remove_ovr: Option<String> = None;
                    for exe in keys {
                        let mode = self.model.draft.compatibility.exe_overrides[&exe];
                        ui.horizontal(|ui| {
                            ui.label(format!("{exe}: {}", compat_mode_label(mode)));
                            if ui.small_button("Remove").on_hover_text("Go back to the default behaviour for this program (after Apply).").clicked() {
                                remove_ovr = Some(exe.clone());
                            }
                        });
                    }
                    if let Some(exe) = remove_ovr {
                        self.model.draft.compatibility.exe_overrides.remove(&exe);
                    }
                }
                SettingsSection::AiMcp => {
                    ui.heading("Connect an AI agent (recommended way)");
                    ui.small("Add the snippet below to your AI client's MCP settings. The agent then receives the full guide automatically: how the app works, the safe workflows, and what it must never do. Every change it makes is backed up first and can be undone in Backups & Restore.");
                    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "AutoCorrect.exe".into());
                    let snippet = format!(
                        "{{\n  \"mcpServers\": {{\n    \"winautocorrect\": {{\n      \"command\": \"{}\",\n      \"args\": [\"mcp\", \"serve\"]\n    }}\n  }}\n}}",
                        exe.replace('\\', "\\\\")
                    );
                    ui.code(&snippet);
                    if ui
                        .button("Copy client configuration")
                        .on_hover_text("Copies this JSON to the clipboard. Paste it into your AI client's MCP server settings (Claude Desktop, Cursor and similar use this format; VS Code and Claude Code differ slightly - run `AutoCorrect mcp config` for those).")
                        .clicked()
                    {
                        ui.ctx().copy_text(snippet.clone());
                        self.model.status_banner = Some("Client configuration copied to the clipboard.".into());
                    }
                    ui.separator();
                    ui.heading("Advanced: one-shot local listener");
                    ui.label("One-Shot Local MCP Server (strictly scoped to dictionary operations, disabled by default):");
                    ui.checkbox(&mut self.model.draft.mcp.one_shot, "One-shot mode (auto-shutdown after commit)").on_hover_text("The local MCP session closes itself after the agent finishes. Safer than leaving it open.");
                    ui.horizontal(|ui| {
                        if ui.button("Start One-Shot MCP Session").on_hover_text("Start a short-lived local listener that a tool can connect to using a one-time token.").clicked() {
                            if let Ok((addr, token)) = self.service.start_mcp() {
                                self.mcp_token_display = Some((addr, token));
                            }
                        }
                        if ui.button("Stop MCP Server").on_hover_text("Close the local MCP listener now.").clicked() {
                            self.service.stop_mcp();
                            self.mcp_token_display = None;
                        }
                    });
                    if let Some((addr, token)) = &self.mcp_token_display {
                        ui.small(format!("Listening on {} | Session Token: {}", addr, token));
                    }
                }
                SettingsSection::Diagnostics => {
                    ui.heading("Live resource usage");
                    let rep = self.service.resource_report();
                    match &rep.snapshot {
                        Some(sn) => {
                            ui.label(format!("This app: {:.1} MB RAM", sn.process_memory_bytes as f64 / 1_048_576.0));
                            ui.label(format!("System memory in use: {:.0}% of {:.1} GB", sn.system_used_percent, sn.system_total_bytes as f64 / 1_073_741_824.0));
                            if let Some(c) = sn.process_cpu_ms {
                                ui.label(format!("CPU time used: {:.1} s", c as f64 / 1000.0));
                            }
                            if let Some(h) = sn.handle_count {
                                ui.label(format!("Open handles: {h}"));
                            }
                        }
                        None => {
                            ui.label("Resource metrics are not available on this platform.");
                        }
                    }
                    ui.label(format!(
                        "Dictionary cache: {:.1} MB (budget {:.1} MB per language){}",
                        rep.governor.cached_bytes as f64 / 1_048_576.0,
                        rep.governor.per_pack_budget_bytes as f64 / 1_048_576.0,
                        if rep.governor.pressured { " - reduced due to memory pressure" } else { "" }
                    ));
                    ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
                    ui.separator();
                    ui.checkbox(&mut self.model.draft.diagnostics.enabled, "Enable opt-in diagnostics (never logs typed text, passwords, or clipboard)").on_hover_text("Keep local diagnostic events (never typed text, passwords, or clipboard). Off by default.");
                    if ui.button("Run Self-Diagnostic Mode").on_hover_text("Run built-in health checks and show the results.").clicked() {
                        let report = self.service.run_self_diagnostics();
                        self.model.status_banner = Some(format!(
                            "Self-Diagnostic Mode: {} ({} checks)",
                            if report.all_passed { "ALL PASSED" } else { "ISSUES FOUND" },
                            report.checks.len()
                        ));
                    }
                }
                SettingsSection::StartupPortability => {
                    ui.checkbox(&mut self.model.draft.startup.start_with_windows, "Start automatically with Windows (HKCU Run, no admin required)").on_hover_text("Adds a per-user startup entry (no administrator rights).");
                    ui.small(format!("Portable root: {}", self.service.paths.root.display()));
                }
                SettingsSection::Advanced => {
                    ui.heading("Dictionary memory management");
                    ui.small("All options are OFF by default. Changes take effect when you press Apply, without a restart.");
                    let res = &mut self.model.draft.resources;
                    ui.checkbox(&mut res.load_full_dictionary_in_ram, "Keep the entire dictionary in RAM (fastest lookups)").on_hover_text("Fastest lookups; the English dictionary uses about 3.5 MB when fully loaded. Off by default.");
                    ui.checkbox(&mut res.auto_scale_down, "Automatically scale down dictionary caches when system memory is low").on_hover_text("Shrinks dictionary caches when system memory use is high and restores them when it drops. Your words are never removed. Off by default.");
                    ui.add_enabled_ui(res.auto_scale_down, |ui| {
                        ui.add(egui::Slider::new(&mut res.memory_threshold_percent, 30..=95).text("Memory-used threshold (%)")).on_hover_text("System memory percentage that triggers scale-down (default 75).");
                        ui.add(egui::Slider::new(&mut res.min_cache_kib, 64..=65_536).logarithmic(true).text("Smallest cache per language (KiB)")).on_hover_text("The lowest per-language cache scale-down may reach, in KiB.");
                    });
                    ui.small("Scaling down only shrinks caches: dictionary files and your learned words are never removed, and caches grow back automatically when memory frees up.");
                    ui.separator();
                    ui.checkbox(&mut self.model.draft.replacement.prefer_unicode_send_input, "Prefer non-clipboard Unicode SendInput replacement").on_hover_text("Type replacements directly instead of using the clipboard. Safer; keep on.");
                    ui.checkbox(&mut self.model.draft.replacement.allow_clipboard_fallback, "Allow guarded clipboard fallback").on_hover_text("Only for apps that reject direct typing. Your clipboard is saved and restored afterwards.");
                    ui.checkbox(&mut self.model.draft.replacement.hold_keys_during_fix, "Hold keys typed while a word is being fixed (on by default)").on_hover_text("Keys you type during a fix wait a few milliseconds (never more than 0.15 s) and are then sent in order, so fast typing never skips a fix or mixes letters into it. Turn off only if an app or game reacts badly.");
                    ui.checkbox(&mut self.model.draft.backups.auto_backup_before_changes, "Create automatic backup before config/import changes").on_hover_text("Backs up settings and dictionaries before imports, updates and settings changes.");
                    ui.separator();
                    ui.heading("AutoHotkey integration (optional)");
                    ui.checkbox(&mut self.model.draft.integrations.ahk_enabled, "Let AutoHotkey scripts control WinAutoCorrect").on_hover_text("Off by default. When on, the running app listens on a local named pipe that only your Windows account can use. Scripts can turn autocorrect on or off, undo, pause the current app, open Settings or quit. Typed text is never exposed. Takes effect about a second after Apply.");
                    ui.small("Off by default. When off, nothing extra runs. When on, there is one small background thread and no network access. A sample AutoHotkey v2 library is in the integrations\\ahk folder; see docs\\AUTOHOTKEY.md.");
                    if self.model.draft.integrations.ahk_enabled {
                        if let Some(p) = ac_ahk::own_pipe_name() {
                            ui.small(format!("Pipe for this Windows session: {p}"));
                        }
                    }
                }
                SettingsSection::LearningPersonalization => {
                    ui.heading("Your spellings");
                    ui.small("You stay in control of what is corrected, learned and left alone. Nothing here is ever sent anywhere.");
                    let l = &mut self.model.draft.learning;
                    ui.checkbox(&mut l.learn_from_undo, "Keep a spelling when I undo its correction several times").on_hover_text("When you undo the same correction several times, that spelling is kept for good. Off by default.");
                    ui.add_enabled_ui(l.learn_from_undo, |ui| {
                        ui.add(egui::Slider::new(&mut l.undo_learn_threshold, 2..=10).text("Undos before keeping")).on_hover_text("How many undos of the same word make it permanent (2-10).");
                    });
                    ui.checkbox(&mut l.usage_statistics, "Keep local number-only usage statistics (no text is ever stored)").on_hover_text("Counts of corrections/undos only. No text is ever stored. Off by default.");
                    ui.small("Tip: pressing Backspace right after a correction restores exactly what you typed.");
                    ui.separator();
                    ui.heading("Personal dictionary");
                    ui.horizontal(|ui| {
                        ui.text_edit_singleline(&mut self.new_personal_word).on_hover_text("A word, name or brand to keep exactly as typed.");
                        if ui.button("Add word (keep as typed)").on_hover_text("Add this word so it is never corrected and always kept exactly as typed.").clicked() {
                            let w = std::mem::take(&mut self.new_personal_word);
                            let r = self.service.add_user_word(&w).and_then(|_| self.service.add_exception(&w));
                            self.model.status_banner = Some(match r {
                                Ok(()) => format!("'{}' will be kept exactly as typed.", w.trim()),
                                Err(e) => format!("Could not add word: {e}"),
                            });
                        }
                    });
                    let (words, exceptions) = self.service.personal_dictionary();
                    egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                        for w in &words {
                            ui.horizontal(|ui| {
                                ui.label(w);
                                if ui.small_button("Remove").on_hover_text("Remove this word from your personal dictionary.").clicked() {
                                    let _ = self.service.remove_user_word(w);
                                    let _ = self.service.remove_exception(w);
                                }
                            });
                        }
                    });
                    ui.small(format!("{} words, {} protected spellings", words.len(), exceptions.len()));
                    let st = self.service.usage_stats();
                    ui.separator();
                    ui.label(format!("Corrections applied: {} | undone: {} | words learned: {}", st.corrections_applied, st.corrections_undone, st.words_learned));
                }
                SettingsSection::Shortcuts => {
                    ui.label("Keyboard shortcuts that work in every program while WinAutoCorrect runs. Changes take effect a second after Apply.");
                    ui.small("Write them like Ctrl+Alt+Shift+A or Win+F9. Leave a box empty to switch that shortcut off. Each needs Ctrl, Alt or Win; Ctrl+Alt+letter alone is not allowed because it is AltGr on many keyboards.");
                    ui.add_space(4.0);
                    let sc = &mut self.model.draft.shortcuts;
                    egui::Grid::new("shortcuts_grid").num_columns(3).spacing([12.0, 6.0]).show(ui, |ui| {
                        for (label, tip, field) in [
                            ("Turn autocorrect on/off", "Switches autocorrect on or off everywhere.", &mut sc.toggle_enabled),
                            ("Pause / resume in this program", "Turns autocorrect off (or back on) in the program you are typing in.", &mut sc.pause_current_app),
                            ("Undo the last correction", "Puts back what you typed before the last correction. Works only if you have not typed or clicked since.", &mut sc.undo_last_correction),
                            ("Open Settings", "Opens this window.", &mut sc.open_settings),
                        ] {
                            ui.label(label);
                            ui.add(egui::TextEdit::singleline(field).desired_width(180.0)).on_hover_text(tip);
                            match ac_storage::shortcuts::parse_hotkey(field) {
                                Ok(Some(_)) => ui.colored_label(egui::Color32::from_rgb(16, 130, 80), "OK"),
                                Ok(None) => ui.small("off"),
                                Err(e) => ui.colored_label(egui::Color32::RED, e),
                            };
                            ui.end_row();
                        }
                    });
                    if let Err(e) = ac_storage::shortcuts::validate_hotkeys([
                        ("toggle_enabled", sc.toggle_enabled.as_str()),
                        ("pause_current_app", sc.pause_current_app.as_str()),
                        ("undo_last_correction", sc.undo_last_correction.as_str()),
                        ("open_settings", sc.open_settings.as_str()),
                    ]) {
                        ui.colored_label(egui::Color32::RED, e);
                    }
                    ui.add_space(6.0);
                    ui.small("Ctrl+1, Ctrl+2 and Ctrl+3 pick a suggestion while the suggestions box is visible (only then). If another program already uses one of these shortcuts, Windows gives it to that program: the tray menu's \"Diagnostics status\" lists any shortcut that could not be taken.");
                }
                SettingsSection::Appearance => {
                    ui.horizontal(|ui| {
                        ui.label("Theme:");
                        for (m, label, tip) in [
                            (ac_storage::ThemeMode::System, "Follow Windows", "Use the Windows light/dark setting."),
                            (ac_storage::ThemeMode::Light, "Light", "Always light."),
                            (ac_storage::ThemeMode::Dark, "Dark", "Always dark."),
                        ] {
                            ui.radio_value(&mut self.model.draft.appearance.theme, m, label).on_hover_text(tip);
                        }
                    });
                    ui.add(egui::Slider::new(&mut self.model.draft.appearance.font_scale, 0.75..=2.5).step_by(0.05).text("Text and control size")).on_hover_text("Makes everything in this window bigger or smaller (preview now; kept after Apply). 1.0 is normal.");
                    ui.checkbox(&mut self.model.draft.appearance.show_tooltips, "Show help when hovering over a setting").on_hover_text("Turn off if the hover help gets in the way.");
                    ui.small("You see the change immediately; press Apply to keep it or Cancel to go back.");
                }
                SettingsSection::About => {
                    ui.heading(format!("WinAutoCorrect {}", env!("CARGO_PKG_VERSION")));
                    ui.label("Portable, offline autocorrect for English and Romanized Hindi (Hinglish) on Windows.");
                    ui.label("Privacy: works fully offline. No telemetry; nothing you type is stored or sent anywhere. The only network use is a dictionary update that you start yourself or switch on.");
                    ui.separator();
                    ui.label("Licence: MIT OR Apache-2.0 (your choice). Free to use, change and share, also commercially, as long as the copyright and licence notices stay with it.");
                    ui.small("Details: LICENSE-MIT, LICENSE-APACHE, NOTICE and the LICENSES folder next to AutoCorrect.exe.");
                    ui.separator();
                    ui.label("Dictionaries and their data licences:");
                    egui::Grid::new("about_packs").num_columns(2).striped(true).show(ui, |ui| {
                        for p in self.service.list_packs() {
                            ui.label(&p.display_name);
                            ui.small(&p.license);
                            ui.end_row();
                        }
                    });
                    ui.separator();
                    ui.small(format!("Program folder: {}", self.service.paths.root.display()));
                    ui.small("Guides: docs\\QuickStart.md and docs\\UserGuide.md. Command line help: AutoCorrect --help.");
                }
            });
        });
    }
}

#[cfg(test)]
mod tooltip_coverage {
    //! Every interactive widget in the settings UI must carry a hover tooltip.
    const SRC: &str = include_str!("lib.rs");
    const CALLS: &[&str] = &[
        "ui.checkbox(",
        "ui.button(",
        "ui.small_button(",
        "ui.selectable_label(",
        "ui.text_edit_singleline(",
        "ui.add(egui::Slider",
        "ui.add(\n                        egui::Slider",
        "ui.add(egui::TextEdit",
        ".add_enabled(",
        "ui.radio_value(",
        "ui.selectable_value(",
    ];
    /// Navigation/section selectors are self-explanatory labels, not settings.
    const EXEMPT: &[&str] = &["ui.selectable_label(selected, sec.label())"];

    fn end_of_call(src: &str, start: usize) -> Option<usize> {
        let open = start + src[start..].find('(')?;
        let mut depth = 0i32;
        for (i, c) in src[open..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(open + i + 1);
                    }
                }
                _ => {}
            }
        }
        None
    }

    #[test]
    fn every_widget_has_a_hover_tooltip() {
        // Only the production code above this test module.
        let code = SRC
            .split("#[cfg(test)]\nmod tooltip_coverage")
            .next()
            .expect("code");
        let mut missing = Vec::new();
        for call in CALLS {
            let mut from = 0;
            while let Some(i) = code[from..].find(call) {
                let start = from + i;
                from = start + call.len();
                let Some(end) = end_of_call(code, start) else {
                    continue;
                };
                let stmt = &code[start..end];
                if EXEMPT.iter().any(|e| stmt.starts_with(e)) {
                    continue;
                }
                let after = code[end..].trim_start();
                if !after.starts_with(".on_hover_text") {
                    let line = code[..start].matches('\n').count() + 1;
                    missing.push(format!(
                        "line {line}: {}",
                        stmt.lines().next().unwrap_or("")
                    ));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "widgets without tooltips:\n{}",
            missing.join("\n")
        );
    }
}

#[cfg(test)]
mod exe_input_tests {
    use super::normalize_exe_input;

    #[test]
    fn program_names_are_normalised() {
        assert_eq!(
            normalize_exe_input("Notepad.EXE").as_deref(),
            Some("notepad.exe")
        );
        assert_eq!(
            normalize_exe_input("  notepad ").as_deref(),
            Some("notepad.exe")
        );
        assert_eq!(
            normalize_exe_input(r#""C:\Program Files\App\Code.exe""#).as_deref(),
            Some("code.exe")
        );
        assert_eq!(
            normalize_exe_input("/usr/bin/x.exe").as_deref(),
            Some("x.exe")
        );
        for bad in ["", "   ", "a*b.exe", "what?.exe", "C:\\"] {
            assert_eq!(normalize_exe_input(bad), None, "{bad}");
        }
    }
}
