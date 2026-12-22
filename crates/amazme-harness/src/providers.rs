//! Safe, redacted model provider configuration and stateless model catalog management.
//!
//! Reads and atomically updates Pi's local configuration directory (`~/.pi/agent/auth.json`,
//! `~/.pi/agent/models.json`, `~/.pi/agent/settings.json`) plus standard provider environment
//! variables without ever returning plaintext secrets to callers or UI state.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use amazme_core::{
    CoreError, CoreResult, ModelCatalogEntry, ProviderAuthKind, ProviderSummary,
    ProviderUpdateRequest, ThinkingLevel,
};
use serde_json::{Map, Value, json};
use uuid::Uuid;

struct BuiltinModelSpec {
    model_id: &'static str,
    display_name: &'static str,
    context_window: u64,
    supports_thinking: bool,
    thinking_levels: &'static [ThinkingLevel],
}

struct BuiltinProviderSpec {
    id: &'static str,
    display_name: &'static str,
    env_var: &'static str,
    models: &'static [BuiltinModelSpec],
}

const LEVELS_OFF_TO_XHIGH: &[ThinkingLevel] = &[
    ThinkingLevel::Off,
    ThinkingLevel::Low,
    ThinkingLevel::Medium,
    ThinkingLevel::High,
    ThinkingLevel::XHigh,
];

const LEVELS_OFF_TO_HIGH: &[ThinkingLevel] = &[
    ThinkingLevel::Off,
    ThinkingLevel::Low,
    ThinkingLevel::Medium,
    ThinkingLevel::High,
];

const LEVELS_MINIMAL_TO_HIGH: &[ThinkingLevel] = &[
    ThinkingLevel::Off,
    ThinkingLevel::Minimal,
    ThinkingLevel::Low,
    ThinkingLevel::Medium,
    ThinkingLevel::High,
];

const LEVELS_LOW_TO_HIGH: &[ThinkingLevel] = &[
    ThinkingLevel::Low,
    ThinkingLevel::Medium,
    ThinkingLevel::High,
];

