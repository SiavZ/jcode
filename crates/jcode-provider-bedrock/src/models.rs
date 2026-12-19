// Purpose: Resolve geographic defaults, rank inference profiles and expose model capabilities, pricing and display IDs.
// Invariants: Preserve explicit routes, fail closed for unmapped Opus regions and hide foundation duplicates with a profile.
// Outbound module/file tree:
// crates/jcode-provider-bedrock/src/models.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-bedrock/src/models.rs
// ├── crates/jcode-provider-bedrock/src/catalog.rs
// ├── crates/jcode-provider-bedrock/src/default_model.rs
// ├── crates/jcode-provider-bedrock/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/provider.rs
// ├── crates/jcode-provider-bedrock/src/request.rs
// ├── crates/jcode-provider-bedrock/src/tests/inference.rs
// └── crates/jcode-provider-bedrock/src/tests/routes.rs
use super::*;

impl BedrockProvider {
    /// Resolve only the bare Opus default. Explicit profiles (including global)
    /// and application profile ARNs are user choices and are never rewritten.
    /// Keep this allowlist aligned with AWS's Opus 5.5 model card. Unknown and
    /// global-only regions fail closed rather than silently exporting data.
    // Canada is intentionally not mapped to US: that profile can leave Canada.
    // GovCloud is also left explicit rather than assuming commercial routing.
    #[cfg_attr(not(feature = "aws-sdk"), allow(dead_code))]
    pub(super) fn opus_default_route(model: &str, region: Option<&str>) -> Result<String> {
        if model != DEFAULT_MODEL {
            return Ok(model.to_string());
        }
        let prefix = match region {
            Some("eu-west-2") => return Ok(model.to_string()),
            Some("us-east-1" | "us-east-2" | "us-west-1" | "us-west-2") => "us",
            Some(
                "eu-central-1" | "eu-central-2" | "eu-north-1" | "eu-south-1" | "eu-south-2"
                | "eu-west-1" | "eu-west-3",
            ) => "eu",
            Some("ap-southeast-2" | "ap-southeast-4") => "au",
            Some("ap-northeast-1" | "ap-northeast-3") => "jp",
            _ => anyhow::bail!(
                "No geography-safe Claude Opus 5.5 default for Bedrock region {:?}. Choose an explicit inference profile with JCODE_BEDROCK_MODEL (global profiles allow worldwide routing), or choose a supported region.",
                region
            ),
        };
        Ok(format!("{prefix}.{DEFAULT_MODEL}"))
    }

    pub(super) fn normalize_model_id(model: &str) -> String {
        let mut value = model.trim().to_string();
        if let Some((_, tail)) = value.rsplit_once('/') {
            value = tail.to_string();
        }
        for prefix in ["us.", "eu.", "au.", "jp.", "apac.", "global."] {
            if let Some(stripped) = value.strip_prefix(prefix) {
                value = stripped.to_string();
                break;
            }
        }
        value
    }

    #[cfg(feature = "aws-sdk")]
    pub(super) fn foundation_model_id_from_arn(arn: &str) -> Option<String> {
        arn.rsplit_once("foundation-model/")
            .map(|(_, model)| model.trim())
            .filter(|model| !model.is_empty())
            .map(str::to_string)
    }

    fn inference_profile_id_from_arn(arn: &str) -> Option<String> {
        arn.rsplit_once("inference-profile/")
            .map(|(_, profile)| profile.trim())
            .filter(|profile| !profile.is_empty())
            .map(str::to_string)
    }

    pub(super) fn foundation_model_id_from_profile_id(profile_id: &str) -> Option<String> {
        let id = profile_id.trim();
        let id = Self::inference_profile_id_from_arn(id).unwrap_or_else(|| id.to_string());
        for prefix in ["us.", "eu.", "au.", "jp.", "apac.", "global."] {
            if let Some(model) = id.strip_prefix(prefix)
                && !model.is_empty()
            {
                return Some(model.to_string());
            }
        }
        None
    }

