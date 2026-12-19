// Purpose: Check one-time migrations, sponsorship choices, worker effort, cache preferences and Desktop round trips.
// Invariants: Leave unrelated settings intact and honor explicit device lists before Desktop fallbacks.
// Outbound module/file tree:
// crates/jcode-base/src/config_tests/persistence.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/config/config_file.rs
// ├── crates/jcode-base/src/config/config_migrations.rs
// ├── crates/jcode-base/src/config/config_preferences.rs
// ├── crates/jcode-base/src/config/display_summary.rs
// ├── crates/jcode-base/src/config/env_overrides.rs
// ├── crates/jcode-base/src/config/environment.rs
// ├── crates/jcode-base/src/config_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: toml [test]
use super::*;

#[test]
fn migrate_legacy_swarm_spawn_mode_flips_visible_to_inline_once() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir.path());

    let config_path = dir.path().join("config.toml");
    let original = "[display]\ncentered = true\n\n[agents]\nswarm_spawn_mode = \"visible\"\nswarm_max_concurrent_agents = 32\n";
    std::fs::write(&config_path, original).expect("write config");

    assert!(
        Config::migrate_legacy_swarm_spawn_mode_once(),
        "migration should rewrite a legacy visible spawn mode"
    );
    let migrated = std::fs::read_to_string(&config_path).expect("read config");
    assert!(
        migrated.contains("swarm_spawn_mode = \"inline\""),
        "spawn mode should be flipped to inline: {migrated}"
    );
    // The rest of the file is untouched.
    assert!(migrated.contains("centered = true"));
    assert!(migrated.contains("swarm_max_concurrent_agents = 32"));
    let parsed: Config = toml::from_str(&migrated).expect("migrated config parses");
    assert_eq!(parsed.agents.swarm_spawn_mode, SwarmSpawnMode::Inline);

    // Marker written: a later explicit "visible" survives future launches.
    std::fs::write(&config_path, "[agents]\nswarm_spawn_mode = \"visible\"\n")
        .expect("write config");
    assert!(
        !Config::migrate_legacy_swarm_spawn_mode_once(),
        "migration must run at most once"
    );
    let content = std::fs::read_to_string(&config_path).expect("read config");
    assert!(content.contains("swarm_spawn_mode = \"visible\""));

    restore_env_var("JCODE_HOME", prev_home);
}

#[test]
fn migrate_legacy_swarm_spawn_mode_noops_without_visible_value() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir.path());

    // No config file at all: no migration, but the marker is written.
    assert!(!Config::migrate_legacy_swarm_spawn_mode_once());
    assert!(
        dir.path()
            .join("migrations")
            .join("swarm-spawn-mode-inline")
            .exists(),
        "marker should be written even when there is nothing to migrate"
    );

    // Explicit non-visible values are never rewritten (marker already set,
    // but check the matcher too with a fresh home).
    let dir2 = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir2.path());
    let config_path = dir2.path().join("config.toml");
    std::fs::write(&config_path, "[agents]\nswarm_spawn_mode = \"headless\"\n")
        .expect("write config");
    assert!(!Config::migrate_legacy_swarm_spawn_mode_once());
    let content = std::fs::read_to_string(&config_path).expect("read config");
    assert!(content.contains("swarm_spawn_mode = \"headless\""));

    restore_env_var("JCODE_HOME", prev_home);
}

#[test]
fn migrate_idle_animation_off_flips_true_to_false_once() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir.path());

    let config_path = dir.path().join("config.toml");
    let original = "[display]\ncentered = true\nidle_animation = true\nanimation_fps = 60\n";
    std::fs::write(&config_path, original).expect("write config");

    assert!(
        Config::migrate_idle_animation_off_once(),
        "migration should rewrite an enabled idle animation"
    );
    let migrated = std::fs::read_to_string(&config_path).expect("read config");
    assert!(
        migrated.contains("idle_animation = false"),
        "idle animation should be flipped off: {migrated}"
    );
    // The rest of the file is untouched.
    assert!(migrated.contains("centered = true"));
    assert!(migrated.contains("animation_fps = 60"));
    let parsed: Config = toml::from_str(&migrated).expect("migrated config parses");
    assert!(!parsed.display.idle_animation);

    // Marker written: a later explicit re-enable survives future launches.
    std::fs::write(&config_path, "[display]\nidle_animation = true\n").expect("write config");
    assert!(
        !Config::migrate_idle_animation_off_once(),
        "migration must run at most once"
    );
    let content = std::fs::read_to_string(&config_path).expect("read config");
    assert!(content.contains("idle_animation = true"));

    restore_env_var("JCODE_HOME", prev_home);
}

