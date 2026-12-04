# Active-Model Quota Segment and `adaptive` Color Scheme Support

Accepted: 2026-12-05

## Problem

Antigravity CLI (`agy`) already includes per-bucket `quota` telemetry (`remaining_fraction`, `reset_in_seconds`, `reset_time`, `disabled`) in the `statusLine` JSON `stdin` payload and refreshes it periodically during long turns (`agy 1.5.16+`). Real accounts expose paired 5-hour and weekly buckets per model family (`gemini-5h`, `gemini-weekly`, `3p-5h`, `3p-weekly`), yet `agy-statusline` currently ignores `quota`, forcing users to run `/usage` or `agy usage` to check remaining headroom.

In addition, `agy 1.5.23` introduced `"colorScheme": "adaptive"` with configurable `"lightColorScheme"` and `"darkColorScheme"` in `~/.gemini/antigravity-cli/settings.json` (and `agy 1.5.24` added `/theme` for live switching). `src/theme.rs` currently recognizes only the eight static schemes and unconditionally falls back to `ColorScheme::Terminal` whenever `"colorScheme"` is `"adaptive"`.

This proposal extends the `wow-pi`-aligned two-row status line (`2026-11-25-wow-pi-footer-prototype`) with an active-model quota segment and `adaptive` theme resolution while preserving strict two-row height, fast startup, and zero TTY/privacy hazards.

## Proposal

### 1. Quota payload deserialization (`src/input.rs`)

Extend `StatusLineInput` with forward-compatible quota parsing (keeping `#[serde(default)]` and continuing to omit sensitive fields `email` and `transcript_path`):

- `pub quota: Option<BTreeMap<String, QuotaBucket>>` (using `BTreeMap` for deterministic ordering).
- `QuotaBucket`:
  - `pub remaining_fraction: Option<f64>`
  - `pub remaining_amount: Option<f64>`
  - `pub reset_time: Option<String>`
  - `pub reset_in_seconds: Option<i64>`
  - `pub disabled: Option<bool>`
- Buckets with `disabled == Some(true)` or without a finite `remaining_fraction` are ignored.

### 2. Active-model quota selection and formatting (`src/layout.rs`, `src/icons.rs`)

Adopt the signed-off **Variant C** design (strict two-row layout, quota anchored directly beside the model name on Row 2 Left):

- **Group classification & model matching**:
  - Bucket IDs starting with `gemini-` belong to the Gemini group; IDs starting with `3p-` belong to the third-party (Claude/GPT) group; any other prefix falls into a generic fallback group.
  - Select the active group from `model.display_name` / `model.id` (case-insensitive): models containing `claude`, `gpt`, `openai`, or `anthropic` select the third-party group; all other models select the Gemini group.
  - If the preferred group has no usable buckets in the payload, fall back to whichever group has usable buckets (ensuring partial payloads such as single-bucket `gemini-weekly` still render).
- **Window labels & ordering**:
  - `*-5h` renders as `5H` (ordered first); `*-weekly` renders as `7D` (ordered second); unknown suffixes render uppercased after known windows.
- **Icons (`src/icons.rs`)**:
  - Nerd Font mode: `` (`U+F1A0`, `fa-google`, full cell-height Google glyph supported across Nerd Fonts v2/v3) for Gemini; `` (`U+EAE6`, `cod-extensions`, widely supported across Nerd Fonts v2/v3) for third-party models; `` / `` fallback (``) for unknown groups.
  - ASCII mode: `G` for Gemini, `3P` for third-party models, `Q` for unknown groups.
  - Because `statusLine` runs as a piped subprocess (and often over SSH) with no reliable way to probe client font coverage for Nerd Fonts 3.5-only glyphs (`cod-claude`/`cod-openai`), default icons stick to universally available glyphs.
