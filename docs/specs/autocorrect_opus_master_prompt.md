# Master Specification & Architecture Prompt — Lightweight, Portable Windows Autocorrect (Rust)

**Target Agent:** Claude Opus 4.6 (Antigravity)  
**Execution Model Stack:** Claude Opus 4.6 (planning) → Claude Sonnet 4.6 (initial orchestration & integration) → Gemini Hydrogen High (parallel subagent workforce) → Gemini Hydrogen Extra High (post-handover orchestration & lead engineering)  
**Target Platform & Language:** Windows 10/11 (exact supported builds to be established during research), written in Rust.

---

## 1. Mission, Role & Engineering Philosophy

You are the **Principal Software Architect, Technical Researcher, and Engineering Planning Authority** for this project. **Do not implement the application.** Your deliverable is a complete, implementation-ready engineering blueprint, contract specification, and multi-session execution plan that enables Claude Sonnet 4.6 — and subsequently Gemini Hydrogen (Extra High) — to build, integrate, audit, and ship the application using Gemini Hydrogen (High) subagents with minimal guesswork, rework, or wasted model usage.

### Ultimate Objective
Deliver a **working, reliable, maintainable, low-bug first version (V1)** of a lightweight, portable, offline-first, system-wide Windows autocorrect application as quickly as reasonably possible, while architecting clean extension seams so advanced features can be added iteratively without rewrites.

### Autonomy & Non-Assumption Rule
- **Investigate rather than assume.** Do not guess Windows API behaviors, Rust crate capabilities, licensing terms, or reference implementation details. Verify against primary sources and documentation; where something requires empirical testing during implementation, flag it explicitly as an open investigation item with a verification method.
- **Own the architectural decisions.** This prompt sets objectives, invariants, constraints, and quality bars — not rigid micromanagement. Evaluate trade-offs, challenge conflicting requirements, and recommend better designs wherever justified. Every major choice must carry a concise technical rationale.
- **Avoid overengineering.** Optimize for correctness, safety, clarity, and low resource usage. Do not introduce heavyweight frameworks, background services, or unnecessary abstractions.

### Non-Negotiable Engineering Invariants
1. **False-positive prevention over correction aggressiveness:** Incorrectly altering a valid word is worse than missing a typo. Default behavior must be conservative.
2. **Strict separation of intelligence and actuation:** The correction engine must never directly touch the keyboard, focus, or clipboard. It emits a typed decision + confidence score to an independent, safety-checked replacement engine.
3. **Zero silent data corruption:** Clipboard preservation, stale-input rejection, atomic file writes, and safe fallbacks in unsupported apps are foundational, not afterthoughts.
4. **Offline-first privacy & security by design:** Zero telemetry, zero default network activity, no keylogging/text retention, password-field protection, and strict validation of all untrusted imports.
5. **Compatibility awareness:** Recognize risky or unsupported environments and refrain from modifying text rather than attempting brittle replacement.

---

## 2. Mandatory Research & Reference Analysis

Before designing the architecture, thoroughly inspect the following five references — not just READMEs, but actual source code, dictionary/rule datasets, tests, issues, and licenses wherever accessible:

1. `https://huggingface.co/algorembrant/autocorrect-type` (Rust + native Win32 hook, ~466k English dictionary, separate misspellings DB, edit-distance matching, case preservation, tray, clipboard replacement — study carefully, do not adopt clipboard replacement blindly)
2. `https://github.com/mkovich/TypeAssist` (Offline-first, conservative ambiguity handling, immediate Backspace undo, unknown-word learning, skipping URLs/emails/paths/names/slang, app exclusions, password-field protection, core-vs-Windows separation)
3. `https://gist.github.com/endolith/876629` (Accumulated spelling rules, case-sensitive/insensitive rules, contractions, diacritics, prefix/suffix rules with explicit exceptions such as `-ign` → `-ing` excluding `sign`/`align`/`benign`)
4. `https://www.autohotkey.com/download/AutoCorrect.ahk` (Note: previously returned HTTP 403 in automated retrieval — obtain and inspect directly or via an authoritative verified mirror; document provenance and access status)
5. `https://github.com/cdelahousse/Autocorrect-AutoHotKey/blob/master/AutoCorrect.ahk` (~5,319-line AHK rule set — compare against Official and Endolith)

