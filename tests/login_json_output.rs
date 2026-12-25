//! Process-level check of the `jcode login --json` contract: exactly one JSON
//! object on stdout.

#[test]
fn compatible_provider_key_login_prints_one_json_object() {
    let root = tempfile::tempdir().unwrap();
    let runtime = root.path().join("run");
    std::fs::create_dir_all(&runtime).unwrap();
    let output = jcode_env::command(env!("CARGO_BIN_EXE_jcode"))
        .current_dir(root.path())
        .env_clear()
        .env("HOME", root.path())
        .env("JCODE_HOME", root.path().join("jcode"))
        .env("JCODE_RUNTIME_DIR", &runtime)
        .env("JCODE_NO_TELEMETRY", "1")
        .env("NO_COLOR", "1")
        .args(["--no-update", "login", "--provider", "novita"])
        .args(["--api-key", "sk-test-secret", "--no-validate", "--json"])
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run jcode login");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let result: serde_json::Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("stdout is not one JSON object: {error}\n{stderr}"));
    assert_eq!(result["status"], "authenticated");
    assert_eq!(result["provider"], "novita");
    let saved = std::fs::read_to_string(result["credentials_path"].as_str().unwrap()).unwrap();
    assert!(saved.contains("NOVITA_API_KEY=sk-test-secret"));
}