- **Percentages, color thresholds, and reset countdown**:
  - Remaining percentage: `(remaining_fraction.clamp(0.0, 1.0) * 100.0).round() as u8`, formatted as `NN%`.
  - Remaining-headroom color thresholds: `> 40%` uses `ColorRole::Success`, `> 15%` and `<= 40%` uses `ColorRole::Warning`, `<= 15%` uses `ColorRole::Error`.
  - Reset countdown (`reset_in_seconds`): rendered in `ColorRole::Dim` as `(<duration>)` immediately after the percentage **only when** `remaining_fraction <= 0.40` and `reset_in_seconds > 0` (omitted when healthy or when `reset_in_seconds <= 0`). Compact duration format: `>= 86400s` -> `DdHh` (or `Dd`), `>= 3600s` -> `HhMm` (or `Hh`), `< 3600s` -> `Mm` (minimum `1m`).
- **Row 2 placement and responsive width degradation**:
  - Add `pub quota: bool` (default `true`) to `FooterOptions`.
  - When present, insert the quota segment on Row 2 Left directly after the model label: `<model_glyph> · <model_label> · <quota> · <mode_badges>`.
  - When Row 2 Left + Row 2 Right exceeds `terminal_width`:
    1. Collapse the quota segment to the single tightest (lowest `remaining_fraction`) window in the active group (e.g. `✦ 5H 22%(1h12m)`).
    2. If still wider than `terminal_width`, apply Row 2's existing compact identity, badge, and right-side stats truncation so emitted lines never exceed `terminal_width`.

### 3. `colorScheme: "adaptive"` support (`src/theme.rs`)

Update `~/.gemini/antigravity-cli/settings.json` theme loading without spawning subprocesses or querying `/dev/tty`:

- Deserialize optional `colorScheme`, `lightColorScheme`, and `darkColorScheme` from `settings.json` (preserving the existing regular-file `metadata.is_file()` FIFO guard).
- When `colorScheme` is `"adaptive"` (case-insensitive):
  1. Check `AGY_STATUSLINE_APPEARANCE` (`light` or `dark`, case-insensitive).
  2. Otherwise check `COLORFGBG` (parse the final `;`-delimited background color index: `0..=6` or `8` => dark, `7` or `9..=15` => light).
  3. Resolve `lightColorScheme` (default `ColorScheme::Light`) on light backgrounds or `darkColorScheme` (default `ColorScheme::Dark`) on dark backgrounds; guard against recursive `"adaptive"` values inside those fields by falling back to `Light`/`Dark`.
  4. When terminal appearance cannot be determined from environment signals, fall back to `ColorScheme::Terminal` (standard 16-color ANSI), allowing the host terminal's own light/dark palette to govern legibility automatically.

### 4. Documentation and tests

- Add unit tests in `src/theme.rs` for `adaptive` resolution (`AGY_STATUSLINE_APPEARANCE`, `COLORFGBG` light/dark/malformed, custom `lightColorScheme`/`darkColorScheme`, recursive `"adaptive"` guard, and `Terminal` fallback) and `tests/probes.rs` file-based loading tests.
- Add unit and integration tests in `src/layout.rs` and `tests/rendering.rs` covering Gemini vs third-party model matching, `5H`/`7D` ordering, warning/error thresholds, reset-countdown visibility (`<= 40%` vs `> 40%`, zero/negative seconds), Nerd vs ASCII icons, disabled/invalid buckets, and narrow-width collapse/truncation.
- Update `README.md` to mention active-model quota rendering and `adaptive` theme support.

## Alternatives

1. **Row 2 Right inline quota (Variant A)**
   - Keeps two rows, but crowds the right-side token/cache/cost telemetry and separates the quota icon from the model identity it belongs to.
2. **Dedicated third quota row showing both Gemini and third-party groups (Variant B)**
   - Displays all four buckets simultaneously with permanent countdowns, but consumes an extra vertical line in the TUI on every session; rejected in favor of Variant C's compact two-row footprint.
3. **Query `/dev/tty` with `OSC 11` for `adaptive` background detection**
   - Rejected because `statusLine` runs as a piped child process of `agy`'s active TUI; writing/reading `/dev/tty` races with `agy`'s input loop and risks corrupting terminal state or hanging.