### Required Research Outputs
- **Reference Comparison Matrix:** Compare all five across architecture, dictionary/rule structure, correction & confidence logic, keyboard monitoring, text replacement, undo, case/punctuation handling, app compatibility, customization/UI, resource footprint, race conditions, security/privacy, licensing/redistribution rights, and what to adopt, redesign, or reject.
- **Dictionary Normalization Strategy:** Never blindly concatenate AHK rule sets. Define a pipeline to normalize, deduplicate, and conflict-review rules across sources (identifying unique, duplicate, conflicting, context-dependent, and dangerous rules plus required exceptions).
- **Platform & Ecosystem Research:** Evaluate current Rust crates and native Windows APIs for keyboard hooks, text injection/UI Automation/Accessibility, clipboard safety, system tray, startup registration, modern Rust GUI frameworks (balancing visual quality, native feel, DPI/accessibility, startup latency, idle RAM, and dependency footprint), compact/memory-mapped dictionary structures, and authenticated cryptography. Distinguish build-time, statically linked, dynamic, and optional dependencies; the shipped binary must require no external user-installed runtimes (.NET, Python, Java, Node.js, etc.).

---

## 3. Product Requirements & V1 vs. Iterative Scope

You must **classify every requirement below into `V1 Essential` vs. `Deferred (V1.x)`**, ensuring clean architectural interfaces are designed up front so deferred capabilities plug in cleanly later. Do not discard or weaken any requirement; sequence them rationally so V1 ships fast, rock-solid, and genuinely useful.

### 3.1 Core Autocorrection Engine
- **Silent Automatic Default:** Monitor eligible text input in the background and automatically replace high-confidence typos at word boundaries without showing a suggestion bar (suggestions must be an opt-in toggle, off by default).
- **Layered Dictionary Architecture:** Support built-in correction rules, built-in general vocabulary, optional language packs, user-accepted words, user rules, user exceptions, and app-specific rules — updatable without recompiling the executable.
- **Hybrid Detection & 3-Tier Confidence Policy:** Combine deterministic explicit rules (case-sensitive, case-insensitive, case-preserving, explicit capitalization, priority, exceptions, enable/disable) with lightweight dictionary spellchecking and typo detection (evaluate edit/Damerau-Levenshtein distance, keyboard adjacency, transpositions, omissions, duplications, phonetic/morphological cues, and frequency ranking using compact structures like tries/FSTs — no heavyweight ML models). Classify every candidate into:
  1. **High confidence:** auto-correct.
  2. **Moderate confidence:** suggest only if suggestions are enabled.
  3. **Low confidence / ambiguous:** leave untouched (never auto-pick among plausible alternatives solely due to marginal frequency differences).
- **Protected Tokens & Context:** Avoid corrupting valid words, unknown proper nouns, acronyms, abbreviations, slang, URLs, email addresses, file paths, numbers, or code identifiers. Use minimal transient local context (e.g., preceding word/sentence position) without retaining sentences.
- **Case & Punctuation Preservation:** Preserve lowercase, Title Case, ALL-CAPS, mixed-case identifiers, straight/typographic apostrophes, hyphens, diacritics, Unicode punctuation, and surrounding whitespace.
- **Optional Language Improvements (Independently Toggleable):** Double-capitalization (`THis` → `This`), missing contraction apostrophes, common diacritics, repeated characters, accidental double/missing spaces, common prefix/suffix errors. Avoid heavy grammatical rewriting.
- **Correction Transparency & Conflict Detection:**
  - Every correction should be explainable (original → replacement, explicit rule vs. fuzzy match, confidence reason, quick way to suppress/add exception).
  - Detect contradictory rules (e.g., `teh` → `the` vs. `teh` → `ten`), circular mappings, duplicates, shadowed rules, and high-risk transformations before committing dictionary updates.

