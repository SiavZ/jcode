// Purpose: Normalize tool parameters with learned dialect quirks and turn provider failures into retry or diagnostic decisions.
// Invariants: Retry only on newly learned droppable constructs, refuse destructive stripping and pass unrelated failures through.
// Outbound module/file tree:
// crates/jcode-schema-dialect/src/lib.rs
// ├── crates/jcode-schema-dialect/src/conformance.rs
// ├── crates/jcode-schema-dialect/src/dialect.rs
// ├── crates/jcode-schema-dialect/src/keyword.rs
// ├── crates/jcode-schema-dialect/src/quirks.rs
// ├── crates/jcode-schema-dialect/src/registry.rs
// ├── crates/jcode-schema-dialect/src/rejection.rs
// ├── crates/jcode-schema-dialect/src/tests.rs
// ├── external: serde_json [runtime]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-schema-dialect/src/lib.rs
// ├── crates/jcode-app-core/src/tool/communicate_schema_tests.rs
// ├── crates/jcode-app-core/src/tool/edit_tests.rs
// ├── crates/jcode-app-core/src/tool/tests_part_05.rs
// ├── crates/jcode-provider-anthropic/src/lib_tool_schema.rs
// ├── crates/jcode-provider-antigravity/src/lib.rs
// ├── crates/jcode-provider-copilot/src/lib.rs
// ├── crates/jcode-provider-core/src/openai_schema.rs
// ├── crates/jcode-provider-gemini-runtime/src/generate.rs
// ├── crates/jcode-provider-gemini-runtime/tests/every_provider_sends_clean_schemas.rs
// ├── crates/jcode-provider-gemini-runtime/tests/mcp_schema_end_to_end.rs
// ├── crates/jcode-provider-gemini/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl.rs
// ├── crates/jcode-provider-openrouter/src/request.rs
// ├── crates/jcode-schema-dialect/src/tests.rs
// └── crates/jcode-schema-dialect/tests/recovery_coverage.rs
#![deny(unsafe_code)]
//! Provider JSON Schema compatibility, as a system rather than a patch queue.
//!
//! # The recurring bug
//!
//! jcode sends its entire tool array on every request. Providers each accept a
//! different subset of JSON Schema, so a single construct emitted by one MCP
//! server does not degrade one tool: it 400s every turn and takes the provider
//! offline. Issues #446, #495, #543, #655, #687, #711, #713 and #754 are all
//! this same bug with a different keyword, and each was fixed by appending that
//! keyword to a hand-written per-provider deny-list.
//!
//! A deny-list only contains what has already broken for a user, so that loop
//! cannot converge. This crate replaces it with three layers:
//!
//! 1. **Prevention** ([`registry`], [`dialect`]) - each provider declares the
//!    subset it *accepts*. Unknown constructs are dropped instead of forwarded,
//!    so a keyword nobody has seen yet is inert rather than fatal.
//! 2. **Recovery** ([`rejection`]) - when a provider rejects something anyway,
//!    its error text is parsed into the offending keyword so the turn can be
//!    retried without it, instead of failing in front of the user.
//! 3. **Memory** ([`quirks`]) - the learned rejection is persisted, so it costs
//!    one wasted round trip ever, not one per request, and the fix propagates
//!    without waiting for a jcode release.
//!
//! # Adding a provider
//!
//! Add a [`dialect::DialectSpec`] to [`registry`] listing the keywords it is
//! observed to accept, then call [`normalize`] where tools are built. Do not
//! write a new recursion: [`dialect::apply`] handles keyword classification,
//! and a bug fixed there is fixed for every provider at once.

pub mod conformance;
pub mod dialect;
pub mod keyword;
pub mod quirks;
pub mod registry;
pub mod rejection;

pub use conformance::{
    ConformanceError, must_not_contain_unsupported_constructs, must_preserve_meaning,
    untyped_properties,
};
pub use dialect::{DialectSpec, DialectTransforms, LearnedQuirks};
pub use keyword::{KeywordRole, keyword_role};
pub use rejection::{SchemaRejection, classify, is_schema_error};

use serde_json::Value;

/// Normalize a tool-parameter schema for `spec`, applying anything already
/// learned about that provider. This is the entry point provider crates use.
pub fn normalize(schema: &Value, spec: &DialectSpec) -> Value {
    let learned = quirks::learned_for(spec.id);
    if learned.is_empty() {
        dialect::apply(schema, spec)
    } else {
        dialect::apply_with_quirks(schema, spec, &learned)
    }
}

/// What a caller should do after a provider rejected a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecoveryAction {
    /// Not a schema problem; handle the error normally.
    NotSchemaRelated,
    /// A schema rejection naming something new. The tool schemas have been
    /// re-normalized to exclude it, so retrying the request should succeed.
    RetryWithoutConstruct {
        /// Human-readable description for the log line.
        description: String,
    },
    /// A schema rejection that retrying cannot fix, either because it names
    /// something jcode already strips or because it names nothing actionable.
    /// The message explains what to add to the dialect.
    Unrecoverable { hint: String },
}

