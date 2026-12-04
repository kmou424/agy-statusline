//! Core library for rendering a custom Antigravity CLI (`agy`) status line.

pub mod icons;
pub mod input;
pub mod layout;
pub mod probes;
pub mod text;
pub mod theme;
pub mod title;

pub use title::{render_title, render_title_from_input};

use std::{env, ffi::OsString, path::Path, thread, time::Duration};

use icons::{IconMode, ResolvedIconMode};
use input::{CurrentUsage, StatusLineInput, parse_input};
use layout::{
    ActiveQuota, FooterData, FooterOptions, MAX_TERMINAL_WIDTH, QuotaEntry, QuotaGroup,
    build_footer_lines,
};
use probes::{GitBranch, GitStatus, RuntimeInfo, git_from_vcs, probe_git, probe_runtime};
use theme::{Palette, load_agy_color_scheme};

fn resolve_home_dir_with(
    is_windows: bool,
    get_env: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let non_empty = |name| get_env(name).filter(|value| !value.is_empty());
    if is_windows && let Some(home) = non_empty("USERPROFILE") {
        return Some(home);
    }
    non_empty("HOME")
}

fn home_dir() -> Option<String> {
    resolve_home_dir_with(cfg!(windows), |name| env::var(name).ok())
}

pub(crate) fn home_dir_os() -> Option<OsString> {
    let non_empty = |name| env::var_os(name).filter(|value| !value.is_empty());
    if cfg!(windows)
        && let Some(home) = non_empty("USERPROFILE")
    {
        return Some(home);
    }
    non_empty("HOME")
}

/// Renders a status line from a raw JSON payload received on `stdin`.
#[must_use]
pub fn render_statusline(raw: &str) -> String {
    let input = parse_input(raw);
    if input.terminal_width.is_some_and(|width| width <= 0) {
        return String::new();
    }
    let palette = Palette::for_scheme(load_agy_color_scheme());
    let mode = IconMode::Auto.resolve();
    let home = home_dir();
    let dir = input.active_dir().map(Path::new).filter(|dir| dir.is_dir());
    let (git, runtime) = dir
        .map(|dir| {
            thread::scope(|scope| {
                let git =
                    scope.spawn(|| probe_git(dir, input.vcs.as_ref(), Duration::from_millis(200)));
                let runtime = probe_runtime(dir, Duration::from_millis(150));
                (git.join().unwrap(), runtime)
            })
        })
        .unwrap_or_default();
    render_from_input(
        &input,
        &FooterOptions::default(),
        &palette,
        mode,
        home.as_deref(),
        git,
        runtime,
    )
}

/// Renders a parsed payload using only caller-supplied environment and probe results.
#[must_use]
pub fn render_from_input(
    input: &StatusLineInput,
    options: &FooterOptions,
    palette: &Palette,
    mode: ResolvedIconMode,
    home_dir: Option<&str>,
    git: Option<(Option<GitBranch>, GitStatus)>,
    runtime: Option<RuntimeInfo>,
) -> String {
    let context = input.context_window.as_ref();
    let model = input.model.as_ref();
    let (branch, git) = git
        .or_else(|| git_from_vcs(input.vcs.as_ref()))
        .unwrap_or_default();
    let data = FooterData {
        cwd: input.active_dir().map(str::to_owned),
        home_dir: home_dir.map(str::to_owned),
        conversation_title: input.conversation_title.clone(),
        branch,
        git,
        runtime,
        context_window_size: context
            .and_then(|ctx| ctx.context_window_size)
            .unwrap_or_default(),
        used_percentage: context.and_then(|ctx| ctx.used_percentage),
        model_name: model.and_then(|model| {
            [&model.display_name, &model.id]
                .into_iter()
                .filter_map(|name| name.as_deref().map(text::clean))
                .find(|name| !name.is_empty())
        }),
        model_effort: model.and_then(|model| model.effort.clone()),
        quota: active_quota(input),
        cycle_mode: input.cycle_mode.clone(),
        sandbox_enabled: input
            .sandbox
            .as_ref()
            .and_then(|sandbox| sandbox.enabled)
            .unwrap_or_default(),
        tool_confirmation_pending: input.tool_confirmation_pending.unwrap_or_default(),
        total_input_tokens: context.and_then(|ctx| ctx.total_input_tokens),
        total_output_tokens: context.and_then(|ctx| ctx.total_output_tokens),
        current_turn_cache_hit_rate: context
            .and_then(|ctx| ctx.current_usage.as_ref())
            .and_then(cache_hit_rate),
        cost_usd: input.cost.as_ref().and_then(|cost| cost.total_usd),
    };
    let width = usize::try_from(input.terminal_width.unwrap_or(80).max(0))
        .unwrap_or(MAX_TERMINAL_WIDTH)
        .min(MAX_TERMINAL_WIDTH);
    build_footer_lines(palette, &data, options, mode, width).join("\n")
}

