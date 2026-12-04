use std::path::Path;

use crate::{
    icons::{Glyphs, ResolvedIconMode, runtime_symbol},
    probes::{GitBranch, GitStatus, RuntimeInfo},
    text::{clean, format_count, truncate_to_width, visible_width},
    theme::{ColorRole::*, Palette},
};

pub const MAX_TERMINAL_WIDTH: usize = 4096;

pub struct FooterOptions {
    pub cwd: bool,
    pub conversation_title: bool,
    pub git_branch: bool,
    pub git_status: bool,
    pub runtime: bool,
    pub context: bool,
    pub tokens: bool,
    pub cost: bool,
    pub quota: bool,
}

impl Default for FooterOptions {
    fn default() -> Self {
        Self {
            cwd: true,
            conversation_title: false,
            git_branch: true,
            git_status: true,
            runtime: true,
            context: true,
            tokens: true,
            cost: true,
            quota: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuotaGroup {
    Gemini,
    ThirdParty,
    Other,
}

#[derive(Debug, Clone)]
pub struct QuotaEntry {
    pub label: String,
    pub remaining_fraction: f64,
    pub reset_in_seconds: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct ActiveQuota {
    pub group: QuotaGroup,
    pub entries: Vec<QuotaEntry>,
}

#[derive(Default)]
pub struct FooterData {
    pub cwd: Option<String>,
    pub home_dir: Option<String>,
    pub conversation_title: Option<String>,
    pub branch: Option<GitBranch>,
    pub git: GitStatus,
    pub runtime: Option<RuntimeInfo>,
    pub context_window_size: u64,
    pub used_percentage: Option<f64>,
    pub model_name: Option<String>,
    pub model_effort: Option<String>,
    pub quota: Option<ActiveQuota>,
    pub cycle_mode: Option<String>,
    pub sandbox_enabled: bool,
    pub tool_confirmation_pending: bool,
    pub total_input_tokens: Option<u64>,
    pub total_output_tokens: Option<u64>,
    pub current_turn_cache_hit_rate: Option<f64>,
    pub cost_usd: Option<f64>,
}

struct Part {
    text: String,
    compact: Option<String>,
    priority: u8,
}

impl Part {
    fn new(text: String, priority: u8) -> Self {
        Self {
            text,
            compact: None,
            priority,
        }
    }
}

fn cleaned(text: Option<&str>) -> Option<String> {
    text.map(clean).filter(|text| !text.is_empty())
}

fn align(left: &str, right: &str, width: usize) -> String {
    if right.is_empty() {
        return truncate_to_width(left, width);
    }
    let right_width = visible_width(right);
    if right_width >= width {
        return truncate_to_width(right, width);
    }
    let left = truncate_to_width(left, width - right_width - usize::from(!left.is_empty()));
    let gap = width - right_width - visible_width(&left);
    format!("{left}{:gap$}{right}", "")
}

fn shorten_home(cwd: &str, home: &str) -> Option<String> {
    let has_drive_root = |path: &str| {
        matches!(
            path.as_bytes(),
            [b'A'..=b'Z' | b'a'..=b'z', b':', b'\\' | b'/', ..]
        )
    };
    let drive_path = has_drive_root(home);
    let unc_path = home.starts_with(r"\\");
    if (drive_path && !has_drive_root(cwd))
        || (unc_path && !cwd.starts_with(r"\\") && !cwd.starts_with("//"))
    {
        return None;
    }
    let windows_path = drive_path || unc_path;
    if windows_path {
        let cwd_norm = cwd.replace('\\', "/");
        let home_norm = home.replace('\\', "/");
        let cwd_parts: Vec<&str> = cwd_norm
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        let home_parts: Vec<&str> = home_norm
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        if cwd_parts.len() < home_parts.len()
            || !cwd_parts
                .iter()
                .zip(&home_parts)
                .all(|(left, right)| left.eq_ignore_ascii_case(right))
        {
            return None;
        }
        let rest = &cwd_parts[home_parts.len()..];
        return Some(if rest.is_empty() {
            "~".to_owned()
        } else {
            format!("~/{}", rest.join("/"))
        });
    }
    let relative = Path::new(cwd).strip_prefix(home).ok()?;
    Some(if relative.as_os_str().is_empty() {
        "~".to_owned()
    } else {
        format!("~/{}", relative.display())
    })
}

fn cwd_part(raw: &str, home: Option<&str>, g: &Glyphs, palette: &Palette) -> Option<Part> {
    let cleaned_raw = clean(raw);
    if cleaned_raw.is_empty() {
        return None;
    }
    let text = home
        .filter(|home| !home.is_empty())
        .and_then(|home| shorten_home(&cleaned_raw, home))
        .unwrap_or(cleaned_raw);
    let compact = Path::new(&text)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(&text);
    let glyph = palette.fg(MdLink, g.cwd);
    Some(Part {
        text: format!("{glyph} {}", palette.fg(Accent, &text)),
        compact: Some(format!("{glyph} {}", palette.fg(Accent, compact))),
        priority: 0,
    })
}

fn git_group(data: &FooterData, options: &FooterOptions, g: &Glyphs, palette: &Palette) -> String {
    let mut group = Vec::new();
    if options.git_branch {
        match &data.branch {
            Some(GitBranch::Detached) => {
                group.push(palette.fg(Warning, &format!("{} HEAD", g.git)));
            }
            Some(GitBranch::Named(branch)) => {
                if let Some(label) = cleaned(Some(branch)) {
                    group.push(palette.fg(
                        MdLink,
                        &format!("{} {}", g.git, truncate_to_width(&label, 20)),
                    ));
                }
            }
            None => {}
        }
    }
    if options.git_status {
        let git = &data.git;
        let mut counts: Vec<_> = [
            (git.conflicted, g.conflicted, Error),
            (git.deleted, g.deleted, Error),
            (git.modified, g.modified, Warning),
            (git.renamed, g.renamed, Warning),
            (git.staged, g.staged, Success),
            (git.untracked, g.untracked, Muted),
            (git.stashed, g.stashed, Muted),
        ]
        .into_iter()
        .filter(|&(n, _, _)| n > 0)
        .map(|(n, glyph, role)| palette.fg(role, &format!("{glyph}{n}")))
        .collect();
        match (git.ahead, git.behind) {
            (0, 0) => {}
            (ahead, 0) => counts.push(palette.fg(Success, &format!("{}{ahead}", g.ahead))),
            (0, behind) => counts.push(palette.fg(Warning, &format!("{}{behind}", g.behind))),
            (ahead, behind) => {
                counts.push(palette.fg(Warning, &format!("{}{ahead}/{behind}", g.diverged)))
            }
        }
        if !counts.is_empty() {
            group.push(format!(
                "{}{}{}",
                palette.fg(Dim, "["),
                counts.join(" "),
                palette.fg(Dim, "]")
            ));
        }
    }
    group.join(" ")
}

fn percentage(raw: Option<f64>) -> Option<f64> {
    raw.filter(|pct| pct.is_finite())
        .map(|pct| pct.clamp(0.0, 100.0))
}

fn context(
    data: &FooterData,
    g: &Glyphs,
    palette: &Palette,
    min_left: usize,
    width: usize,
) -> String {
    let pct = percentage(data.used_percentage);
    let n = pct.unwrap_or(0.0);
    let stress = if n >= 90.0 {
        Error
    } else if n >= 70.0 {
        Warning
    } else {
        Accent
    };
    let bar_stress = if n >= 80.0 {
        Error
    } else if n >= 50.0 {
        Warning
    } else {
        Success
    };
    let filled = ((n * 12.0) / 100.0).round().clamp(0.0, 12.0) as usize;
    let capacity = data.context_window_size;
    let used = pct.map_or_else(
        || "?".to_owned(),
        |n| format_count(((n * capacity as f64) / 100.0).round().max(0.0) as u64),
    );
    let icon = palette.fg(stress, g.context);
    let pct_styled = palette.fg(
        stress,
        &pct.map_or_else(|| "?".into(), |n| format!("{n:.1}%")),
    );
    let full = format!(
        "{icon} {}{} {pct_styled} {} {}",
        palette.fg(bar_stress, &g.bar_filled.repeat(filled)),
        palette.fg(Dim, &g.bar_empty.repeat(12 - filled)),
        palette.fg(Dim, "·"),
        palette.fg(Text, &format!("{used}/{}", format_count(capacity))),
    );
    if visible_width(&full) + min_left + usize::from(min_left > 0) > width {
        format!("{icon} {pct_styled}")
    } else {
        full
    }
}

fn parts_width(parts: &[Part]) -> usize {
    parts
        .iter()
        .map(|part| visible_width(&part.text))
        .sum::<usize>()
        + parts.len().saturating_sub(1)
}

fn first_row(
    data: &FooterData,
    options: &FooterOptions,
    palette: &Palette,
    mode: ResolvedIconMode,
    width: usize,
) -> String {
    let g = Glyphs::for_mode(mode);
    let mut parts = Vec::new();
    if options.cwd
        && let Some(cwd) = data.cwd.as_deref()
        && let Some(part) = cwd_part(cwd, data.home_dir.as_deref(), g, palette)
    {
        parts.push(part);
    }
    if options.conversation_title
        && let Some(title) = cleaned(data.conversation_title.as_deref())
    {
        parts.push(Part::new(
            format!(
                "{} {}",
                palette.fg(Dim, g.session),
                palette.fg(Text, &title)
            ),
            2,
        ));
    }
    let git = git_group(data, options, g, palette);
    if !git.is_empty() {
        parts.push(Part::new(git, 3));
    }
    if options.runtime
        && let Some(runtime) = &data.runtime
        && let Some(name) = cleaned(Some(&runtime.name))
    {
        let mut text = palette.fg(Success, runtime_symbol(&name, mode));
        for (value, role) in [(&runtime.version, Muted), (&runtime.framework, Dim)] {
            if let Some(value) = cleaned(value.as_deref()) {
                text.push(' ');
                text.push_str(&palette.fg(role, &value));
            }
        }
        parts.push(Part::new(text, 4));
    }

    let right = if options.context && data.context_window_size > 0 {
        let min_left = parts
            .first()
            .filter(|part| part.priority == 0)
            .map_or(0, |part| {
                visible_width(part.compact.as_deref().unwrap_or(&part.text))
            });
        context(data, g, palette, min_left, width)
    } else {
        String::new()
    };
    let left_budget = width.saturating_sub(visible_width(&right) + usize::from(!right.is_empty()));
    if parts_width(&parts) > left_budget {
        for part in &mut parts {
            if let Some(compact) = part.compact.take() {
                part.text = compact;
            }
        }
    }
    while parts.len() > 1 && parts_width(&parts) > left_budget {
        let (index, _) = parts
            .iter()
            .enumerate()
            .max_by_key(|(_, part)| part.priority)
            .unwrap();
        parts.remove(index);
    }
    let left = parts
        .into_iter()
        .map(|part| part.text)
        .collect::<Vec<_>>()
        .join(" ");
    align(&left, &right, width)
}

fn usage_stats(
    data: &FooterData,
    options: &FooterOptions,
    palette: &Palette,
    mode: ResolvedIconMode,
) -> String {
    let g = Glyphs::for_mode(mode);
    let mut stats = Vec::new();
    if options.tokens {
        for (count, glyph, role) in [
            (data.total_input_tokens, g.input, Accent),
            (data.total_output_tokens, g.output, Success),
        ] {
            if let Some(count) = count {
                stats.push(palette.fg(role, &format!("{glyph} {}", format_count(count))));
            }
        }
        if let Some(rate) = percentage(data.current_turn_cache_hit_rate) {
            let role = if rate < 30.0 {
                Error
            } else if rate < 70.0 {
                Warning
            } else {
                Success
            };
            stats.push(palette.fg(role, &format!("{} {rate:.1}%", g.cache_hit)));
        }
    }
    if options.cost
        && let Some(usd) = data.cost_usd.filter(|usd| usd.is_finite() && *usd >= 0.0)
    {
        let prefix = if mode == ResolvedIconMode::Nerd {
            format!("{} ", g.cost)
        } else {
            String::new()
        };
        stats.push(palette.fg(Warning, &format!("{prefix}${usd:.3}")));
    }
    stats.join(&format!(" {} ", palette.fg(Dim, "|")))
}

fn format_reset_duration(secs: i64) -> String {
    if secs >= 86_400 {
        let days = secs / 86_400;
        let hours = (secs % 86_400) / 3_600;
        if hours > 0 {
            format!("{days}d{hours}h")
        } else {
            format!("{days}d")
        }
    } else if secs >= 3_600 {
        let hours = secs / 3_600;
        let minutes = (secs % 3_600) / 60;
        if minutes > 0 {
            format!("{hours}h{minutes}m")
        } else {
            format!("{hours}h")
        }
    } else {
        format!("{}m", (secs / 60).max(1))
    }
}

fn quota_segment(
    group: QuotaGroup,
    entries: &[QuotaEntry],
    g: &Glyphs,
    palette: &Palette,
    show_resets: bool,
) -> String {
    let icon = match group {
        QuotaGroup::Gemini => g.quota_gemini,
        QuotaGroup::ThirdParty => g.quota_third_party,
        QuotaGroup::Other => g.quota_other,
    };
    let mut segment = palette.fg(Accent, icon);
    let mut count = 0;
    for entry in entries {
        let Some(label) = cleaned(Some(&entry.label)) else {
            continue;
        };
        count += 1;
        let fraction = entry.remaining_fraction;
        let pct = (fraction.clamp(0.0, 1.0) * 100.0).round() as u8;
        let role = if fraction > 0.40 {
            Success
        } else if fraction > 0.15 {
            Warning
        } else {
            Error
        };
        segment.push(' ');
        segment.push_str(&palette.fg(Dim, &label));
        segment.push(' ');
        segment.push_str(&palette.fg(role, &format!("{pct}%")));
        if show_resets && let Some(secs) = entry.reset_in_seconds.filter(|&secs| secs > 0) {
            segment.push_str(&palette.fg(Dim, &format!("({})", format_reset_duration(secs))));
        }
    }
    if count == 0 { String::new() } else { segment }
}

fn second_row(
    data: &FooterData,
    options: &FooterOptions,
    palette: &Palette,
    mode: ResolvedIconMode,
    width: usize,
) -> String {
    let g = Glyphs::for_mode(mode);
    let display_name = cleaned(data.model_name.as_deref()).unwrap_or_else(|| "no-model".to_owned());
    let mut label = palette.fg(Text, &display_name);
    if let Some(effort) = cleaned(data.model_effort.as_deref())
        && !effort.eq_ignore_ascii_case("off")
        && !display_name
            .to_lowercase()
            .contains(&format!("({})", effort.to_lowercase()))
    {
        label.push(' ');
        label.push_str(&palette.fg(Dim, &effort));
    }
    let mut model_parts = vec![palette.fg(MdLink, g.model), label.clone()];
    let quota = data
        .quota
        .as_ref()
        .filter(|quota| options.quota && !quota.entries.is_empty());
    let mut quota_index = None;
    if let Some(quota) = quota {
        let segment = quota_segment(quota.group, &quota.entries, g, palette, true);
        if !segment.is_empty() {
            quota_index = Some(model_parts.len());
            model_parts.push(segment);
        }
    }
    let mut badges = Vec::new();
    let cycle_mode = cleaned(data.cycle_mode.as_deref())
        .map(|mode| mode.to_ascii_lowercase())
        .filter(|mode| matches!(mode.as_str(), "plan" | "auto" | "accept-edits"));
    for (name, glyph, role) in [
        (
            data.tool_confirmation_pending.then_some("confirm"),
            g.stall,
            Warning,
        ),
        (cycle_mode.as_deref(), g.fast, Accent),
        (
            data.sandbox_enabled.then_some("sandbox"),
            g.do_not_pause,
            Warning,
        ),
    ] {
        if let Some(name) = name {
            model_parts.push(palette.fg(role, &format!("{glyph} {name}")));
            badges.push(palette.fg(role, glyph));
        }
    }
    let mut stats = usage_stats(data, options, palette, mode);
    let badges = badges.join(" ");
    let badges_width = visible_width(&badges);
    let reserved =
        width.min(badges_width + usize::from(!badges.is_empty()) + visible_width(&label).min(12));
    if visible_width(&stats) + reserved + 1 > width {
        stats = truncate_to_width(&stats, width.saturating_sub(reserved + 1));
    }
    let separator = palette.fg(Dim, " · ");
    let mut identity = model_parts.join(&separator);
    let stats_width = visible_width(&stats);
    let stats_gap = usize::from(stats_width > 0);
    let fits = |identity: &str| visible_width(identity) + stats_width + stats_gap <= width;
    if !fits(&identity)
        && let Some(idx) = quota_index
        && let Some(quota) = quota
    {
        if quota
            .entries
            .iter()
            .any(|entry| entry.reset_in_seconds.is_some_and(|secs| secs > 0))
        {
            model_parts[idx] = quota_segment(quota.group, &quota.entries, g, palette, false);
            identity = model_parts.join(&separator);
        }
        if !fits(&identity)
            && quota.entries.len() > 1
            && let Some(tightest) = quota
                .entries
                .iter()
                .filter(|entry| cleaned(Some(&entry.label)).is_some())
                .reduce(|a, b| {
                    if b.remaining_fraction < a.remaining_fraction {
                        b
                    } else {
                        a
                    }
                })
        {
            model_parts[idx] = quota_segment(
                quota.group,
                std::slice::from_ref(tightest),
                g,
                palette,
                true,
            );
            identity = model_parts.join(&separator);
            if !fits(&identity) && tightest.reset_in_seconds.is_some_and(|secs| secs > 0) {
                model_parts[idx] = quota_segment(
                    quota.group,
                    std::slice::from_ref(tightest),
                    g,
                    palette,
                    false,
                );
                identity = model_parts.join(&separator);
            }
        }
    }
    if !fits(&identity) {
        let badges_gap = usize::from(!badges.is_empty());
        identity = truncate_to_width(
            &label,
            width.saturating_sub(stats_width + badges_width + stats_gap + badges_gap),
        );
        if !badges.is_empty() {
            if visible_width(&identity) > 0 {
                identity.push(' ');
            }
            identity.push_str(&badges);
        }
    }
    align(&identity, &stats, width)
}

pub fn build_footer_lines(
    palette: &Palette,
    data: &FooterData,
    options: &FooterOptions,
    mode: ResolvedIconMode,
    width: usize,
) -> Vec<String> {
    if width == 0 {
        return Vec::new();
    }
    let width = width.min(MAX_TERMINAL_WIDTH);
    [
        first_row(data, options, palette, mode, width),
        second_row(data, options, palette, mode, width),
    ]
    .iter()
    .map(|line| truncate_to_width(line, width))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ColorScheme;

    #[test]
    fn cwd_part_shortens_windows_home_by_component() {
        let g = Glyphs::for_mode(ResolvedIconMode::Ascii);
        let palette = Palette::for_scheme(ColorScheme::Terminal);
        for (home, cwd, expected) in [
            (r"C:\Users\alice", r"C:\Users\alice", "~"),
            (r"C:\Users\alice", r"C:\Users\alice\repo", "~/repo"),
            (r"C:\Users\alice", r"C:\Users/alice\work\app", "~/work/app"),
            (r"C:\Users\alice", r"C:\Users\alice2", r"C:\Users\alice2"),
            (
                r"\\server\share\alice",
                r"\\server\share\alice\repo",
                "~/repo",
            ),
            (
                r"\\server\share\alice",
                "/server/share/alice",
                "/server/share/alice",
            ),
        ] {
            let part = cwd_part(cwd, Some(home), g, &palette).unwrap();
            assert_eq!(
                part.text,
                format!(
                    "{} {}",
                    palette.fg(MdLink, g.cwd),
                    palette.fg(Accent, expected)
                )
            );
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn cwd_part_preserves_unix_backslashes() {
        let g = Glyphs::for_mode(ResolvedIconMode::Ascii);
        let palette = Palette::for_scheme(ColorScheme::Terminal);
        let part = cwd_part(r"/home/alice/work\app", Some("/home/alice"), g, &palette).unwrap();
        assert_eq!(
            part.text,
            format!(
                "{} {}",
                palette.fg(MdLink, g.cwd),
                palette.fg(Accent, r"~/work\app")
            )
        );
    }

    #[test]
    fn alignment_right_wins_and_wide_left_cells_leave_padding() {
        assert_eq!(align("left", "right", 3), "rig");
        assert_eq!(align("界界", "x", 5), "界  x");
        assert_eq!(align("left", "", 2), "le");
    }

    #[test]
    fn quota_styles_thresholds_by_fraction_and_shows_positive_resets() {
        let palette = Palette::for_scheme(ColorScheme::Terminal);
        let g = Glyphs::for_mode(ResolvedIconMode::Ascii);
        for (fraction, role, pct, seconds, show_resets, countdown) in [
            (0.401, Success, "40%", Some(60), true, "(1m)"),
            (0.401, Success, "40%", Some(60), false, ""),
            (0.40, Warning, "40%", Some(4_320), true, "(1h12m)"),
            (0.151, Warning, "15%", Some(2_700), true, "(45m)"),
            (0.15, Error, "15%", Some(0), true, ""),
            (0.15, Error, "15%", Some(-1), true, ""),
            (0.15, Error, "15%", None, true, ""),
            (0.15, Error, "15%", Some(1), true, "(1m)"),
        ] {
            let entry = QuotaEntry {
                label: "5H".into(),
                remaining_fraction: fraction,
                reset_in_seconds: seconds,
            };
            let reset = if countdown.is_empty() {
                String::new()
            } else {
                palette.fg(Dim, countdown)
            };
            assert_eq!(
                quota_segment(QuotaGroup::Gemini, &[entry], g, &palette, show_resets),
                format!(
                    "{} {} {}{reset}",
                    palette.fg(Accent, "G"),
                    palette.fg(Dim, "5H"),
                    palette.fg(role, pct),
                )
            );
        }
    }

    #[test]
    fn formats_quota_reset_durations() {
        for (seconds, label) in [
            (514_800, "5d23h"),
            (172_859, "2d"),
            (4_320, "1h12m"),
            (7_200, "2h"),
            (2_700, "45m"),
            (1, "1m"),
        ] {
            assert_eq!(format_reset_duration(seconds), label);
        }
    }

    #[test]
    fn omits_disabled_segments_and_styles_nerd_usage() {
        let palette = Palette::for_scheme(ColorScheme::Terminal);
        let data = FooterData {
            cwd: Some("/work".into()),
            branch: Some(GitBranch::Named("main".into())),
            git: GitStatus {
                modified: 2,
                ..GitStatus::default()
            },
            context_window_size: 1_000,
            model_name: Some("Model".into()),
            model_effort: Some("high".into()),
            total_input_tokens: Some(900),
            cost_usd: Some(0.0),
            ..FooterData::default()
        };
        let options = FooterOptions {
            cwd: false,
            git_branch: false,
            git_status: false,
            context: false,
            tokens: false,
            ..FooterOptions::default()
        };
        let lines = build_footer_lines(&palette, &data, &options, ResolvedIconMode::Nerd, 80);
        assert_eq!(lines[0], "");
        assert!(lines[1].contains(&palette.fg(Dim, "high")));
        assert!(lines[1].ends_with(&palette.fg(Warning, "\u{F155} $0.000")));
    }
}
