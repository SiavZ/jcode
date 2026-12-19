// Purpose: Check pool merge, config round trips, allowlists, file modes and rejection of unsafe destinations.
// Invariants: Preserve destination-only preferences and refuse traversal and symlink bundles before partial publication.
// Outbound module/file tree:
// crates/jcode-base/src/auth/router_transfer/tests.rs
// ├── crates/jcode-base/src/auth/router_transfer.rs
// ├── external: hex [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: toml [test]
use super::*;

#[test]
fn pool_merge_keeps_destination_only_priorities_and_source_auto_resets() {
    let merged = merge_pool(
            r#"{"members":["openai:personal","openai:work"],"excluded":["antigravity"],"priorities":{"openai:work":1}}"#,
            Some(r#"{"members":["cloud-only","openai:personal","openai:work"],"priorities":{"cloud-only":4,"openai:personal":9,"openai:work":0,"antigravity":0}}"#),
        ).unwrap();
    let pool: AccountPool = serde_json::from_str(&merged).unwrap();
    assert_eq!(pool.priorities.get("cloud-only"), Some(&4));
    assert_eq!(pool.priorities.get("openai:work"), Some(&1));
    assert!(!pool.priorities.contains_key("openai:personal"));
    assert!(!pool.priorities.contains_key("antigravity"));
    assert!(pool.excluded.contains(&"antigravity".to_owned()));
}

#[cfg(unix)]
fn assert_mode(path: &std::path::Path, want: u32) {
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
        want
    );
}

#[cfg(not(unix))]
fn assert_mode(_path: &std::path::Path, _want: u32) {}

const SECRET: &str = "synthetic-router-key-not-real";

fn dirs() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let config = tmp.path().join("config");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&config).unwrap();
    (tmp, home, config)
}

#[test]
fn allowlist_covers_router_sources_and_rejects_unsafe_names() {
    let names = env_file_names(["custom-named.env", "../evil.env", "config.toml", ".env"]);
    for expected in [
        "openai.env",
        "anthropic.env",
        "bedrock.env",
        "cursor.env",
        "azure-openai.env",
        "jcode-subscription.env",
        "muse-subscription.env",
        "meta-muse.env",
        "openrouter.env",
        "custom-named.env",
    ] {
        assert!(names.contains(expected), "{expected}");
    }
    assert!(
        !names
            .iter()
            .any(|n| n.contains('/') || n == "config.toml" || n == ".env")
    );
}

#[test]
fn roundtrip_publishes_private_files_and_merges_pool() {
    let (_src_tmp, src_home, src_config) = dirs();
    let (_dst_tmp, dst_home, dst_config) = dirs();
    std::fs::write(
        src_config.join("openai.env"),
        format!("OPENAI_API_KEY={SECRET}\n"),
    )
    .unwrap();
    std::fs::write(src_config.join("unlisted.env"), "X=1\n").unwrap();
    std::fs::write(src_config.join("config.toml"), "x=1").unwrap();
    std::fs::write(
        src_home.join("gemini_oauth.json"),
        r#"{"refresh_token":"r"}"#,
    )
    .unwrap();
    std::fs::write(src_home.join("google_oauth.json"), "{}").unwrap();
    std::fs::write(
        src_home.join(ACCOUNT_POOL_FILE),
        r#"{"members":["openai:a","gemini"],"excluded":["openrouter"]}"#,
    )
    .unwrap();
    std::fs::write(dst_config.join("openai.env"), "OPENAI_API_KEY=old\n").unwrap();
    std::fs::write(dst_config.join("groq.env"), "GROQ_API_KEY=keep\n").unwrap();
    std::fs::write(
        dst_home.join(ACCOUNT_POOL_FILE),
        r#"{"members":["cloud-only","openrouter"],"excluded":["xai"]}"#,
    )
    .unwrap();

    let bundle = export_at(&src_home, &src_config, &env_file_names([])).unwrap();
    assert!(!format!("{bundle:?}").contains(SECRET));
    let mut names = bundle.names().to_vec();
    names.sort();
    assert_eq!(
        names,
        ["account-pool.json", "gemini_oauth.json", "openai.env"]
    );

    import_at(&dst_home, &dst_config, bundle.as_bytes()).unwrap();
    let env = dst_config.join("openai.env");
    assert_eq!(
        std::fs::read_to_string(&env).unwrap(),
        format!("OPENAI_API_KEY={SECRET}\n")
    );
    assert_mode(&env, 0o600);
    assert_mode(&dst_config, 0o700);
    assert!(dst_config.join("groq.env").exists());
    assert!(!dst_config.join("unlisted.env").exists());
    assert!(!dst_config.join("config.toml").exists());
    assert!(!dst_home.join("google_oauth.json").exists());
    let pool: AccountPool =
        serde_json::from_str(&std::fs::read_to_string(dst_home.join(ACCOUNT_POOL_FILE)).unwrap())
            .unwrap();
    assert_eq!(pool.members, ["openai:a", "gemini", "cloud-only"]);
    assert_eq!(pool.excluded, ["openrouter", "xai"]);
}