    fn region_profile_prefix() -> Option<&'static str> {
        let region = Self::configured_region()?;
        if region.starts_with("us-") {
            Some("us.")
        } else if region.starts_with("eu-") {
            Some("eu.")
        } else if region.starts_with("ap-") {
            Some("apac.")
        } else {
            None
        }
    }

    fn inference_profile_priority(profile_id: &str) -> u8 {
        let id = profile_id.trim().to_ascii_lowercase();
        if let Some(prefix) = Self::region_profile_prefix()
            && id.starts_with(prefix)
        {
            return 0;
        }
        if id.starts_with("us.") || id.starts_with("eu.") || id.starts_with("apac.") {
            1
        } else if id.starts_with("global.") {
            2
        } else {
            3
        }
    }

    pub(super) fn insert_preferred_profile_route(
        routes: &mut HashMap<String, String>,
        foundation_model: &str,
        profile_id: &str,
    ) {
        let foundation_model = foundation_model.trim();
        let profile_id = profile_id.trim();
        if foundation_model.is_empty() || profile_id.is_empty() {
            return;
        }
        let should_replace = routes
            .get(foundation_model)
            .map(|current| {
                Self::inference_profile_priority(profile_id)
                    < Self::inference_profile_priority(current)
            })
            .unwrap_or(true);
        if should_replace {
            routes.insert(foundation_model.to_string(), profile_id.to_string());
        }
    }

    pub(super) fn merge_profile_routes_from_profile_ids(
        routes: &mut HashMap<String, String>,
        profiles: impl IntoIterator<Item = impl AsRef<str>>,
    ) {
        for profile in profiles {
            let profile = profile.as_ref().trim();
            let Some(foundation_model) = Self::foundation_model_id_from_profile_id(profile) else {
                continue;
            };
            let profile_id =
                Self::inference_profile_id_from_arn(profile).unwrap_or_else(|| profile.to_string());
            Self::insert_preferred_profile_route(routes, &foundation_model, &profile_id);
        }
    }

    pub(super) fn profile_route_for_model(&self, model: &str) -> Option<String> {
        let model = model.trim();
        if model.is_empty() {
            return None;
        }

        // The new default must never inherit a cached global/foreign profile.
        if model == DEFAULT_MODEL {
            return Some(model.to_string());
        }

        if let Ok(routes) = self.inference_profile_routes.read()
            && let Some(route) = routes.get(model).cloned()
        {
            return Some(route);
        }

        if let Ok(profiles) = self.fetched_inference_profiles.read() {
            let mut derived = HashMap::new();
            Self::merge_profile_routes_from_profile_ids(&mut derived, profiles.iter());
            if let Some(route) = derived.get(model).cloned() {
                return Some(route);
            }
        }

        None
    }

    pub fn is_bedrock_model_id(model: &str) -> bool {
        let trimmed = model.trim();
        if trimmed.is_empty() {
            return false;
        }
        if trimmed.starts_with("arn:aws:bedrock:") {
            return true;
        }

        let id = Self::normalize_model_id(trimmed).to_ascii_lowercase();
        id.starts_with("anthropic.")
            || id.starts_with("amazon.")
            || id.starts_with("cohere.")
            || id.starts_with("ai21.")
            || id.starts_with("meta.")
            || id.starts_with("mistral.")
            || id.starts_with("stability.")
            || id.starts_with("writer.")
            || id.starts_with("deepseek.")
            || id.starts_with("openai.")
            || id.starts_with("qwen.")
            || id.starts_with("moonshot.")
            || id.starts_with("moonshotai.")
            || id.starts_with("minimax.")
            || id.starts_with("zai.")
            || id.starts_with("google.")
            || id.starts_with("nvidia.")
    }

    /// Whether this model's Converse runtime implements agent tool calls.
    pub fn model_supports_tools(model: &str) -> bool {
        Self::model_info(model).supports_tools
    }

    pub(super) fn model_info(model: &str) -> BedrockModelInfo {
        let id = Self::normalize_model_id(model).to_ascii_lowercase();
        if id == DEFAULT_MODEL {
            BedrockModelInfo {
                context_tokens: 1_000_000,
                max_output_tokens: 128_000,
                supports_tools: true,
                supports_vision: true,
                supports_reasoning: true,
                pricing: None,
            }
        } else if id.contains("claude-opus-4") || id.contains("claude-sonnet-4") {
            BedrockModelInfo {
                context_tokens: 200_000,
                max_output_tokens: 64_000,
                supports_tools: true,
                supports_vision: true,
                supports_reasoning: true,
                pricing: Some((3_000_000, 15_000_000)),
            }
        } else if id.contains("claude-3-7-sonnet") || id.contains("claude-3-5-sonnet") {
            BedrockModelInfo {
                context_tokens: 200_000,
                max_output_tokens: 8_192,
                supports_tools: true,
                supports_vision: true,
                supports_reasoning: id.contains("3-7"),
                pricing: Some((3_000_000, 15_000_000)),
            }
        } else if id.contains("claude-3-5-haiku") || id.contains("claude-3-haiku") {
            BedrockModelInfo {
                context_tokens: 200_000,
                max_output_tokens: 8_192,
                supports_tools: true,
                supports_vision: true,
                supports_reasoning: false,
                pricing: Some((800_000, 4_000_000)),
            }
        } else if id.contains("amazon.nova-pro") {
            BedrockModelInfo {
                context_tokens: 300_000,
                max_output_tokens: 5_120,
                supports_tools: true,
                supports_vision: true,
                supports_reasoning: false,
                pricing: Some((800_000, 3_200_000)),
            }
        } else if id.contains("amazon.nova-2-lite") || id.contains("amazon.nova-lite") {
            BedrockModelInfo {
                context_tokens: 300_000,
                max_output_tokens: 5_120,
                supports_tools: true,
                supports_vision: true,
                supports_reasoning: false,
                pricing: Some((60_000, 240_000)),
            }
        } else if id.contains("amazon.nova-micro") {
            BedrockModelInfo {
                context_tokens: 128_000,
                max_output_tokens: 5_120,
                supports_tools: true,
                supports_vision: false,
                supports_reasoning: false,
                pricing: Some((35_000, 140_000)),
            }
        } else if id.starts_with("deepseek.") {
            BedrockModelInfo {
                context_tokens: 128_000,
                max_output_tokens: DEFAULT_MAX_OUTPUT_TOKENS,
                supports_tools: false,
                supports_vision: false,
                supports_reasoning: true,
                pricing: None,
            }
        } else if id.contains("llama3-1-405b") || id.starts_with("meta.") {
            BedrockModelInfo {
                context_tokens: 128_000,
                max_output_tokens: 4_096,
                supports_tools: false,
                supports_vision: false,
                supports_reasoning: false,
                pricing: Some((5_320_000, 16_000_000)),
            }
        } else if id.starts_with("mistral.") {
            BedrockModelInfo {
                context_tokens: 128_000,
                max_output_tokens: 8_192,
                supports_tools: false,
                supports_vision: false,
                supports_reasoning: false,
                pricing: Some((4_000_000, 12_000_000)),
            }
        } else if id.starts_with("openai.")
            || id.starts_with("qwen.")
            || id.starts_with("moonshot.")
            || id.starts_with("moonshotai.")
            || id.starts_with("minimax.")
            || id.starts_with("zai.")
            || id.starts_with("google.")
            || id.starts_with("nvidia.")
            || id.starts_with("writer.")
        {
            BedrockModelInfo {
                context_tokens: DEFAULT_CONTEXT_LIMIT,
                max_output_tokens: DEFAULT_MAX_OUTPUT_TOKENS,
                supports_tools: false,
                supports_vision: false,
                supports_reasoning: id.contains("thinking")
                    || id.contains("reason")
                    || id.contains("gpt-oss"),
                pricing: None,
            }
        } else {
            BedrockModelInfo {
                context_tokens: DEFAULT_CONTEXT_LIMIT,
                max_output_tokens: DEFAULT_MAX_OUTPUT_TOKENS,
                supports_tools: false,
                supports_vision: false,
                supports_reasoning: false,
                pricing: None,
            }
        }
    }

    pub(super) fn route_pricing(model: &str) -> Option<RouteCheapnessEstimate> {
        let info = Self::model_info(model);
        info.pricing.map(|(input, output)| {
            RouteCheapnessEstimate::metered(
                RouteCostSource::Heuristic,
                RouteCostConfidence::Medium,
                input,
                output,
                None,
                Some("AWS Bedrock public on-demand pricing heuristic; verify for your region/account".to_string()),
            )
        })
    }

    pub(super) fn known_models() -> Vec<&'static str> {
        vec![
            DEFAULT_MODEL,
            "anthropic.claude-3-5-sonnet-20241022-v2:0",
            "anthropic.claude-3-5-haiku-20241022-v1:0",
            "anthropic.claude-3-7-sonnet-20250219-v1:0",
            "anthropic.claude-sonnet-4-20250514-v1:0",
            "anthropic.claude-opus-4-20250514-v1:0",
            "amazon.nova-pro-v1:0",
            "amazon.nova-lite-v1:0",
            "amazon.nova-micro-v1:0",
            "meta.llama3-1-405b-instruct-v1:0",
            "mistral.mistral-large-2407-v1:0",
        ]
    }

    pub(super) fn all_display_models(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut models = Vec::new();
        let inference_profile_routes = self
            .inference_profile_routes
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_else(|error| {
                jcode_logging::warn(&format!("Bedrock profile routes unavailable: {error}"));
                HashMap::new()
            });
        let should_hide_duplicate_foundation_model =
            |model: &str| model != DEFAULT_MODEL && inference_profile_routes.contains_key(model);
        for model in Self::known_models().into_iter().map(str::to_string) {
            if should_hide_duplicate_foundation_model(&model) {
                continue;
            }
            if seen.insert(model.clone()) {
                models.push(model);
            }
        }
        if let Ok(fetched) = self.fetched_models.read() {
            for model in fetched.iter() {
                if should_hide_duplicate_foundation_model(model) {
                    continue;
                }
                if seen.insert(model.clone()) {
                    models.push(model.clone());
                }
            }
        }
        if let Ok(profiles) = self.fetched_inference_profiles.read() {
            for profile in profiles.iter() {
                if seen.insert(profile.clone()) {
                    models.push(profile.clone());
                }
            }
        }
        models
    }
}