const BUILTIN_PROVIDERS: &[BuiltinProviderSpec] = &[
    BuiltinProviderSpec {
        id: "anthropic",
        display_name: "Anthropic",
        env_var: "ANTHROPIC_API_KEY",
        models: &[
            BuiltinModelSpec {
                model_id: "claude-sonnet-4-5",
                display_name: "Claude Sonnet 4.5",
                context_window: 200_000,
                supports_thinking: true,
                thinking_levels: LEVELS_OFF_TO_XHIGH,
            },
            BuiltinModelSpec {
                model_id: "claude-opus-4-5",
                display_name: "Claude Opus 4.5",
                context_window: 200_000,
                supports_thinking: true,
                thinking_levels: LEVELS_OFF_TO_XHIGH,
            },
            BuiltinModelSpec {
                model_id: "claude-sonnet-4",
                display_name: "Claude Sonnet 4",
                context_window: 200_000,
                supports_thinking: true,
                thinking_levels: LEVELS_OFF_TO_HIGH,
            },
            BuiltinModelSpec {
                model_id: "claude-haiku-4-5",
                display_name: "Claude Haiku 4.5",
                context_window: 200_000,
                supports_thinking: true,
                thinking_levels: LEVELS_OFF_TO_HIGH,
            },
        ],
    },
    BuiltinProviderSpec {
        id: "openai",
        display_name: "OpenAI",
        env_var: "OPENAI_API_KEY",
        models: &[
            BuiltinModelSpec {
                model_id: "gpt-5",
                display_name: "GPT-5",
                context_window: 200_000,
                supports_thinking: true,
                thinking_levels: LEVELS_MINIMAL_TO_HIGH,
            },
            BuiltinModelSpec {
                model_id: "gpt-5-mini",
                display_name: "GPT-5 mini",
                context_window: 200_000,
                supports_thinking: true,
                thinking_levels: LEVELS_MINIMAL_TO_HIGH,
            },
            BuiltinModelSpec {
                model_id: "o3",
                display_name: "o3",
                context_window: 200_000,
                supports_thinking: true,
                thinking_levels: LEVELS_LOW_TO_HIGH,
            },
            BuiltinModelSpec {
                model_id: "gpt-4.1",
                display_name: "GPT-4.1",
                context_window: 1_000_000,
                supports_thinking: false,
                thinking_levels: &[],
            },
        ],
    },
    BuiltinProviderSpec {
        id: "google",
        display_name: "Google Gemini",
        env_var: "GEMINI_API_KEY",
        models: &[
            BuiltinModelSpec {
                model_id: "gemini-2.5-pro",
                display_name: "Gemini 2.5 Pro",
                context_window: 1_048_576,
                supports_thinking: true,
                thinking_levels: LEVELS_OFF_TO_HIGH,
            },
            BuiltinModelSpec {
                model_id: "gemini-2.5-flash",
                display_name: "Gemini 2.5 Flash",
                context_window: 1_048_576,
                supports_thinking: true,
                thinking_levels: LEVELS_OFF_TO_HIGH,
            },
        ],
    },
    BuiltinProviderSpec {
        id: "deepseek",
        display_name: "DeepSeek",
        env_var: "DEEPSEEK_API_KEY",
        models: &[
            BuiltinModelSpec {
                model_id: "deepseek-reasoner",
                display_name: "DeepSeek Reasoner",
                context_window: 128_000,
                supports_thinking: true,
                thinking_levels: LEVELS_LOW_TO_HIGH,
            },
            BuiltinModelSpec {
                model_id: "deepseek-chat",
                display_name: "DeepSeek Chat",
                context_window: 128_000,
                supports_thinking: false,
                thinking_levels: &[],
            },
        ],
    },
    BuiltinProviderSpec {
        id: "openrouter",
        display_name: "OpenRouter",
        env_var: "OPENROUTER_API_KEY",
        models: &[
            BuiltinModelSpec {
                model_id: "anthropic/claude-sonnet-4.5",
                display_name: "Claude Sonnet 4.5 (OpenRouter)",
                context_window: 200_000,
                supports_thinking: true,
                thinking_levels: LEVELS_OFF_TO_HIGH,
            },
            BuiltinModelSpec {
                model_id: "openai/gpt-5",
                display_name: "GPT-5 (OpenRouter)",
                context_window: 200_000,
                supports_thinking: true,
                thinking_levels: LEVELS_OFF_TO_HIGH,
            },
        ],
    },
    BuiltinProviderSpec {
        id: "xai",
        display_name: "xAI",
        env_var: "XAI_API_KEY",
        models: &[
            BuiltinModelSpec {
                model_id: "grok-4",
                display_name: "Grok 4",
                context_window: 256_000,
                supports_thinking: true,
                thinking_levels: LEVELS_OFF_TO_HIGH,
            },
            BuiltinModelSpec {
                model_id: "grok-3",
                display_name: "Grok 3",
                context_window: 131_072,
                supports_thinking: false,
                thinking_levels: &[],
            },
        ],
    },
    BuiltinProviderSpec {
        id: "groq",
        display_name: "Groq",
        env_var: "GROQ_API_KEY",
        models: &[
            BuiltinModelSpec {
                model_id: "llama-3.3-70b-versatile",
                display_name: "Llama 3.3 70B",
                context_window: 128_000,
                supports_thinking: false,
                thinking_levels: &[],
            },
            BuiltinModelSpec {
                model_id: "qwen/qwen3-32b",
                display_name: "Qwen3 32B",
                context_window: 131_072,
                supports_thinking: true,
                thinking_levels: LEVELS_OFF_TO_HIGH,
            },
        ],
    },
];

/// Resolve Pi's default agent configuration directory (`$PI_CODING_AGENT_DIR` or `~/.pi/agent`).
pub fn default_pi_agent_dir() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("PI_CODING_AGENT_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    dirs::home_dir().map(|home| home.join(".pi").join("agent"))
}

/// Mask a secret API key into a non-sensitive hint (e.g. `sk-...a1b2`).
///
/// Short secrets (< 10 characters) are fully redacted as `****` so no material portion leaks.
pub fn mask_secret(secret: &str) -> String {
    let trimmed = secret.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() < 10 {
        return "****".to_owned();
    }
    let prefix: String = chars[..3].iter().collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{prefix}...{suffix}")
}