/// Classify a provider failure and, when it is a learnable schema rejection,
/// record it so the next [`normalize`] call strips it.
///
/// Returns [`RecoveryAction::RetryWithoutConstruct`] at most once per distinct
/// construct per dialect, which is what bounds the retry loop: a second
/// rejection naming the same keyword reports as unrecoverable instead of
/// retrying forever.
pub fn recover_from_error(message: &str, spec: &DialectSpec) -> RecoveryAction {
    let Some(rejection) = rejection::classify(message) else {
        if rejection::is_schema_error(message) {
            return RecoveryAction::Unrecoverable {
                hint: format!(
                    "provider `{}` rejected the tool schemas but did not name the construct; \
                     the raw error is the only diagnostic available",
                    spec.id
                ),
            };
        }
        return RecoveryAction::NotSchemaRelated;
    };

    let mut learned_something = false;
    let mut described = Vec::new();

    // Learn every keyword the response named, not just the first. A Gemini 400
    // reports one `fieldViolations` entry per bad keyword, so learning them one
    // per turn would burn a failed request for each (observed live: a single
    // response naming both `dependentRequired` and `unevaluatedItems`).
    for keyword in &rejection.keywords {
        let keyword = keyword.as_str();
        // A load-bearing keyword cannot be dropped without destroying the
        // tool's meaning, so this is a real bug rather than a quirk to absorb.
        if !keyword::is_droppable(keyword) {
            return RecoveryAction::Unrecoverable {
                hint: format!(
                    "provider `{}` rejected the load-bearing keyword `{keyword}`, which cannot be \
                     stripped without changing what the tool accepts; the dialect's transforms \
                     need a real fix",
                    spec.id
                ),
            };
        }
        if quirks::record_keyword(spec.id, keyword) {
            learned_something = true;
            described.push(format!("keyword `{keyword}`"));
        }
    }
    if let Some(format) = rejection.format.as_deref()
        && quirks::record_format(spec.id, format)
    {
        learned_something = true;
        described.push(format!("format `{format}`"));
    }

    if learned_something {
        let tool = rejection
            .tool
            .as_deref()
            .map(|t| format!(" (from tool `{t}`)"))
            .unwrap_or_default();
        return RecoveryAction::RetryWithoutConstruct {
            description: format!(
                "provider `{}` rejected {}{tool}; stripping it and retrying, and remembering it \
                 for future requests",
                spec.id,
                described.join(" and "),
            ),
        };
    }

    RecoveryAction::Unrecoverable {
        hint: if rejection.is_actionable() {
            format!(
                "provider `{}` rejected {} again after it was already being stripped, so the \
                 construct is not what actually failed",
                spec.id,
                rejection
                    .keyword()
                    .map(ToString::to_string)
                    .or(rejection.format)
                    .unwrap_or_else(|| "a schema construct".into())
            )
        } else {
            format!(
                "provider `{}` reported a schema error naming no actionable construct",
                spec.id
            )
        },
    }
}

/// Learn from a rejection without retrying, returning a message to show the
/// user in place of the raw provider error.
///
/// Some request paths cannot safely re-send a turn: OpenAI's streaming loop
/// owns its own retry and backoff machinery, and threading a second retry
/// through it risks doubling attempts against a rate-limited endpoint. But the
/// expensive half of recovery is *learning*, not retrying. Recording the
/// construct here means the user's next request already omits it, so a schema
/// rejection costs one failed turn instead of every turn until a release.
///
/// Returns `None` when the error is not about tool schemas, so callers can use
/// this as a pass-through predicate.
pub fn learn_from_error(message: &str, spec: &DialectSpec) -> Option<String> {
    match recover_from_error(message, spec) {
        RecoveryAction::NotSchemaRelated => None,
        RecoveryAction::RetryWithoutConstruct { description } => Some(format!(
            "{description}. This request failed, but the next one will not send it.",
        )),
        RecoveryAction::Unrecoverable { hint } => Some(hint),
    }
}

#[cfg(test)]
mod learn_tests {
    use super::*;

    fn isolated(name: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        quirks::use_test_path(dir.path().join(format!("{name}.json")));
        dir
    }

    /// The two OpenAI rejections that name a construct must be learned, so the
    /// user's next request omits it even though this path cannot retry.
    #[test]
    fn openai_rejections_that_name_a_construct_are_learned() {
        let _dir = isolated("learn-openai");

        let format_rejection = "invalid_request_error (invalid_function_parameters): Invalid schema for function 'mcp__firecrawl__firecrawl_map': In context=('properties', 'url'), 'uri' is not a valid format.";
        let message = learn_from_error(format_rejection, &registry::OPENAI).expect("recognized");
        assert!(message.contains("uri"), "{message}");
        assert!(
            quirks::learned_for("openai")
                .rejected_formats
                .iter()
                .any(|f| f == "uri"),
            "the format must be remembered for the next request"
        );

        let keyword_rejection = "invalid_request_error (invalid_function_parameters): Invalid schema for function 'mcp__x__y': In context=('properties', 'ids'), 'uniqueItems' is not permitted.";
        let message = learn_from_error(keyword_rejection, &registry::OPENAI).expect("recognized");
        assert!(message.contains("uniqueItems"), "{message}");
    }

    /// #713's "must have a 'type' key" names nothing strippable, so it must be
    /// labelled as a schema problem rather than either retried or passed
    /// through as an opaque 400.
    #[test]
    fn a_structural_openai_rejection_is_labelled_not_retried() {
        let _dir = isolated("learn-structural");
        let structural = "invalid_request_error (invalid_function_parameters): Invalid schema for function 'mcp__cua__set_config': In context=('properties','value'), schema must have a 'type' key.";
        let message = learn_from_error(structural, &registry::OPENAI).expect("recognized");
        assert!(
            message.contains("schema"),
            "the user needs to know this is a tool-schema problem: {message}"
        );
        assert!(
            quirks::learned_for("openai").is_empty(),
            "nothing is strippable here, so nothing must be recorded"
        );
    }

    #[test]
    fn operational_failures_pass_straight_through() {
        let _dir = isolated("learn-operational");
        for message in [
            "HTTP 429 Too Many Requests",
            "connection reset by peer",
            "HTTP 500 internal error",
        ] {
            assert!(
                learn_from_error(message, &registry::OPENAI).is_none(),
                "misread an operational failure as a schema problem: {message}"
            );
        }
    }
}

#[cfg(test)]
mod tests;