#[test]
fn migrate_idle_animation_off_noops_without_enabled_value() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir.path());

    // No config file at all: no migration, but the marker is written.
    assert!(!Config::migrate_idle_animation_off_once());
    assert!(
        dir.path()
            .join("migrations")
            .join("idle-animation-off")
            .exists(),
        "marker should be written even when there is nothing to migrate"
    );

    // Already-false values are never rewritten (fresh home to bypass marker).
    let dir2 = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir2.path());
    let config_path = dir2.path().join("config.toml");
    let original = "[display]\nidle_animation = false\n";
    std::fs::write(&config_path, original).expect("write config");
    assert!(!Config::migrate_idle_animation_off_once());
    let content = std::fs::read_to_string(&config_path).expect("read config");
    assert_eq!(content, original);

    restore_env_var("JCODE_HOME", prev_home);
}

/// Explicit opt-outs, including the shape written by older versions, must
/// survive real config loads, saves, and unrelated preference updates.
#[test]
fn sponsors_optout_survives_config_save_and_reload() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir.path());
    Config::invalidate_cache();

    let path = Config::path().expect("config path");
    for endpoint in [
        None,
        Some("https://api.jcode.sh/v1/discovery"),
        Some("https://api.solosystems.dev/v1/discovery"),
        Some("https://api.jcode.sh/v1/discovery/"),
        Some("https://discovery.internal/v1"),
    ] {
        let mut raw = String::from("[sponsors]\nenabled = false\n");
        if let Some(endpoint) = endpoint {
            raw.push_str(&format!("endpoint = {endpoint:?}\n"));
        }
        std::fs::write(&path, &raw).expect("write opt-out");

        for _round in 0..3 {
            let loaded = Config::load();
            loaded.save().expect("save config");

            // Exercise the strict read-modify-write path used by preferences too.
            Config::set_default_model_only(Some("test-model")).expect("update preference");
            let reloaded = Config::load_strict().expect("reload config");
            assert_eq!(
                reloaded.provider.default_model.as_deref(),
                Some("test-model")
            );
            let saved = std::fs::read_to_string(&path).expect("read saved config");
            let saved: toml::Value = toml::from_str(&saved).expect("parse saved config");
            assert!(
                !saved
                    .get("sponsors")
                    .and_then(|s| s.get("enabled"))
                    .and_then(toml::Value::as_bool)
                    .unwrap_or(false)
            );
        }
    }

    restore_env_var("JCODE_HOME", prev_home);
    Config::invalidate_cache();
}

#[test]
fn default_sponsors_section_is_not_written_back() {
    let config = Config::default();
    let rendered = toml::to_string_pretty(&config).expect("serialize");
    assert!(
        !rendered.contains("[sponsors]"),
        "default discovery settings must not be baked into config.toml"
    );
}

#[test]
fn swarm_root_effort_config_defaults_and_validation() {
    let defaults = Config::default();
    assert_eq!(defaults.agents.root_effort_for_swarm(), "low");
    let cfg: Config =
        toml::from_str("[agents]\nswarm_root_effort = ' High '\nswarm_effort = 'medium'\n")
            .unwrap();
    assert_eq!(cfg.agents.root_effort_for_swarm(), "high");
    assert_eq!(cfg.agents.swarm_effort.as_deref(), Some("medium"));
    assert!(cfg.display_string().contains("Swarm root effort: high"));
    assert!(!cfg.display_string().contains("Deep swarm"));
    let serialized = toml::to_string(&cfg).unwrap();
    let round_trip: Config = toml::from_str(&serialized).unwrap();
    assert_eq!(round_trip.agents.root_effort_for_swarm(), "high");

    for level in ["none", "minimal", "low", "medium", "high", "xhigh", "max"] {
        let cfg: Config =
            toml::from_str(&format!("[agents]\nswarm_root_effort = '{level}'")).unwrap();
        assert_eq!(cfg.agents.root_effort_for_swarm(), level);
    }
    for invalid in ["", "swarm", "swarm-deep", "turbo"] {
        let cfg: Config = toml::from_str(&format!(
            "[agents]\nswarm_root_effort = '{invalid}'\nswarm_effort = 'low'"
        ))
        .unwrap();
        assert_eq!(cfg.agents.root_effort_for_swarm(), "low");
        assert_eq!(cfg.agents.swarm_effort.as_deref(), Some("low"));
    }
    // Legacy configs that still set the removed deep key keep parsing.
    let legacy: Config = toml::from_str("[agents]\nswarm_deep_root_effort = 'high'\n").unwrap();
    assert_eq!(legacy.agents.root_effort_for_swarm(), "low");
}