/// Inspect Pi local configuration (`auth.json`, `models.json`, `settings.json`) and standard
/// environment variables to produce non-sensitive [`ProviderSummary`] entries.
///
/// Never echoes plaintext API keys; `masked_secret` only contains redacted hints such as
/// `sk-...a1b2`, `env:OPENAI_API_KEY`, or `OAuth`.
pub fn load_provider_summaries(pi_agent_dir: Option<&Path>) -> Vec<ProviderSummary> {
    load_provider_summaries_with_env(pi_agent_dir, |var| std::env::var(var).ok())
}

/// Atomically update or clear a provider's API key in `auth.json` and/or custom `baseUrl`
/// in `models.json` using same-directory temp file + `0600` + `sync_all` + `rename`.
pub fn update_provider_config(
    pi_agent_dir: Option<&Path>,
    update: &ProviderUpdateRequest,
) -> CoreResult<ProviderSummary> {
    let provider_id = normalize_provider_id(&update.provider_id)?;
    let dir = resolve_target_dir(pi_agent_dir)?;
    fs::create_dir_all(&dir)?;

    // 1. Update or clear credentials in `auth.json` when requested.
    if update.clear_api_key || update.api_key.is_some() {
        let auth_path = dir.join("auth.json");
        let mut root = read_json_object_or_empty(&auth_path)?;

        if update.clear_api_key {
            root.remove(&provider_id);
        } else if let Some(raw_key) = &update.api_key {
            let key = raw_key.trim();
            if key.is_empty() {
                return Err(CoreError::InvalidArgument(
                    "api_key cannot be empty; set clear_api_key to remove credentials".to_owned(),
                ));
            }
            root.insert(
                provider_id.clone(),
                json!({
                    "type": "api_key",
                    "key": key,
                }),
            );
        }

        let payload = serde_json::to_vec_pretty(&Value::Object(root))?;
        atomic_write_private(&auth_path, &payload)?;
    }

    // 2. Update or clear custom `baseUrl` in `models.json` when requested.
    if let Some(raw_url) = &update.base_url {
        let trimmed_url = raw_url.trim();
        if !trimmed_url.is_empty()
            && !trimmed_url.starts_with("http://")
            && !trimmed_url.starts_with("https://")
        {
            return Err(CoreError::InvalidArgument(format!(
                "provider base_url must start with http:// or https://: `{trimmed_url}`"
            )));
        }

        let models_path = dir.join("models.json");
        if trimmed_url.is_empty() && !models_path.exists() {
            // Nothing to clear; avoid creating an empty `models.json` unnecessarily.
        } else {
            let mut root = read_json_object_or_empty(&models_path)?;
            let providers_val = root
                .entry("providers".to_owned())
                .or_insert_with(|| Value::Object(Map::new()));
            if !providers_val.is_object() {
                *providers_val = Value::Object(Map::new());
            }
            if let Some(providers_obj) = providers_val.as_object_mut() {
                if trimmed_url.is_empty() {
                    if let Some(entry_obj) = providers_obj
                        .get_mut(&provider_id)
                        .and_then(Value::as_object_mut)
                    {
                        entry_obj.remove("baseUrl");
                        entry_obj.remove("base_url");
                        if entry_obj.is_empty() {
                            providers_obj.remove(&provider_id);
                        }
                    }
                } else {
                    let entry_val = providers_obj
                        .entry(provider_id.clone())
                        .or_insert_with(|| Value::Object(Map::new()));
                    if !entry_val.is_object() {
                        *entry_val = Value::Object(Map::new());
                    }
                    if let Some(entry_obj) = entry_val.as_object_mut() {
                        entry_obj
                            .insert("baseUrl".to_owned(), Value::String(trimmed_url.to_owned()));
                        entry_obj.remove("base_url");
                    }
                }
            }

            let payload = serde_json::to_vec_pretty(&Value::Object(root))?;
            atomic_write_private(&models_path, &payload)?;
        }
    }

    let summaries = load_provider_summaries(Some(&dir));
    if let Some(summary) = summaries.into_iter().find(|s| s.id == provider_id) {
        Ok(summary)
    } else {
        Ok(ProviderSummary {
            id: provider_id.clone(),
            display_name: default_display_name(&provider_id),
            auth_kind: ProviderAuthKind::None,
            configured: false,
            masked_secret: None,
            base_url: None,
            model_count: 0,
            source: "default".to_owned(),
        })
    }
}