### 3.2 System-Wide Input Monitoring & Safe Text Replacement
- **Keyboard Monitoring:** Low-overhead native Windows hook with a strictly non-blocking callback (no dictionary lookups, disk I/O, GUI, or logging in the hook). Use bounded event queues with explicit overflow handling; handle modifiers, Unicode, layout switches, rapid typing, key repeat, focus/window changes, and graceful failure recovery.
- **Replacement Engine:** Evaluate non-clipboard strategies (simulated Unicode/keyboard input, UI Automation/Accessibility) alongside clipboard-assisted replacement. **Prefer non-clipboard replacement wherever reliable.**
- **Clipboard Safety (when clipboard is used):** Defend explicitly against concurrent user clipboard activity, clipboard managers, delayed pastes, multi-format/large clipboard contents, and interrupted sequences. Never silently destroy user clipboard data; abort safely if interference is detected.
- **Atomicity & Stale-Input Protection:** Guard replacements with event sequence IDs, timestamps, and focus/window checks. If the user keeps typing, presses Backspace, moves the caret, selects text, or switches focus during evaluation, abort cleanly without modifying text.
- **Immediate Undo:** Pressing Backspace immediately after an automatic correction restores the exact original word and delimiter without triggering infinite re-correction loops, and invalidates safely on subsequent unrelated input or focus change. Evaluate optional hotkey and tray-menu undo.

### 3.3 Application Compatibility, Privacy & Security
- **Compatibility Profiles:** Identify active applications and apply configurable category defaults (user-overridable):
  - *Full autocorrection:* browsers, messaging, email, word processors, standard desktop apps.
  - *Disabled by default:* code editors/IDEs, terminals/shells, fullscreen games.
  - *Conservative or disabled:* remote desktop, virtual machines.
  - *Always excluded:* password managers and secure/password input controls.
  - Support global exclusions, per-executable rules, per-app correction/suggestion toggles, temporary pause in current app, and automatic suspension in unsupported contexts.
- **UAC & Privilege Boundaries:** Run without administrator elevation by default; document behavior/limitations around elevated windows; never bypass Windows security boundaries.
- **Security & Supply Chain:** Treat all imports/dictionaries/configs as untrusted with strict validation and parsing resource limits; guard against path traversal, malformed archives, and unsafe DLL loading; minimize `unsafe` Rust (every `unsafe` block must be narrowly scoped, documented, and independently reviewed); maintain an SBOM and verified third-party license/attribution notices.

### 3.4 Dictionary Management & Optional One-Shot AI/MCP Integration
- **Manual Management:** Add/edit/remove words, rules, and exceptions; search/filter; bulk edit; find duplicates/conflicts; import/export human-readable formats; restore prior versions.
- **Optional AI/MCP Interface:** Built-in or companion local-only MCP server (or equivalent structured agent interface) that is **disabled by default with zero runtime footprint when off**. Supports inspecting, searching, adding/updating/removing entries, conflict/duplicate checks, validation, preview/diff, and transactional apply. Must enforce:
  - Explicit user authorization to start; strictly scoped to dictionary operations (no arbitrary commands, file access, or binary modification).
  - **One-shot lifecycle:** Starts on explicit user action → performs authorized dictionary operations → shuts down completely when finished or when the app exits, remaining off until explicitly re-enabled, leaving zero orphaned processes or open listeners.

