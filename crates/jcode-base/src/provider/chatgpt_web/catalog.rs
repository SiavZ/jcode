// Purpose: Decode picker observations and model catalogs into labeled models and upstream reasoning options.
// Invariants: Validate model labels, preserve per-effort context limits and exclude routes known to fail in temporary chat.
// Outbound module/file tree:
// crates/jcode-base/src/provider/chatgpt_web/catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/chatgpt_web/catalog.rs
// └── crates/jcode-base/src/provider/chatgpt_web.rs
use super::*;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatGptWebModel {
    pub model: String,
    pub label: String,
    pub available: bool,
    pub detail: String,
    pub expected_upstream_models: Vec<String>,
    /// ChatGPT's own model slug, sent in the request body. Present for routes
    /// discovered from the account catalog; picker-only routes have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    /// Context window reported by ChatGPT for this model, in tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<usize>,
    /// ChatGPT's built-in tools for this model (search, canvas, ...). Shown
    /// for information; jcode's web transport tells the model not to use them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub image_input: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatGptWebReasoningOption {
    pub value: String,
    pub label: String,
    pub available: bool,
    /// ChatGPT's own `thinking_effort` value for this choice, sent in the
    /// request body. Absent for picker-only choices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    /// Context window of the model this choice runs on. Instant and thinking
    /// variants of one family differ (e.g. 52K vs 262K).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<usize>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Snapshot {
    pub(super) version: u32,
    pub(super) observed_at: u64,
    pub(super) models: Vec<ChatGptWebModel>,
    pub(super) reasoning: BTreeMap<String, Vec<ChatGptWebReasoningOption>>,
    /// Most recent failed refresh. It annotates, but never erases, the last
    /// successful observation: every browser turn re-verifies the exact model
    /// and Power choice in the page before sending anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) last_refresh_error: Option<String>,
}

/// Explicit response-slug whitelist. Labels are not API dataset slugs.
/// No response dataset slugs have been observed for this UI yet.
pub fn accepted_upstream_models_for_label(_label: &str) -> Vec<String> {
    Vec::new()
}

#[derive(Deserialize)]
struct Discovery {
    models: Vec<ObservedModel>,
}
#[derive(Deserialize)]
struct ObservedModel {
    label: String,
    available: bool,
    detail: String,
    reasoning_options: Vec<ChatGptWebReasoningOption>,
}

pub(super) fn reasoning_value(label: &str) -> Option<&'static str> {
    match label {
        "Instant" => Some("none"),
        "Medium" => Some("medium"),
        "High" => Some("high"),
        "Extra High" => Some("xhigh"),
        "Pro" => Some("max"),
        _ => None,
    }
}

pub(super) fn parse_discovery(value: serde_json::Value) -> Result<Snapshot> {
    let discovery: Discovery = serde_json::from_value(value)?;
    let mut snapshot = Snapshot {
        version: 1,
        observed_at: now_secs(),
        ..Default::default()
    };
    let mut seen = std::collections::BTreeSet::new();
    for observed in discovery.models {
        let model = jcode_provider_core::normalize_chatgpt_web_model_label(&observed.label)
            .ok_or_else(|| anyhow::anyhow!("Unsafe ChatGPT picker label: {:?}", observed.label))?;
        anyhow::ensure!(
            seen.insert(model.clone()),
            "Duplicate ChatGPT model ID: {model}"
        );
        anyhow::ensure!(
            observed.detail.len() <= 4096,
            "ChatGPT picker detail too long"
        );
        let mut efforts = std::collections::BTreeSet::new();
        let mut options = observed.reasoning_options;
        for option in &mut options {
            anyhow::ensure!(
                reasoning_value(&option.label) == Some(option.value.as_str()),
                "Unmapped ChatGPT reasoning label/value: {:?}/{:?}",
                option.label,
                option.value
            );
            anyhow::ensure!(
                efforts.insert(option.value.clone()),
                "Duplicate reasoning choice for {model}"
            );
            option.available &= observed.available;
        }
        snapshot.reasoning.insert(model.clone(), options);
        snapshot.models.push(ChatGptWebModel {
            model,
            expected_upstream_models: accepted_upstream_models_for_label(&observed.label),
            label: observed.label,
            available: observed.available,
            detail: observed.detail,
            slug: None,
            context_tokens: None,
            capabilities: Vec::new(),
            image_input: false,
        });
    }
    Ok(snapshot)
}