/// Build a stateless model catalog usable before creating any live harness session.
///
/// Merges custom models defined in local `models.json` with common models for all configured
/// providers (plus `settings.json` default provider/model when present), deduplicated by
/// `(provider, model_id)`.
pub fn load_stateless_model_catalog(pi_agent_dir: Option<&Path>) -> Vec<ModelCatalogEntry> {
    load_stateless_model_catalog_with_env(pi_agent_dir, |var| std::env::var(var).ok())
}

fn load_provider_summaries_with_env<F>(
    pi_agent_dir: Option<&Path>,
    env_lookup: F,
) -> Vec<ProviderSummary>
where
    F: Fn(&str) -> Option<String>,
{
    let dir = pi_agent_dir
        .map(Path::to_path_buf)
        .or_else(default_pi_agent_dir);

    let auth_map = dir
        .as_deref()
        .map(|d| read_json_object_tolerant(&d.join("auth.json")))
        .unwrap_or_default();
    let models_info = dir
        .as_deref()
        .map(|d| parse_models_json(&d.join("models.json")))
        .unwrap_or_default();

    let mut ordered_ids: Vec<String> = BUILTIN_PROVIDERS
        .iter()
        .map(|spec| spec.id.to_owned())
        .collect();
    let mut seen_ids: HashSet<String> = ordered_ids.iter().cloned().collect();

    for key in auth_map.keys() {
        if seen_ids.insert(key.clone()) {
            ordered_ids.push(key.clone());
        }
    }
    for key in models_info.keys() {
        if seen_ids.insert(key.clone()) {
            ordered_ids.push(key.clone());
        }
    }

    let mut summaries = Vec::with_capacity(ordered_ids.len());
    for id in ordered_ids {
        let builtin = find_builtin_provider(&id);
        let display_name = builtin
            .map(|b| b.display_name.to_owned())
            .unwrap_or_else(|| default_display_name(&id));

        let (auth_kind, configured, masked_secret, mut source) =
            resolve_provider_auth(&id, builtin, auth_map.get(&id), &env_lookup);

        let model_cfg = models_info.get(&id);
        let base_url = model_cfg.and_then(|cfg| cfg.base_url.clone());

        if source == "default" && model_cfg.is_some() {
            source = "pi-models".to_owned();
        }

        // Count unique models contributed by models.json and built-in catalog for this provider.
        let mut unique_models: HashSet<String> = HashSet::new();
        if let Some(cfg) = model_cfg {
            for m in &cfg.models {
                unique_models.insert(m.model_id.clone());
            }
        }
        if let Some(spec) = builtin {
            for m in spec.models {
                unique_models.insert(m.model_id.to_owned());
            }
        }

        summaries.push(ProviderSummary {
            id,
            display_name,
            auth_kind,
            configured,
            masked_secret,
            base_url,
            model_count: unique_models.len(),
            source,
        });
    }

    summaries
}

fn load_stateless_model_catalog_with_env<F>(
    pi_agent_dir: Option<&Path>,
    env_lookup: F,
) -> Vec<ModelCatalogEntry>
where
    F: Fn(&str) -> Option<String>,
{
    let dir = pi_agent_dir
        .map(Path::to_path_buf)
        .or_else(default_pi_agent_dir);

    let summaries = load_provider_summaries_with_env(dir.as_deref(), env_lookup);
    let models_info = dir
        .as_deref()
        .map(|d| parse_models_json(&d.join("models.json")))
        .unwrap_or_default();
    let settings = dir
        .as_deref()
        .map(|d| read_json_object_tolerant(&d.join("settings.json")))
        .unwrap_or_default();

    let mut catalog: Vec<ModelCatalogEntry> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();

    // 1. Custom models explicitly defined in local `models.json` take precedence.
    for (provider_id, cfg) in &models_info {
        for entry in &cfg.models {
            if seen.insert((provider_id.clone(), entry.model_id.clone())) {
                catalog.push(entry.clone());
            }
        }
    }

    // 2. Common model definitions for every configured provider.
    for summary in &summaries {
        if !summary.configured {
            continue;
        }
        if let Some(spec) = find_builtin_provider(&summary.id) {
            for model in spec.models {
                if seen.insert((summary.id.clone(), model.model_id.to_owned())) {
                    catalog.push(ModelCatalogEntry {
                        provider: summary.id.clone(),
                        model_id: model.model_id.to_owned(),
                        display_name: model.display_name.to_owned(),
                        context_window: Some(model.context_window),
                        supports_thinking: model.supports_thinking,
                        thinking_levels: model.thinking_levels.to_vec(),
                    });
                }
            }
        }
    }

    // 3. Include Pi `settings.json` defaultProvider/defaultModel if configured and not yet present.
    if let (Some(def_provider), Some(def_model)) = (
        settings
            .get("defaultProvider")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        settings
            .get("defaultModel")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        let provider_configured = summaries
            .iter()
            .any(|s| s.id == def_provider && s.configured)
            || models_info.contains_key(def_provider);
        if provider_configured && seen.insert((def_provider.to_owned(), def_model.to_owned())) {
            catalog.push(ModelCatalogEntry {
                provider: def_provider.to_owned(),
                model_id: def_model.to_owned(),
                display_name: def_model.to_owned(),
                context_window: None,
                supports_thinking: false,
                thinking_levels: Vec::new(),
            });
        }
    }

    catalog
}