#[test]
fn routing_config_extracts_allowlist_and_merges_preserving_destination() {
    let local = r#"
mcp_secret_path = "/local/only"
[provider]
default_model = "openai-oauth:gpt-test"
default_provider = "openai-oauth"
cross_provider_failover = "countdown"
openai_service_tier = "priority"
[keybindings]
quit = "ctrl-q"
"#;
    let snippet = routing_config_snippet(local).unwrap().unwrap();
    assert!(snippet.contains("cross_provider_failover = \"countdown\""));
    assert!(!snippet.contains("priority") && !snippet.contains("keybindings"));
    assert!(!snippet.contains("/local/only"));
    let cloud = r#"# cloud comment
[provider]
# pick claude
default_model = "claude-oauth:claude-test"
same_provider_account_failover = false
openai_transport = "https"

[mcp.servers]
x = 1
"#;
    let merged = merge_routing_config(&snippet, Some(cloud)).unwrap();
    let parsed: toml::Value = toml::from_str(&merged).unwrap();
    let provider = &parsed["provider"];
    assert_eq!(
        provider["default_model"].as_str(),
        Some("openai-oauth:gpt-test")
    );
    assert_eq!(provider["default_provider"].as_str(), Some("openai-oauth"));
    assert_eq!(
        provider["cross_provider_failover"].as_str(),
        Some("countdown")
    );
    assert!(provider.get("same_provider_account_failover").is_none());
    assert_eq!(provider["openai_transport"].as_str(), Some("https"));
    assert!(provider.get("openai_service_tier").is_none());
    assert_eq!(parsed["mcp"]["servers"]["x"].as_integer(), Some(1));
    assert!(merged.contains("# cloud comment") && merged.contains("# pick claude"));
    assert!(
        merge_routing_config(&snippet, None)
            .unwrap()
            .contains("countdown")
    );
    assert!(routing_config_snippet("[ui]\nx=1").unwrap().is_none());
    for evil in [
        "[mcp]\nx=1\n[provider]\ndefault_model=\"a\"",
        "[provider]\nopenai_service_tier=\"x\"",
    ] {
        assert!(merge_routing_config(evil, Some(cloud)).is_err());
    }
}

#[test]
fn routing_config_travels_in_bundle() {
    let (_s, src_home, src_config) = dirs();
    let (_d, dst_home, dst_config) = dirs();
    std::fs::write(
        src_home.join(ROUTING_CONFIG_FILE),
        "[provider]\ndefault_provider = \"openai-oauth\"\n[mcp]\nleak = \"no\"\n",
    )
    .unwrap();
    std::fs::write(
        dst_home.join(ROUTING_CONFIG_FILE),
        "[display]\ntheme = \"dark\"\n",
    )
    .unwrap();
    let bundle = export_at(&src_home, &src_config, &env_file_names([])).unwrap();
    assert!(!String::from_utf8_lossy(bundle.as_bytes()).contains(&hex::encode("leak")));
    import_at(&dst_home, &dst_config, bundle.as_bytes()).unwrap();
    let path = dst_home.join(ROUTING_CONFIG_FILE);
    let merged = std::fs::read_to_string(&path).unwrap();
    assert!(
        merged.contains("openai-oauth") && merged.contains("theme") && !merged.contains("leak")
    );
    assert_mode(&path, 0o600);
}

#[test]
fn rejects_traversal_and_symlinks_without_partial_writes() {
    let (_tmp, home, config) = dirs();
    let evil = serde_json::json!({"version":1,"files":[
            {"root":"config","name":"openai.env","data":hex::encode("A=1")},
            {"root":"config","name":"../x.env","data":hex::encode("A=1")}]});
    assert!(import_at(&home, &config, evil.to_string().as_bytes()).is_err());
    assert!(!config.join("openai.env").exists());
    let other = serde_json::json!({"version":1,"files":[
            {"root":"jcode","name":"config.toml","data":hex::encode("x")}]});
    assert!(import_at(&home, &config, other.to_string().as_bytes()).is_err());

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/dev/null", config.join("openai.env")).unwrap();
        let ok = serde_json::json!({"version":1,"files":[
                {"root":"config","name":"openai.env","data":hex::encode("A=1")}]});
        assert!(import_at(&home, &config, ok.to_string().as_bytes()).is_err());
        assert!(export_at(&home, &config, &env_file_names([])).is_err());
    }
}