/// Converts the account catalog from `/backend-api/models` into routes. Each
/// picker family (ChatGPT's "versions") becomes one route whose effort ladder
/// spans its presets: Instant (the instant model), every thinking level the
/// thinking model accepts, and Pro. Standalone models with their own context
/// (the minis) become their own routes. Work-mode `-wm` models are skipped:
/// a live probe showed ChatGPT silently serves them as the default model.
pub(super) fn parse_catalog(value: serde_json::Value) -> Result<Snapshot> {
    #[derive(Deserialize)]
    struct Catalog {
        versions: Vec<Version>,
        models: Vec<CatalogModel>,
    }
    #[derive(Deserialize)]
    struct Version {
        title: String,
        presets: Vec<Preset>,
    }
    #[derive(Deserialize)]
    struct Preset {
        slug: String,
        effort: Option<String>,
        lane: String,
    }
    #[derive(Deserialize, Clone)]
    struct CatalogModel {
        slug: String,
        title: String,
        #[serde(rename = "reasoningType")]
        reasoning_type: String,
        #[serde(rename = "contextTokens")]
        context_tokens: Option<usize>,
        #[serde(rename = "workMode")]
        work_mode: bool,
        efforts: Vec<CatalogEffort>,
        tools: Vec<String>,
        #[serde(rename = "imageInput")]
        image_input: bool,
    }
    #[derive(Deserialize, Clone)]
    struct CatalogEffort {
        value: String,
    }

    let catalog: Catalog = serde_json::from_value(value)?;
    let by_slug: BTreeMap<&str, &CatalogModel> = catalog
        .models
        .iter()
        .map(|m| (m.slug.as_str(), m))
        .collect();
    let safe_slug = |slug: &str| {
        !slug.is_empty()
            && slug.len() <= 64
            && slug
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
    };
    let capabilities = |model: &CatalogModel| {
        model
            .tools
            .iter()
            .filter_map(|tool| match tool.as_str() {
                "search" => Some("web search"),
                "canvas" => Some("canvas"),
                "image_gen_tool_enabled" => Some("image generation"),
                "tools" | "tools2" => Some("code execution"),
                _ => None,
            })
            .map(str::to_string)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
    };

    let mut snapshot = Snapshot {
        version: 1,
        observed_at: now_secs(),
        ..Default::default()
    };
    let mut used_slugs = std::collections::BTreeSet::new();
    let push = |snapshot: &mut Snapshot,
                label: String,
                model: &CatalogModel,
                options: Vec<ChatGptWebReasoningOption>,
                detail: String|
     -> Result<()> {
        let Some(route) = jcode_provider_core::normalize_chatgpt_web_model_label(&label) else {
            anyhow::bail!("Unsafe ChatGPT model title: {label:?}");
        };
        if snapshot.models.iter().any(|m| m.model == route) {
            return Ok(());
        }
        let detail = model_detail(&detail, &options);
        snapshot.reasoning.insert(route.clone(), options);
        snapshot.models.push(ChatGptWebModel {
            model: route,
            expected_upstream_models: accepted_upstream_models_for_label(&label),
            label,
            available: true,
            detail,
            slug: Some(model.slug.clone()),
            context_tokens: model.context_tokens,
            capabilities: capabilities(model),
            image_input: model.image_input,
        });
        Ok(())
    };

    // Picker families: one route, the full preset ladder as efforts.
    for version in &catalog.versions {
        let mut options = Vec::new();
        let mut anchor: Option<&CatalogModel> = None;
        let mut thinking: Option<&CatalogModel> = None;
        for preset in &version.presets {
            let Some(model) = by_slug.get(preset.slug.as_str()).copied() else {
                continue;
            };
            if !safe_slug(&model.slug) || model.work_mode {
                continue;
            }
            used_slugs.insert(model.slug.clone());
            match preset.lane.as_str() {
                "instant" => options.push(
                    effort_option("none", "Instant", &model.slug, None)
                        .with_context(model.context_tokens),
                ),
                "thinking" => {
                    thinking = Some(model);
                    anchor.get_or_insert(model);
                }
                "pro" => {
                    let upstream = model.efforts.first().map(|e| e.value.clone());
                    options.push(
                        effort_option("max", "Pro", &model.slug, upstream)
                            .with_context(model.context_tokens),
                    );
                }
                _ => {}
            }
            let _ = &preset.effort;
        }
        // Every thinking level the thinking model accepts, not only the
        // levels the picker happens to show.
        if let Some(model) = thinking {
            for effort in &model.efforts {
                if let Some((value, label)) = thinking_level(&effort.value) {
                    options.push(
                        effort_option(value, label, &model.slug, Some(effort.value.clone()))
                            .with_context(model.context_tokens),
                    );
                }
            }
        }
        options.sort_by_key(|option| effort_rank(&option.value));
        options.dedup_by(|a, b| a.value == b.value);
        let anchor = anchor.or_else(|| {
            version
                .presets
                .iter()
                .find_map(|p| by_slug.get(p.slug.as_str()).copied())
        });
        let (Some(anchor), false) = (anchor, options.is_empty()) else {
            continue;
        };
        push(
            &mut snapshot,
            version.title.clone(),
            anchor,
            options,
            String::new(),
        )?;
    }

    // Standalone models the picker groups hide (minis). Skip auto routers,
    // work-mode models, and anything already covered by a family.
    for model in &catalog.models {
        if used_slugs.contains(&model.slug)
            || model.work_mode
            || model.reasoning_type == "auto"
            || model.reasoning_type == "pro"
            || !safe_slug(&model.slug)
            || TEMPORARY_CHAT_FAILURES.contains(&model.slug.as_str())
        {
            continue;
        }
        let suffix = match (
            model.slug.ends_with("-t-mini"),
            model.slug.ends_with("-mini"),
        ) {
            (true, _) => " Thinking mini",
            (false, true) => " mini",
            _ => "",
        };
        if suffix.is_empty() && !model.slug.contains("mini") {
            // Instant/thinking variants of a family are reached through its
            // effort ladder, not as separate routes.
            continue;
        }
        let label = if model.title.to_ascii_lowercase().contains("mini") {
            model.title.clone()
        } else {
            format!("{}{suffix}", model.title)
        };
        let options = if model.reasoning_type == "reasoning" {
            vec![
                effort_option("medium", "Thinking", &model.slug, None)
                    .with_context(model.context_tokens),
            ]
        } else {
            vec![
                effort_option("none", "Instant", &model.slug, None)
                    .with_context(model.context_tokens),
            ]
        };
        push(
            &mut snapshot,
            label,
            model,
            options,
            format!("ChatGPT model {}", model.slug),
        )?;
    }
    anyhow::ensure!(
        !snapshot.models.is_empty(),
        "ChatGPT catalog contained no usable models"
    );
    Ok(snapshot)
}