4. **Emit Nerd Fonts 3.5-only `cod-claude` / `cod-openai` glyphs by default**
   - Rejected because a piped/SSH status line process cannot probe whether the user's terminal font includes Nerd Fonts 3.5 glyphs, risking broken missing-glyph boxes on older fonts.

## Acceptance criteria

- Official fixture (`tests/fixtures/official-statusline.json`, which includes `gemini-weekly: 0.9378`) renders `G 7D 94%` (ASCII) / ` 7D 94%` (Nerd) beside the model name on Row 2 Left without leaking sensitive fields.
- Dual-group payloads (`gemini-5h`, `gemini-weekly`, `3p-5h`, `3p-weekly`) switch icons and buckets automatically between Gemini (``/`G`) and Claude/GPT (``/`3P`) models, colorize thresholds (`>40%` success, `<=40%` warning + reset countdown, `<=15%` error + reset countdown), and never overflow `terminal_width` across width breakpoints (`160..12`).
- `colorScheme: "adaptive"` resolves `lightColorScheme` / `darkColorScheme` from `AGY_STATUSLINE_APPEARANCE` or `COLORFGBG` and falls back to `ColorScheme::Terminal` when unknown.
- `just ci` (`cargo fmt --all --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test`) passes with zero warnings.

## Risks

- **Future `agy` quota bucket naming changes**: unknown prefixes or window suffixes might appear in later CLI versions. Mitigated by graceful prefix/suffix fallback and ignoring unknown/disabled fields.
- **Row 2 Left crowding on medium widths (`80–100` cols)**: anchoring quota beside long model names increases left-side width. Mitigated by collapsing to the single tightest window first before truncating identity or right-side stats.
- **`COLORFGBG` absent in some terminals (e.g., Ghostty/Herdr/SSH)**: falls back cleanly to `ColorScheme::Terminal` (16-color ANSI), which remains legible on both light and dark backgrounds and can be explicitly pinned with `AGY_STATUSLINE_APPEARANCE`.

## Checklist

- [x] Add `QuotaBucket` parsing in `src/input.rs` and quota icons in `src/icons.rs`.
- [x] Implement Variant C active-model quota rendering and responsive collapse in `src/layout.rs` and `src/lib.rs`, plus unit/integration tests.
- [x] Implement `colorScheme: "adaptive"` resolution (`lightColorScheme`, `darkColorScheme`, `AGY_STATUSLINE_APPEARANCE`, `COLORFGBG`, `Terminal` fallback) in `src/theme.rs` with tests.
- [x] Update `README.md`, run `just ci`, verify live rendering, and archive proposal under `docs/proposals/implemented/`.

## Result

Shipped in `v0.1.3`:

- Added per-bucket fault-tolerant `quota` deserialization (`src/input.rs`), Nerd/ASCII quota icons (`\u{F1A0}` `fa-google` / `G` for Gemini; `\u{EAE6}` `cod-extensions` / `3P` for third-party models in `src/icons.rs`), active-model group selection and `5H`/`7D` normalization (`src/lib.rs`), and Variant C Row 2 Left quota rendering with remaining-headroom color thresholds, always-shown positive reset countdowns, and progressive narrow-width degradation (`src/layout.rs`), verified by unit and integration tests (`tests/rendering.rs`).
- Deviation from initial draft (per owner review): positive `reset_in_seconds` countdowns are rendered at all quota levels (not only `<= 40%`), dropping countdowns first before collapsing to the single tightest window on narrower terminals.
- Added `colorScheme: "adaptive"` resolution (`lightColorScheme`, `darkColorScheme`, `AGY_STATUSLINE_APPEARANCE`, strict final-segment `COLORFGBG`, recursive `"adaptive"` guard, and `ColorScheme::Terminal` fallback) in `src/theme.rs` with unit and file-based CLI tests (`tests/probes.rs`) and updated `README.md`.
