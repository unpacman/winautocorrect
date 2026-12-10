# UI Language Pack Audit & Proposed Translations (Stage 2 Validated)

## Scope & Strict Separation Policy
- **Implemented runtime UI packs:** `Dictionaries/Languages/ui/{en-US,hi-Latn,hi-IN}.json` (loaded via `ac_core::i18n::UiCatalog` with automatic fallback to `en-US`).
- **Proposed corrections (NOT applied to runtime files):** `docs/i18n/proposed_translations.json` — kept strictly separate for review, linguistic validation, and selective merge by Claude + Gemini Hydrogen subagents.
- **Stage 2 Independent Validation:** All 5 Stage 1 proposals were independently audited; 3 were confirmed as-is, 2 were refined for naturalness/conciseness, and 4 additional Stage 2 register/consistency issues were added with alternatives.

## Summary of Validated & Newly Proposed Corrections

| Language | Key | Status | Issue Type | Implemented Value | Proposed Target-Language Value | Alternatives |
| --- | --- | --- | --- | --- | --- | --- |
| `hi-Latn` | `tray.exit` | Stage 1 Validated & Refined | Ambiguity / Inconsistency | `Band Karein` | `App Band Karein (Exit)` | `Bahar Niklein (Exit)`, `App Poori Tarah Band Karein (Exit)` |
| `hi-Latn` | `nav.autocorrection` | Stage 1 Validated | Terminology Consistency | `Autocorrect` | `Autocorrection` | `Autocorrection Settings`, `Auto-Sudhaar (Autocorrection)` |
| `hi-Latn` | `action.cancel` | **New (Stage 2)** | Register Inconsistency | `Radd Karein` | `Cancel Karein` | `Cancel`, `Radd Karein (Cancel)` |
| `hi-Latn` | `nav.languages` | **New (Stage 2)** | Spelling & Clarity | `Bhashayein` | `Languages (Bhashayein)` | `Languages`, `Bhashayein` |
| `hi-IN` | `privacy.banner` | Stage 1 Validated & Refined | Missing Translation | *(missing)* | `100% पूरी तरह ऑफ़लाइन, शून्य टेलीमेट्री, शून्य कीलॉगिंग, पासवर्ड फ़ील्ड हमेशा सुरक्षित और बाहर रखे जाते हैं।` | `100% ऑफ़लाइन-प्रथम, शून्य टेलीमेट्री, शून्य कीलॉगिंग, पासवर्ड फ़ील्ड हमेशा बाहर रखे जाते हैं।` |
| `hi-IN` | `nav.diagnostics` | Stage 1 Validated | Unnatural Literal / Medical | `निदान` | `डायग्नोस्टिक्स (जाँच)` | `सिस्टम जाँच (डायग्नोस्टिक्स)` |
| `hi-IN` | `tray.undo_last` | Stage 1 Validated | Overly Formal | `अंतिम सुधार पूर्ववत करें` | `पिछला सुधार वापस लें (Undo)` | `पिछला सुधार हटाएँ (Undo)` |
| `hi-IN` | `nav.dictionary` | **New (Stage 2)** | Consistency with `app.title` | `शब्दकोश और लैब` | `शब्दकोश और लैब` | `डिक्शनरी और लैब` |
| `hi-IN` | `status.unsaved` | **New (Stage 2)** | Overly Formal Compound | `असहेजे गए परिवर्तन` | `बिना सहेजे गए बदलाव` | `सहेजे न गए बदलाव` |