fn resolve_provider_auth<F>(
    provider_id: &str,
    builtin: Option<&BuiltinProviderSpec>,
    auth_entry: Option<&Value>,
    env_lookup: &F,
) -> (ProviderAuthKind, bool, Option<String>, String)
where
    F: Fn(&str) -> Option<String>,
{
    if let Some(entry) = auth_entry {
        if let Some(raw_str) = entry.as_str() {
            let trimmed = raw_str.trim();
            if !trimmed.is_empty() {
                return (
                    ProviderAuthKind::ApiKey,
                    true,
                    Some(mask_secret(trimmed)),
                    "pi-auth".to_owned(),
                );
            }
        } else if let Some(obj) = entry.as_object() {
            let entry_type = obj.get("type").and_then(Value::as_str).unwrap_or("");
            if entry_type.eq_ignore_ascii_case("oauth")
                || obj.get("access").and_then(Value::as_str).is_some()
                || obj.get("refresh").and_then(Value::as_str).is_some()
            {
                let has_token = obj
                    .get("access")
                    .or_else(|| obj.get("refresh"))
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty());
                if has_token {
                    return (
                        ProviderAuthKind::OAuth,
                        true,
                        Some("OAuth".to_owned()),
                        "pi-auth".to_owned(),
                    );
                }
            }
            if let Some(key) = obj
                .get("key")
                .or_else(|| obj.get("apiKey"))
                .or_else(|| obj.get("api_key"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return (
                    ProviderAuthKind::ApiKey,
                    true,
                    Some(mask_secret(key)),
                    "pi-auth".to_owned(),
                );
            }
        }
    }

    let env_var = builtin.map(|b| b.env_var).or_else(|| {
        if provider_id.eq_ignore_ascii_case("gemini") {
            Some("GEMINI_API_KEY")
        } else {
            None
        }
    });
    if let Some(var_name) = env_var
        && let Some(val) = env_lookup(var_name)
        && !val.trim().is_empty()
    {
        return (
            ProviderAuthKind::EnvVar,
            true,
            Some(format!("env:{var_name}")),
            "env".to_owned(),
        );
    }

    (ProviderAuthKind::None, false, None, "default".to_owned())
}

#[derive(Debug, Default)]
struct ParsedProviderModels {
    base_url: Option<String>,
    models: Vec<ModelCatalogEntry>,
}

