// Purpose: Time repeated voice intent classifications with twenty, ten and zero candidate sessions.
// Invariants: Resolve the voice model before sampling and report failures alongside sorted elapsed times.
// Outbound module/file tree:
// crates/jcode-base/examples/voice_intent_latency.rs
// ├── crates/jcode-base/src/jev.rs
// ├── crates/jcode-base/src/voice_intent.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: tokio [runtime]
//! Measure real Jev voice routing latency with a realistic 20-candidate list.
//! Run: cargo run -p jcode-base --example voice_intent_latency
use jcode_base::voice_intent::{SessionCandidate, classify_with_report};
use std::time::Instant;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let candidates: Vec<_> = (0..20)
        .map(|i| SessionCandidate {
            id: format!("session-{i}"),
            title: format!("fox: fix sidebar spacing and selection bug number {i}"),
            working_dir: Some("/home/jeremy/jcode-desktop".into()),
        })
        .collect();
    let client = jcode_base::jev::JevClient::for_voice()?;
    eprintln!(
        "provider={} model={}",
        client.provider_name(),
        client.model_id()
    );
    let rounds: usize = jcode_env::var("ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    for n in [20usize, 10, 0] {
        let mut times = Vec::new();
        for round in 0..rounds {
            let text = format!("Can you look into why the transcription is slow? ({round})");
            let start = Instant::now();
            let report = classify_with_report(&text, &candidates[..n]).await;
            times.push(start.elapsed().as_millis());
            if let Err(error) = report {
                eprintln!("error: {error:#}");
            }
        }
        times.sort();
        eprintln!("candidates={n:2} sorted ms: {times:?}");
    }
    Ok(())
}