### 3.5 GUI, Optional Suggestions & System Tray
- **Modern Windows GUI:** Clean, contemporary, responsive, high-DPI-aware, accessible desktop UI with full window controls (resize, minimize, maximize, close, drag), drag-and-drop where useful, no overlapping controls at small sizes, and helpful hover tooltips explaining every setting and its impact. Unload GUI resources when closed while the background engine remains active.
- **Staged Transactional Settings:** Organize settings logically (e.g., General, Autocorrection, Dictionary, Languages, Suggestions, App Exclusions, Shortcuts, Learning/Personalization, Appearance, Startup/Portability, Import/Export, AI/MCP, Diagnostics, Advanced, About — refine as needed). Stage edits until **Apply** is clicked; validate before committing; support Cancel, Reset Section, Restore Defaults, unsaved-change indicator, and destructive-action confirmations. Preserve prior working config on failure.
- **Correction Laboratory (GUI):** Interactive test sandbox where users type or paste text to inspect proposed corrections, highlighted diffs, triggered rules, confidence scores, ignored-word explanations, and test custom/imported rules before saving.
- **Optional Suggestions UI (Off by Default):** Unobtrusive popup near caret when reliable caret geometry is available (safe fallback or suppress otherwise), keyboard-navigable, dismissible, exclusion-aware.
- **System Tray & Lifecycle:** Notification-area icon (hidden in expanded tray, not cluttering taskbar) with clear status states, configurable left-click, and right-click menu (Enable/Disable autocorrection, Toggle suggestions, Pause in current app, Undo last correction, Open Settings, Open Dictionary Manager, Diagnostics/Status, Start with Windows, Export Config, Exit). Clearly distinguish *Disable* (stops input processing), *Pause in App*, and *Exit* (releases all hooks, threads, queues, handles, IPC/MCP, GUI, and tray resources with zero lingering background processes).
- **Windows Startup & Relocation:** Prompt once on first run (never enable silently; do not install a Windows service). Handle spaces/non-ASCII paths, prevent duplicate entries, support clean disable, and detect portable folder relocation to repair stale startup registrations with clear user feedback.

### 3.6 Portability, Storage, Import/Export, Encryption & Backups
- **Portable-First Single Executable:** Package core logic, UI assets, and default dictionaries/rules (compressed if beneficial) into one primary executable wherever practical, keeping user-mutable data external in clean, human-readable subdirectories adjacent to the executable (e.g., `Config/`, `Dictionaries/`, `Data/`, `Backups/`, `Exports/`, `Logs/`, `Diagnostics/`, `LICENSES/` — refine as appropriate). Moving the folder to another Windows PC must replicate configuration and behavior. Never silently scatter files into AppData/ProgramData in portable mode; check directory writability and report clearly if read-only.
- **Import/Export & Opt-In Encryption:** Selective or full transfer of settings, dictionaries, rules, exceptions, exclusions, shortcuts, and appearance. Validate and preview before applying; detect duplicates, conflicts, schema mismatches, and corruption; never blindly overwrite working state. Support opt-in password encryption using vetted modern AEAD (e.g., AES-256-GCM or ChaCha20-Poly1305) + Argon2id with unique salts/nonces, versioned headers, parameter validation before expensive KDF work, zero password storage, and explicit unrecoverable-password warnings.
- **Backups & Crash-Safe Writes:** Automatic pre-change/pre-import backups with rotation, manual restore points, atomic write-then-rename persistence, and clean recovery from corrupted or interrupted updates.

### 3.7 CLI Parity, Diagnostics & Documentation
- **CLI Parity:** Expose core GUI capabilities (plus automation-friendly commands: status, toggle, config/dictionary CRUD, validate, import/export, backup/restore, MCP control, diagnostics, self-test, version/build info) with structured JSON output and meaningful exit codes. CLI and GUI must invoke the exact same shared core services — never duplicate business logic.
- **Opt-In Diagnostics & Self-Diagnostic Mode:** Disabled by default. Collect structured, anonymized operational/failure/performance metadata only — **never log typed text, passwords, or clipboard contents**. Allow viewing, severity filtering, retention limits, clearing, and inspecting before export. Provide a **Self-Diagnostic Mode** (GUI + CLI) that checks hook init, input pipeline, dictionary integrity, config validity, replacement readiness, startup registration, file permissions, tray, and optional integrations without capturing typed text.
- **Documentation:** Ship a concise **QuickStart Guide** (extract, launch, startup, enable, add custom rule, settings, exit, common troubleshooting) and a comprehensive **User Guide** (covering all features, CLI, portability, encryption, privacy/security, troubleshooting, and clean removal).

### 3.8 Performance Targets & Deferred Roadmap Candidates
Validate these initial targets on real Windows hardware (measuring cold/warm startup and tray-only vs. GUI-open states) and revise with empirical justification if needed:

| Metric | Initial Target |
| --- | --- |
| Idle CPU | ~0% (excluding brief maintenance) |
| Idle RAM (tray-only) | 15–30 MB |
| Active RAM (default English) | < 50 MB (load extra languages lazily) |
| Common rule lookup | < 1 ms |
| Correction decision latency | < 5 ms (p95); no perceptible typing lag |
| Idle disk & default network | Effectively none / zero |

Include a repeatable **Benchmark Suite** (CLI or benchmark binary) to prevent resource regressions.  
Evaluate and slot into a phased post-V1 roadmap (do not auto-implement all in V1): local user-vocabulary learning, privacy-preserving correction history, feedback-driven confidence adjustment, multi-language packs & conservative language detection, keyboard-layout mismatch detection, smart punctuation, rich rule metadata/provenance, signed rollback-safe optional updater, and user configuration profiles.

---

## 4. Model Allocation, Usage Constraints & Handover Strategy

Development runs under the **Google AI Pro trial plan in Antigravity** with strict, asymmetric usage limits:

| Model | Availability & Constraints | Designated Responsibility |
| --- | --- | --- |
| **Claude Opus 4.6** | Severely restricted usage; **removed 30 November 2026** (until post-reset availability). | One-shot high-leverage research synthesis, architecture, interface contracts, V1 scoping, recovery design, and execution blueprint. |
| **Claude Sonnet 4.6** | Severely restricted usage; **removed 30 November 2026**. Especially precious to conserve. | Initial technical lead, architecture/contract enforcement, high-judgment integration, tricky debugging, and gate sign-off. **Never** waste Sonnet on bulk coding, routine test writing, repetitive repo exploration, or tasks Gemini can execute cleanly. |
| **Gemini Hydrogen (High)** | Primary workhorse capacity. | Parallel bounded implementation, unit/property/fuzz/integration tests, corpus & benchmark creation, independent code/security/compatibility audits, documentation, routine integration. |
| **Gemini Hydrogen (Extra High)** | Post-cutoff lead capacity. | **Takes over Sonnet 4.6's orchestration, integration, and final-audit authority** once Sonnet usage is exhausted or Claude agents are removed on 30 November 2026. |

### Mandatory Claude-to-Gemini Handover Requirements
Design the workflow so the transition from **Sonnet 4.6 → Gemini Hydrogen (Extra High)** is seamless and **100% self-contained**:
- Zero dependence on Sonnet's conversation history, retained context, or continued availability.
- Architectural decisions, interface contracts, implementation details, verified findings, unresolved questions, known limitations, defect status, and the prioritized remaining backlog must be maintained continuously in repository state files — never deferred until the end.
- Keep context footprints lean: agents read compact, structured state files rather than re-reading entire codebases or repeating full project recaps.

---

## 5. Interruption-Recovery & Cross-Agent Work-Resumption System

**This is a mandatory core requirement of the engineering plan.** Multi-session, multi-agent development must survive arbitrary unforeseen interruptions without losing verified progress, duplicating completed work, wasting limited model usage, or corrupting repository state.

### Failure Modes to Handle
- System, OS, agent, subagent, or tool crashes; BSODs; unexpected shutdowns, restarts, or power failures.
- Network outages, API/service interruptions, and transient tool failures.
- Context-window exhaustion, forced session termination, and usage-limit exhaustion.
- Mid-task model switches (e.g., Sonnet → Gemini Hydrogen Extra High, or one subagent replaced by another).