/// One picker line: the context window range across the route's levels.
/// ChatGPT's own tools (search, code, canvas) and image input are not
/// listed: jcode turns are text only and tell the model not to use them,
/// since they run in ChatGPT's sandbox rather than on the user's machine.
fn model_detail(prefix: &str, options: &[ChatGptWebReasoningOption]) -> String {
    let short = |tokens: usize| {
        if tokens >= 1000 {
            format!("{}K", tokens / 1000)
        } else {
            tokens.to_string()
        }
    };
    let contexts: Vec<usize> = options.iter().filter_map(|o| o.context_tokens).collect();
    let mut parts = Vec::new();
    if !prefix.is_empty() {
        parts.push(prefix.to_string());
    }
    match (contexts.iter().min(), contexts.iter().max()) {
        (Some(min), Some(max)) if min == max => parts.push(format!("{} context", short(*min))),
        (Some(min), Some(max)) => parts.push(format!("{}-{} context", short(*min), short(*max))),
        _ => {}
    }
    if options.iter().any(|o| o.label == "Pro") {
        parts.push("Pro runs in the background".to_string());
    }
    parts.join(" · ")
}

/// Catalog models the server rejects in a Temporary Chat (every jcode turn
/// is one), observed 2026-10-15: `research` answers HTTP 500, and
/// `gpt-5-3-mini` ends every turn with "Error in message stream".
const TEMPORARY_CHAT_FAILURES: &[&str] = &["research", "gpt-5-3-mini"];

/// jcode effort value and label for a ChatGPT `thinking_effort`.
fn thinking_level(upstream: &str) -> Option<(&'static str, &'static str)> {
    match upstream {
        "min" => Some(("low", "Light")),
        "standard" => Some(("medium", "Medium")),
        "extended" => Some(("high", "High")),
        "max" => Some(("xhigh", "Extra High")),
        _ => None,
    }
}

fn effort_rank(value: &str) -> usize {
    ["none", "low", "medium", "high", "xhigh", "max"]
        .iter()
        .position(|v| *v == value)
        .unwrap_or(usize::MAX)
}

/// An effort choice that maps to an exact model slug and thinking level.
/// `slug` is stored in `upstream` as `slug` or `slug:thinking_effort`.
fn effort_option(
    value: &str,
    label: &str,
    slug: &str,
    thinking_effort: Option<String>,
) -> ChatGptWebReasoningOption {
    ChatGptWebReasoningOption {
        value: value.to_string(),
        label: label.to_string(),
        available: true,
        upstream: Some(match thinking_effort {
            Some(effort) => format!("{slug}:{effort}"),
            None => slug.to_string(),
        }),
        context_tokens: None,
    }
}

impl ChatGptWebReasoningOption {
    fn with_context(mut self, tokens: Option<usize>) -> Self {
        self.context_tokens = tokens;
        self
    }
}

pub(super) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