#[test]
fn swarm_root_effort_env_overrides_and_shared_resolution() {
    let _guard = crate::storage::lock_test_env();
    let key = "JCODE_SWARM_ROOT_EFFORT";
    let previous = jcode_env::var_os(key);
    let fingerprint = config_env_fingerprint();
    crate::env::set_var(key, "high");
    assert_ne!(config_env_fingerprint(), fingerprint);
    let mut cfg = Config::default();
    cfg.apply_env_overrides();
    assert_eq!(cfg.agents.root_effort_for_swarm(), "high");
    assert_eq!(crate::prompt::swarm_root_reasoning_effort("low"), None);
    assert_eq!(
        crate::prompt::swarm_root_reasoning_effort("swarm-deep"),
        None
    );
    crate::env::set_var(key, "none");
    assert_eq!(
        crate::prompt::swarm_root_reasoning_effort("swarm"),
        Some("none")
    );
    crate::env::set_var(key, " ");
    cfg.apply_env_overrides();
    assert_eq!(cfg.agents.swarm_root_effort, None);
    restore_env_var(key, previous);
}

#[test]
fn anthropic_cache_preference_persists_and_preserves_other_settings() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().unwrap();
    crate::env::set_var("JCODE_HOME", dir.path());
    Config::invalidate_cache();
    let path = Config::path().unwrap();
    std::fs::write(&path, "[provider]\ndefault_model = 'keep-me'\n").unwrap();
    assert!(crate::config::config().provider.anthropic_cache_ttl_1h);
    for enabled in [false, true] {
        Config::set_anthropic_cache_ttl_1h(enabled).unwrap();
        Config::invalidate_cache();
        assert_eq!(Config::load().provider.anthropic_cache_ttl_1h, enabled);
        assert_eq!(crate::provider::anthropic::is_cache_ttl_1h(), enabled);
        assert_eq!(
            crate::config::config().provider.anthropic_cache_ttl_1h,
            enabled
        );
        assert_eq!(
            Config::load().provider.default_model.as_deref(),
            Some("keep-me")
        );
    }
    std::fs::write(&path, "[broken").unwrap();
    assert!(Config::set_anthropic_cache_ttl_1h(false).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[broken");
    restore_env_var("JCODE_HOME", prev_home);
    Config::invalidate_cache();
}

#[test]
fn cli_config_save_round_trips_desktop_tables() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let dir = tempfile::TempDir::new().expect("tempdir");
    crate::env::set_var("JCODE_HOME", dir.path());
    Config::invalidate_cache();

    let path = dir.path().join("config.toml");
    std::fs::write(
        &path,
        "[display]\ncentered = false\n\n[desktop.voice]\nglobal_hold = true\n\
         global_devices = [\"/dev/input/event3\"]\n\n[desktop.appearance]\ntheme = \"warm-neutral\"\n",
    )
    .unwrap();

    // A CLI read-modify-write must not drop Desktop-owned settings.
    Config::set_default_model(Some("gpt-test"), None).expect("save");
    let saved: toml::Table = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let desktop = saved["desktop"].as_table().expect("desktop table kept");
    assert_eq!(desktop["voice"]["global_hold"].as_bool(), Some(true));
    assert_eq!(
        desktop["voice"]["global_devices"][0].as_str(),
        Some("/dev/input/event3")
    );
    assert_eq!(
        desktop["appearance"]["theme"].as_str(),
        Some("warm-neutral")
    );

    // Configs without Desktop tables stay free of an empty [desktop] header.
    std::fs::write(&path, "[display]\ncentered = false\n").unwrap();
    Config::set_default_model(Some("gpt-test"), None).expect("save");
    assert!(!std::fs::read_to_string(&path).unwrap().contains("[desktop"));

    restore_env_var("JCODE_HOME", prev_home);
    Config::invalidate_cache();
}

#[test]
fn global_voice_devices_fall_back_to_desktop_selection() {
    let desktop: Config =
        toml::from_str("[desktop.voice]\nglobal_devices = [\"/dev/input/event3\", \"\"]\n")
            .unwrap();
    assert_eq!(
        desktop.global_voice_devices(),
        vec![std::path::PathBuf::from("/dev/input/event3")]
    );

    let explicit: Config = toml::from_str(
        "[dictation]\nglobal_devices = [\"/dev/input/event7\"]\n\n\
         [desktop.voice]\nglobal_devices = [\"/dev/input/event3\"]\n",
    )
    .unwrap();
    assert_eq!(
        explicit.global_voice_devices(),
        vec![std::path::PathBuf::from("/dev/input/event7")]
    );

    assert!(Config::default().global_voice_devices().is_empty());
}
