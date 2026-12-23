// Purpose: Check premium mode parsing, logout confirmation, remote help and read-only workflow arguments.
// Invariants: Invalid input must never fall back to an account mutation or launch work.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_special_commands/tests.rs
// ├── crates/jcode-app-core/src/server/runtime_special_commands.rs
// ├── crates/jcode-base/src/provider/copilot.rs
// └── external: std [test]
use super::*;
#[test]
fn premium_modes_are_exact_and_invalid_input_never_defaults() {
    use crate::provider::copilot::PremiumMode;
    let parse = |args: &[String]| premium_arg(args, PremiumMode::Normal);
    assert_eq!(parse(&[]).unwrap(), None);
    assert_eq!(parse(&["status".into()]).unwrap(), None);
    assert_eq!(
        parse(&["normal".into()]).unwrap(),
        Some(PremiumMode::Normal)
    );
    assert_eq!(
        parse(&["one".into()]).unwrap(),
        Some(PremiumMode::OnePerSession)
    );
    assert_eq!(parse(&["zero".into()]).unwrap(), Some(PremiumMode::Zero));
    assert_eq!(
        premium_arg(&["toggle-one".into()], PremiumMode::OnePerSession).unwrap(),
        Some(PremiumMode::Normal)
    );
    assert_eq!(
        premium_arg(&["toggle-zero".into()], PremiumMode::Normal).unwrap(),
        Some(PremiumMode::Zero)
    );
    assert_eq!(
        premium_arg(&["toggle-zero".into()], PremiumMode::Zero).unwrap(),
        Some(PremiumMode::Normal)
    );
    assert!(parse(&["invalid".into()]).is_err());
    assert!(parse(&["zero".into(), "extra".into()]).is_err());
}
#[test]
fn logout_requires_explicit_supported_provider_and_confirmation() {
    let (data, _) = logout(&[]).unwrap();
    assert_eq!(data["confirmation_required"], true);
    let (data, message) = logout(&["openai".into()]).unwrap();
    assert_eq!(data["confirmation_required"], true);
    assert!(message.contains("No credential was removed"));
    assert!(logout(&["openai".into(), "yes".into()]).is_err());
    assert!(logout(&["invalid-provider".into(), "confirm".into()]).is_err());
    assert!(logout(&["copilot".into(), "confirm".into()]).is_err());
}

#[test]
fn remote_help_and_cloud_are_side_effect_free() {
    let (data, message) = remote(&["help".into()]).unwrap();
    assert_eq!(data["scope"], "runtime host");
    assert!(message.contains("No") || message.contains("no server"));
    assert!(remote(&["cloud".into()]).is_err());
    assert!(remote(&["on".into(), "extra".into()]).is_err());
    assert!(remote(&["revoke".into()]).is_err());
}

#[test]
fn read_only_commands_reject_mutation_arguments() {
    assert!(status_args(&[]).is_ok());
    assert!(status_args(&["status".into()]).is_ok());
    assert!(status_args(&["resume".into()]).is_err());
    assert!(status_args(&["delete".into()]).is_err());
}