fn parse_models_json(path: &Path) -> BTreeMap<String, ParsedProviderModels> {
    let root = read_json_object_tolerant(path);
    let Some(providers) = root.get("providers").and_then(Value::as_object) else {
        return BTreeMap::new();
    };

    let mut result = BTreeMap::new();
    for (provider_id, provider_val) in providers {
        let Some(obj) = provider_val.as_object() else {
            continue;
        };
        let base_url = obj
            .get("baseUrl")
            .or_else(|| obj.get("base_url"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let mut models = Vec::new();
        if let Some(arr) = obj.get("models").and_then(Value::as_array) {
            for item in arr {
                if let Some(entry) = parse_model_entry(provider_id, item) {
                    models.push(entry);
                }
            }
        }

        result.insert(
            provider_id.clone(),
            ParsedProviderModels { base_url, models },
        );
    }

    result
}

pub(crate) fn parse_model_entry(default_provider: &str, item: &Value) -> Option<ModelCatalogEntry> {
    let model_id = item
        .get("id")
        .or_else(|| item.get("modelId"))
        .or_else(|| item.get("model_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_owned();

    let provider = item
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_provider)
        .to_owned();

    let display_name = item
        .get("name")
        .or_else(|| item.get("displayName"))
        .or_else(|| item.get("display_name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&model_id)
        .to_owned();

    let context_window = item
        .get("contextWindow")
        .or_else(|| item.get("context_window"))
        .and_then(Value::as_u64);

    let mut thinking_levels: Vec<ThinkingLevel> = item
        .get("thinkingLevels")
        .or_else(|| item.get("thinking_levels"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .filter_map(parse_thinking_level_strict)
                .collect()
        })
        .unwrap_or_default();

    let supports_thinking = item
        .get("reasoning")
        .or_else(|| item.get("supportsThinking"))
        .or_else(|| item.get("supports_thinking"))
        .and_then(Value::as_bool)
        .unwrap_or(!thinking_levels.is_empty());

    if supports_thinking && thinking_levels.is_empty() {
        thinking_levels = LEVELS_OFF_TO_HIGH.to_vec();
    }

    Some(ModelCatalogEntry {
        provider,
        model_id,
        display_name,
        context_window,
        supports_thinking,
        thinking_levels,
    })
}

pub(crate) fn parse_thinking_level_strict(raw: &str) -> Option<ThinkingLevel> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" | "none" => Some(ThinkingLevel::Off),
        "minimal" | "min" => Some(ThinkingLevel::Minimal),
        "low" => Some(ThinkingLevel::Low),
        "medium" | "med" => Some(ThinkingLevel::Medium),
        "high" => Some(ThinkingLevel::High),
        "xhigh" | "max" | "very_high" => Some(ThinkingLevel::XHigh),
        _ => None,
    }
}

fn find_builtin_provider(id: &str) -> Option<&'static BuiltinProviderSpec> {
    let lower = id.to_ascii_lowercase();
    BUILTIN_PROVIDERS
        .iter()
        .find(|spec| spec.id == lower || (spec.id == "google" && lower == "gemini"))
}

fn default_display_name(id: &str) -> String {
    id.split(['-', '_'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn normalize_provider_id(raw: &str) -> CoreResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.chars().any(char::is_control)
    {
        return Err(CoreError::InvalidArgument(format!(
            "invalid provider_id: `{raw}`"
        )));
    }
    Ok(trimmed.to_owned())
}

fn resolve_target_dir(pi_agent_dir: Option<&Path>) -> CoreResult<PathBuf> {
    pi_agent_dir
        .map(Path::to_path_buf)
        .or_else(default_pi_agent_dir)
        .ok_or_else(|| {
            CoreError::InvalidArgument("unable to resolve Pi agent config directory".to_owned())
        })
}

fn read_json_object_tolerant(path: &Path) -> Map<String, Value> {
    let Ok(bytes) = fs::read(path) else {
        return Map::new();
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

fn read_json_object_or_empty(path: &Path) -> CoreResult<Map<String, Value>> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(err) => return Err(CoreError::Io(err)),
    };
    let value: Value = serde_json::from_slice(&bytes)?;
    match value {
        Value::Object(map) => Ok(map),
        _ => Err(CoreError::Protocol(format!(
            "expected JSON object in `{}`",
            path.display()
        ))),
    }
}

/// Atomically persist sensitive JSON config via same-directory temp file + `0600` + `sync_all` + `rename`.
fn atomic_write_private(path: &Path, payload: &[u8]) -> CoreResult<()> {
    let parent = path.parent().ok_or_else(|| {
        CoreError::InvalidArgument(format!("path has no parent directory: {}", path.display()))
    })?;
    fs::create_dir_all(parent)?;

    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("config.json");
    let tmp_path = parent.join(format!(".{file_name}.{}.tmp", Uuid::new_v4()));

    if let Err(err) = write_private_temp_file(&tmp_path, payload) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(CoreError::Io(err));
    }

    #[cfg(unix)]
    if let Ok(dir) = fs::File::open(parent) {
        let _ = dir.sync_all();
    }

    Ok(())
}

fn write_private_temp_file(tmp_path: &Path, payload: &[u8]) -> CoreResult<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }

    let mut file = options.open(tmp_path)?;
    file.write_all(payload)?;
    file.sync_all()?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!("amazme-prov-{label}-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn mask_secret_redacts_both_normal_and_short_keys() {
        assert_eq!(mask_secret("sk-proj-1234567890a1b2"), "sk-...a1b2");
        assert_eq!(mask_secret("short"), "****");
        assert_eq!(mask_secret("123456789"), "****");
    }

    #[test]
    fn load_provider_summaries_never_leaks_plaintext_and_detects_auth_kinds() {
        let dir = TempDirGuard::new("redaction");
        let secret_key = "sk-ant-super-secret-token-9876";
        fs::write(
            dir.path().join("auth.json"),
            serde_json::to_string_pretty(&json!({
                "anthropic": { "type": "api_key", "key": secret_key },
                "xai": { "type": "oauth", "access": "oauth-secret-access", "refresh": "oauth-refresh" }
            }))
            .unwrap(),
        )
        .unwrap();
        fs::write(
            dir.path().join("models.json"),
            serde_json::to_string_pretty(&json!({
                "providers": {
                    "anthropic": {
                        "baseUrl": "https://proxy.example.com/anthropic"
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let summaries = load_provider_summaries_with_env(Some(dir.path()), |var| {
            if var == "OPENAI_API_KEY" {
                Some("sk-openai-env-never-echo-me".to_owned())
            } else {
                None
            }
        });

        let serialized = serde_json::to_string(&summaries).unwrap();
        assert!(!serialized.contains(secret_key));
        assert!(!serialized.contains("oauth-secret-access"));
        assert!(!serialized.contains("sk-openai-env-never-echo-me"));

        let anthropic = summaries.iter().find(|p| p.id == "anthropic").unwrap();
        assert!(anthropic.configured);
        assert_eq!(anthropic.auth_kind, ProviderAuthKind::ApiKey);
        assert_eq!(anthropic.masked_secret.as_deref(), Some("sk-...9876"));
        assert_eq!(
            anthropic.base_url.as_deref(),
            Some("https://proxy.example.com/anthropic")
        );

        let xai = summaries.iter().find(|p| p.id == "xai").unwrap();
        assert!(xai.configured);
        assert_eq!(xai.auth_kind, ProviderAuthKind::OAuth);
        assert_eq!(xai.masked_secret.as_deref(), Some("OAuth"));

        let openai = summaries.iter().find(|p| p.id == "openai").unwrap();
        assert!(openai.configured);
        assert_eq!(openai.auth_kind, ProviderAuthKind::EnvVar);
        assert_eq!(openai.masked_secret.as_deref(), Some("env:OPENAI_API_KEY"));

        let groq = summaries.iter().find(|p| p.id == "groq").unwrap();
        assert!(!groq.configured);
        assert_eq!(groq.auth_kind, ProviderAuthKind::None);
        assert_eq!(groq.masked_secret, None);
    }

    #[test]
    fn update_provider_config_writes_atomically_with_0600_and_supports_clear() {
        let dir = TempDirGuard::new("update");

        // 1. Save API key and custom base_url for deepseek.
        let updated = update_provider_config(
            Some(dir.path()),
            &ProviderUpdateRequest {
                provider_id: "deepseek".to_owned(),
                api_key: Some("sk-deepseek-secret-abcd".to_owned()),
                clear_api_key: false,
                base_url: Some("https://api.deepseek.example/v1".to_owned()),
            },
        )
        .expect("update deepseek config");

        assert!(updated.configured);
        assert_eq!(updated.auth_kind, ProviderAuthKind::ApiKey);
        assert_eq!(updated.masked_secret.as_deref(), Some("sk-...abcd"));
        assert_eq!(
            updated.base_url.as_deref(),
            Some("https://api.deepseek.example/v1")
        );

        let auth_path = dir.path().join("auth.json");
        let models_path = dir.path().join("models.json");
        assert!(auth_path.exists());
        assert!(models_path.exists());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let auth_mode = fs::metadata(&auth_path).unwrap().permissions().mode() & 0o777;
            let models_mode = fs::metadata(&models_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(auth_mode, 0o600);
            assert_eq!(models_mode, 0o600);
        }

        // Verify no leftover temp files remain.
        let temp_files: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(temp_files.is_empty());

        // 2. Clear API key and base_url while preserving unrelated provider entries.
        update_provider_config(
            Some(dir.path()),
            &ProviderUpdateRequest {
                provider_id: "openai".to_owned(),
                api_key: Some("sk-openai-keep-me-1234".to_owned()),
                clear_api_key: false,
                base_url: None,
            },
        )
        .expect("add openai");

        let cleared = update_provider_config(
            Some(dir.path()),
            &ProviderUpdateRequest {
                provider_id: "deepseek".to_owned(),
                api_key: None,
                clear_api_key: true,
                base_url: Some(String::new()),
            },
        )
        .expect("clear deepseek");

        assert_eq!(cleared.base_url, None);
        let auth_raw: Value =
            serde_json::from_str(&fs::read_to_string(&auth_path).unwrap()).unwrap();
        assert!(auth_raw.get("deepseek").is_none());
        assert!(auth_raw.get("openai").is_some());

        // 3. Passing empty base_url when models.json does not exist yet must not create an empty file.
        let fresh_dir = TempDirGuard::new("update-no-models");
        update_provider_config(
            Some(fresh_dir.path()),
            &ProviderUpdateRequest {
                provider_id: "openai".to_owned(),
                api_key: Some("sk-openai-only-9999".to_owned()),
                clear_api_key: false,
                base_url: Some(String::new()),
            },
        )
        .expect("save api key with empty base_url");
        assert!(fresh_dir.path().join("auth.json").exists());
        assert!(!fresh_dir.path().join("models.json").exists());
    }

    #[test]
    fn load_stateless_model_catalog_merges_models_json_and_configured_providers() {
        let dir = TempDirGuard::new("catalog");
        fs::write(
            dir.path().join("auth.json"),
            serde_json::to_string_pretty(&json!({
                "deepseek": { "type": "api_key", "key": "sk-deepseek-key-4321" }
            }))
            .unwrap(),
        )
        .unwrap();
        fs::write(
            dir.path().join("models.json"),
            serde_json::to_string_pretty(&json!({
                "providers": {
                    "local-vllm": {
                        "baseUrl": "http://127.0.0.1:8000/v1",
                        "models": [
                            {
                                "id": "qwen2.5-coder-32b",
                                "name": "Qwen 2.5 Coder 32B",
                                "contextWindow": 65536,
                                "reasoning": true,
                                "thinkingLevels": ["off", "low", "high"]
                            }
                        ]
                    },
                    "deepseek": {
                        "models": [
                            {
                                "id": "deepseek-reasoner",
                                "name": "DeepSeek R1 Custom",
                                "contextWindow": 131072,
                                "reasoning": true
                            }
                        ]
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();
        fs::write(
            dir.path().join("settings.json"),
            serde_json::to_string_pretty(&json!({
                "defaultProvider": "deepseek",
                "defaultModel": "deepseek-v3-special"
            }))
            .unwrap(),
        )
        .unwrap();

        let catalog = load_stateless_model_catalog_with_env(Some(dir.path()), |_| None);

        // Local custom model included with parsed thinking levels.
        let local = catalog
            .iter()
            .find(|m| m.provider == "local-vllm" && m.model_id == "qwen2.5-coder-32b")
            .expect("custom local model");
        assert_eq!(local.display_name, "Qwen 2.5 Coder 32B");
        assert_eq!(local.context_window, Some(65_536));
        assert!(local.supports_thinking);
        assert_eq!(
            local.thinking_levels,
            vec![ThinkingLevel::Off, ThinkingLevel::Low, ThinkingLevel::High]
        );

        // models.json override takes precedence over built-in deepseek-reasoner (no duplicate).
        let reasoners: Vec<_> = catalog
            .iter()
            .filter(|m| m.provider == "deepseek" && m.model_id == "deepseek-reasoner")
            .collect();
        assert_eq!(reasoners.len(), 1);
        assert_eq!(reasoners[0].display_name, "DeepSeek R1 Custom");

        // Built-in deepseek-chat also included because deepseek is configured.
        assert!(
            catalog
                .iter()
                .any(|m| m.provider == "deepseek" && m.model_id == "deepseek-chat")
        );

        // settings.json default model included for configured provider.
        assert!(
            catalog
                .iter()
                .any(|m| m.provider == "deepseek" && m.model_id == "deepseek-v3-special")
        );

        // Unconfigured provider's built-in models are NOT included.
        assert!(!catalog.iter().any(|m| m.provider == "groq"));
    }
}