### Required Recovery Architecture (Design the Exact Mechanism & Schemas)
1. **Model- and Session-Agnostic State Store:** Persist all durable orchestration and task state in concise, structured, human- and machine-readable files inside a dedicated repo directory (e.g., `.agent-state/` or `docs/state/`), including:
   - `PROJECT_STATE.md` (current phase, milestone status, build health, active blockers, highest-priority next actions).
   - `TASK_BOARD.md` / `AGENT_ASSIGNMENTS.md` (every task's ID, owner/role, scope, state, dependencies, branch/worktree, owned files, and checkpoint pointer).
   - `INTERFACE_CONTRACTS.md` (versioned module contracts and lock status).
   - `DECISIONS.md` (Architecture Decision Records — decisions, rationale, alternatives rejected, open questions).
   - `DEFECT_REGISTER.md` (reproducible defects, severity, root cause, status, regression test link).
   - `HANDOVER_BRIEF.md` (concise, continuously updated executive briefing tailored for a brand-new orchestrator model taking over cold).
2. **Crash-Safe Atomic Persistence & Git Hygiene:**
   - All state/checkpoint writes must be atomic (write temp file → flush → rename) so a power loss or crash never corrupts state files.
   - Isolate parallel subagent work in dedicated git branches or worktrees; commit verified micro-increments frequently with structured commit messages tied to task IDs.
3. **Strict Task State Machine & No-False-Completion Invariant:**
   - Define explicit states: `PENDING` → `IN_PROGRESS` → `IMPLEMENTED_UNVERIFIED` → `VERIFIED` → `AUDITED` → `INTEGRATED` (plus `BLOCKED` and `INTERRUPTED`).
   - **Never treat incomplete, uncompiled, or untested work as complete.** Advancing to `VERIFIED` or `INTEGRATED` requires recorded, reproducible evidence (commit SHA, exact build/test commands run, pass summary, and independent auditor sign-off where required).
   - Interrupted operations, dirty working trees, or expired/stale task claims must default to `INTERRUPTED` / `IMPLEMENTED_UNVERIFIED` until explicitly re-verified.
4. **Deterministic Cold-Start Resume & Verification Protocol:**
   Specify the exact step-by-step boot sequence any newly spawned orchestrator or subagent runs after an interruption or session boundary:
   1. Read `HANDOVER_BRIEF.md` and `PROJECT_STATE.md` first (bounded token budget).
   2. Reconcile recorded state against ground truth (`git status`, active branches/worktrees, uncommitted diffs, stale `IN_PROGRESS` claims, and latest build/test status).
   3. Identify what requires verification before trusting prior work; salvage verified commits, cleanly roll back or re-run partial/corrupted operations, and update state.
   4. Select the highest-priority unblocked task(s) and resume immediately without repeating already-verified work.
5. **Subagent Incremental Checkpointing:** Subagents persist concise checkpoints at meaningful milestones (files modified, verified findings, open issues, exact next step) so a mid-task crash loses at most one small step.

---

## 6. Lean Multi-Agent Orchestration, Auditing & Quality Gates

### Right-Sized Parallelism
- Do **not** create an overly bureaucratic swarm of 15+ overlapping agents if fewer well-scoped roles achieve higher quality with lower coordination overhead and token burn.
- Design a **lean, high-leverage role structure** (covering core engine/dictionary, Windows input/replacement/lifecycle, GUI/CLI/portability, integration, independent testing, and independent security/compatibility auditing) where parallel workstreams have strict **file ownership boundaries** and **zero concurrent edits to shared files** without orchestrator approval.
- **Contract-First Rule:** Lock shared interfaces (`INTERFACE_CONTRACTS.md`) before launching parallel implementation. No subagent may unilaterally invent or alter shared types/contracts.

### Standardized Subagent Assignment Format
Every subagent task must specify: Task ID, Role, Objective, Exact Scope & Exclusions, Inputs & Approved Interfaces, Writable vs. Read-Only Files, Required Tests, Quantitative Acceptance Criteria, Checkpoint/Reporting Format, and Definition of Done.

### Independent Auditing & Iterative Debugging
- **Independent Verification:** No agent may be the sole implementer and final reviewer of its own component. Critical subsystems (keyboard hook, correction engine, text replacement, security/crypto/MCP, integration seams) require independent code review, behavioral/adversarial testing, and tandem/combined-system auditing by separate subagents.
- **Severity Scale:** `Critical` (data loss, security flaw, crash/instability), `High` (wrong text modification, broken core feature), `Medium` (significant feature/compatibility defect), `Low`, `Cosmetic`. **Zero unresolved Critical or High defects** may pass a release gate.
- **Disciplined Debugging Loop:** Reproduce & preserve failing case → isolate subsystem → root-cause diagnosis → minimal safe fix → permanent regression test → component + integration + concurrency/compatibility re-test → independent verification. Forbid speculative unrelated edits; if root cause is architectural, pause and update the contract first.
- **Final Pre-Release Audit:** Before presenting the first user-facing build, the orchestrator (Sonnet 4.6 or Gemini Hydrogen Extra High) coordinates independent subagent audits across architecture, memory/`unsafe` Rust, concurrency/deadlocks, replacement safety, security/privacy, performance, portability, CLI/GUI parity, UX, and documentation — resolving disagreements via underlying evidence.

### Testing, Real-World Simulation & Maturity Gates
Design a practical, non-cumbersome verification strategy grounded in measurable criteria:
- **Test Layers:** Unit tests, property-based invariants (valid words untouched without explicit rule, excluded apps untouched, low-confidence untouched, stale decisions rejected, invalid imports atomic, undo exact), fuzzing (parsers, Unicode, imports, IPC/MCP), concurrency/race stress tests (rapid typing, Backspace mid-correction, clipboard races, focus switches, shutdown mid-operation), real-world Windows app matrix (Notepad, Word, browsers, web editors, chat/email, Electron, Win32, terminals, code editors, RDP, elevated apps, password fields, fullscreen apps), long-duration leak/stability runs, and a permanent **Golden Test Corpus** (thousands of curated cases measuring true-positive rate, false-positive rate, missed rate, undo accuracy, and latency).
- **Three Internal Maturity Milestones:**
  1. **Engineering Prototype:** Validates keyboard hook, non-blocking pipeline, correction engine, and safe text replacement end-to-end.
  2. **Feature-Complete V1 Alpha:** All V1 Essential modules integrated, independently audited, and passing automated + concurrency tests.
  3. **First User-Facing Build (V1 Release Candidate):** Hardened, benchmarked, documented, portable V1 build where user testing should focus on UX preferences and rare environment edge cases rather than core defects.

---

## 7. Required Deliverables from Claude Opus 4.6

Produce a single, cohesive, well-structured engineering blueprint containing these deliverables (dense, concrete, and free of filler):

1. **Research Report & Reference Matrix:** Findings across all five references, license/redistribution audit, and dictionary normalization/conflict-resolution strategy.
2. **Product Requirements & V1 / V1.x Scope Split:** Clear table separating `V1 Essential` from `Deferred (V1.x)` with rationale and required extension seams.
3. **Technical Architecture, Technology Selection & Threat Model:** Modular Rust workspace/crate architecture, data/event flow, threading & synchronization model, core-vs-Windows/GUI isolation, interface contracts, vetted crate/API choices (with alternatives), and security/privacy threat model.
4. **Interruption-Recovery & Claude-to-Gemini Handover Specification:** Concrete state-file schemas, task state machine, atomic checkpoint/git workflow, cold-start resume-and-verify protocol, and Sonnet-to-Gemini (Extra High) handover checklist.
5. **Lean Multi-Agent Orchestration & Audit Plan:** Right-sized subagent roles, file ownership matrix, assignment template, integration gates, and cross-component independent audit matrix.
6. **Phased Implementation Roadmap, Verification Plan & Risk Register:** Dependency-ordered phases mapped to the three maturity milestones, measurable acceptance criteria, Golden Corpus & benchmark design, real-world Windows test matrix, and prioritized failure-mode risk register with mitigations.
7. **Execution Kickoff Package:** A concise, immediately actionable kickoff brief that Claude Sonnet 4.6 (or Gemini Hydrogen Extra High) can use on Turn 1 to initialize the repository, create the persistent state store, lock Phase 0 contracts, and dispatch the first parallel Gemini Hydrogen High subagents.

### Final Quality Check Before Responding
- Verify every requirement, invariant, and constraint above is addressed without contradiction.
- Explicitly list any unresolved technical questions or empirical Windows checks needed before locking decisions.
- Do not fabricate Windows API or crate guarantees; do not bloat the blueprint with repetitive boilerplate. Maximize clarity, precision, and token efficiency for downstream agents.
