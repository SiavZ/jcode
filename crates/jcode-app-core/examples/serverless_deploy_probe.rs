// Purpose: Exercise the Anthropic grant exchange against a supplied gateway.
// Invariants: Require a URL and report only the number of imported credential slots.
// Outbound module/file tree:
// crates/jcode-app-core/examples/serverless_deploy_probe.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/bootstrap.rs
// ├── external: anyhow [runtime]
// ├── external: serverless gateway [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let url = std::env::args()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("gateway URL required"))?;
    let exchange =
        jcode_app_core::serverless_client::bootstrap_serverless_tui_env(&url, "anthropic").await?;
    println!(
        "Authenticated exchange succeeded, imported {} credential slots",
        exchange.imported_providers
    );
    Ok(())
}