fn active_quota(input: &StatusLineInput) -> Option<ActiveQuota> {
    let quota = input.quota.as_ref()?;
    let preferred = if input.model.as_ref().is_some_and(|model| {
        [&model.display_name, &model.id]
            .into_iter()
            .flatten()
            .any(|name| {
                let name = name.to_lowercase();
                ["claude", "gpt", "openai", "anthropic"]
                    .iter()
                    .any(|provider| name.contains(provider))
            })
    }) {
        QuotaGroup::ThirdParty
    } else {
        QuotaGroup::Gemini
    };

    let (mut gemini, mut third_party, mut other) = (Vec::new(), Vec::new(), Vec::new());
    for (id, bucket) in quota {
        let Some(fraction) = bucket
            .remaining_fraction
            .filter(|f| f.is_finite() && bucket.disabled != Some(true))
        else {
            continue;
        };
        let id = text::clean(id).to_lowercase();
        let (entries, suffix) = if let Some(suffix) = id.strip_prefix("gemini-") {
            (&mut gemini, suffix)
        } else if let Some(suffix) = id.strip_prefix("3p-") {
            (&mut third_party, suffix)
        } else {
            let suffix = match id.rsplit_once('-') {
                Some((_, s @ ("5h" | "weekly"))) => s,
                _ => id.as_str(),
            };
            (&mut other, suffix)
        };
        let (rank, label) = match suffix {
            "" => continue,
            "5h" => (0, "5H".into()),
            "weekly" => (1, "7D".into()),
            suffix => (2, suffix.to_ascii_uppercase()),
        };
        entries.push((
            rank,
            QuotaEntry {
                label,
                remaining_fraction: fraction.clamp(0.0, 1.0),
                reset_in_seconds: bucket.reset_in_seconds,
            },
        ));
    }

    let (group, mut entries) = [
        (QuotaGroup::Gemini, gemini),
        (QuotaGroup::ThirdParty, third_party),
        (QuotaGroup::Other, other),
    ]
    .into_iter()
    .filter(|(_, entries)| !entries.is_empty())
    .min_by_key(|(group, _)| *group != preferred)?;
    entries.sort_by(|(rank_a, a), (rank_b, b)| (rank_a, &a.label).cmp(&(rank_b, &b.label)));
    Some(ActiveQuota {
        group,
        entries: entries.into_iter().map(|(_, entry)| entry).collect(),
    })
}

fn cache_hit_rate(usage: &CurrentUsage) -> Option<f64> {
    let read = usage.cache_read_input_tokens.unwrap_or(0) as f64;
    let prompt_input = usage.input_tokens.unwrap_or(0) as f64
        + usage.cache_creation_input_tokens.unwrap_or(0) as f64
        + read;
    (prompt_input > 0.0).then(|| 100.0 * read / prompt_input)
}

#[cfg(test)]
mod tests {
    use super::resolve_home_dir_with;

    #[test]
    fn windows_home_prefers_userprofile_and_falls_back_to_home() {
        for (profile, home, expected) in [
            (
                Some(r"C:\Users\alice"),
                Some("/home/alice"),
                Some(r"C:\Users\alice"),
            ),
            (None, Some("/home/alice"), Some("/home/alice")),
            (Some(""), Some("/home/alice"), Some("/home/alice")),
            (Some(""), Some(""), None),
            (None, None, None),
        ] {
            let resolved = resolve_home_dir_with(true, |name| {
                match name {
                    "USERPROFILE" => profile,
                    "HOME" => home,
                    _ => panic!("unexpected variable: {name}"),
                }
                .map(str::to_owned)
            });
            assert_eq!(resolved.as_deref(), expected);
        }
    }

    #[test]
    fn unix_home_reads_only_non_empty_home() {
        for (home, expected) in [
            (Some("/home/alice"), Some("/home/alice")),
            (Some(""), None),
            (None, None),
        ] {
            let resolved = resolve_home_dir_with(false, |name| {
                assert_eq!(name, "HOME");
                home.map(str::to_owned)
            });
            assert_eq!(resolved.as_deref(), expected);
        }
    }
}
