use std::collections::BTreeMap;

use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct StatusLineInput {
    pub cwd: Option<String>,
    pub conversation_title: Option<String>,
    pub model: Option<ModelInfo>,
    pub workspace: Option<WorkspaceInfo>,
    pub context_window: Option<ContextWindow>,
    pub exceeds_200k_tokens: Option<bool>,
    pub agent_state: Option<String>,
    pub vcs: Option<VcsInfo>,
    pub cycle_mode: Option<String>,
    pub sandbox: Option<SandboxInfo>,
    pub tool_confirmation_pending: Option<bool>,
    pub terminal_width: Option<i64>,
    pub cost: Option<CostInfo>,
    #[serde(default, deserialize_with = "deserialize_quota")]
    pub quota: Option<BTreeMap<String, QuotaBucket>>,
}

impl StatusLineInput {
    pub fn active_dir(&self) -> Option<&str> {
        self.workspace
            .as_ref()
            .and_then(|workspace| workspace.current_dir.as_deref())
            .filter(|dir| !dir.is_empty())
            .or_else(|| self.cwd.as_deref().filter(|dir| !dir.is_empty()))
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ModelInfo {
    pub id: Option<String>,
    pub display_name: Option<String>,
    pub effort: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct WorkspaceInfo {
    pub current_dir: Option<String>,
    pub project_dir: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ContextWindow {
    pub total_input_tokens: Option<u64>,
    pub total_output_tokens: Option<u64>,
    pub context_window_size: Option<u64>,
    pub used_percentage: Option<f64>,
    pub remaining_percentage: Option<f64>,
    pub current_usage: Option<CurrentUsage>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct CurrentUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
    pub cache_read_input_tokens: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct VcsInfo {
    #[serde(rename = "type")]
    pub vcs_type: Option<String>,
    pub branch: Option<String>,
    pub dirty: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct SandboxInfo {
    pub enabled: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct CostInfo {
    pub total_usd: Option<f64>,
    pub subagent_usd: Option<f64>,
    pub estimated: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct QuotaBucket {
    pub remaining_fraction: Option<f64>,
    pub remaining_amount: Option<f64>,
    pub reset_time: Option<String>,
    pub reset_in_seconds: Option<i64>,
    pub disabled: Option<bool>,
}

fn deserialize_quota<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<BTreeMap<String, QuotaBucket>>, D::Error> {
    let serde_json::Value::Object(entries) = serde_json::Value::deserialize(deserializer)? else {
        return Ok(None);
    };
    let mut map = BTreeMap::new();
    for (id, value) in entries {
        let serde_json::Value::Object(fields) = value else {
            continue;
        };
        let bucket = QuotaBucket {
            remaining_fraction: fields.get("remaining_fraction").and_then(|v| v.as_f64()),
            remaining_amount: fields.get("remaining_amount").and_then(|v| v.as_f64()),
            reset_time: fields
                .get("reset_time")
                .and_then(|v| v.as_str())
                .map(str::to_owned),
            reset_in_seconds: fields.get("reset_in_seconds").and_then(|v| v.as_i64()),
            disabled: fields.get("disabled").and_then(|v| v.as_bool()),
        };
        map.insert(id, bucket);
    }
    Ok(Some(map))
}

pub fn parse_input(raw: &str) -> StatusLineInput {
    let raw = raw.trim();
    if raw.starts_with('{') {
        serde_json::from_str(raw).unwrap_or_default()
    } else {
        StatusLineInput::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_the_nonempty_active_directory() {
        for (raw, expected) in [
            (
                r#"{"cwd":"/home","workspace":{"current_dir":"/app"}}"#,
                Some("/app"),
            ),
            (
                r#"{"cwd":"/home","workspace":{"current_dir":""}}"#,
                Some("/home"),
            ),
            (r#"{"cwd":"","workspace":{"project_dir":"/app"}}"#, None),
        ] {
            assert_eq!(parse_input(raw).active_dir(), expected);
        }
    }

    #[test]
    fn defaults_on_unusable_payloads() {
        for raw in ["", "  ", "null", "{}", "{", r#"{"cwd":17}"#, r#"["/dir"]"#] {
            let input = parse_input(raw);
            assert!(input.active_dir().is_none());
            assert!(input.model.is_none());
        }
    }

    #[test]
    fn tolerates_null_and_malformed_quota_buckets_without_dropping_payload() {
        let raw = r#"{
            "cwd": "/repo",
            "conversation_title": "Keep Title",
            "quota": {
                "gemini-5h": null,
                "gemini-bad": {"remaining_fraction": "oops", "reset_in_seconds": 99999999999999999999},
                "gemini-weekly": {"remaining_fraction": 0.75, "reset_in_seconds": 3600}
            }
        }"#;
        let input = parse_input(raw);
        assert_eq!(input.active_dir(), Some("/repo"));
        assert_eq!(input.conversation_title.as_deref(), Some("Keep Title"));
        let quota = input.quota.unwrap();
        assert!(!quota.contains_key("gemini-5h"));
        assert!(quota["gemini-bad"].remaining_fraction.is_none());
        assert_eq!(quota["gemini-weekly"].remaining_fraction, Some(0.75));
        assert_eq!(quota["gemini-weekly"].reset_in_seconds, Some(3600));
    }
}
