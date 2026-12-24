//! Purpose: Build the demo status snapshot from sample workers, accounts and usage.
//! Invariants: Sample timestamps share one clock reading and require no live gateway.
//! Outbound module/file tree:
//! crates/jcode-serverless-tui/src/demo.rs
//! ├── crates/jcode-serverless-tui/src/main.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! └── external: std [runtime]
//! Inbound consuming file tree:
//! crates/jcode-serverless-tui/src/demo.rs
//! ├── crates/jcode-serverless-tui/src/dashboard_part_01_tests.rs
//! ├── crates/jcode-serverless-tui/src/dashboard_tests.rs
//! ├── crates/jcode-serverless-tui/src/dashboard_tests/accounting.rs
//! ├── crates/jcode-serverless-tui/src/dashboard_tests/refresh.rs
//! ├── crates/jcode-serverless-tui/src/history.rs
//! ├── crates/jcode-serverless-tui/src/idle.rs
//! ├── crates/jcode-serverless-tui/src/main.rs
//! ├── crates/jcode-serverless-tui/src/onboarding_dash/tests.rs
//! ├── crates/jcode-serverless-tui/src/runtime.rs
//! ├── crates/jcode-serverless-tui/src/runtime/tests.rs
//! ├── crates/jcode-serverless-tui/src/transcript.rs
//! └── crates/jcode-serverless-tui/src/transcript/attempts/tests.rs
use super::*;

pub fn demo_snapshot() -> GatewayStatusSnapshot {
    let now = now_unix_s();
    GatewayStatusSnapshot {
        draining: false,
        ok: true,
        version: "012345abc".to_string(),
        runtime_semver: Some("1.2.2".into()),
        binary_updated_at_unix_s: Some(now.saturating_sub(420)),
        uptime_secs: 14_820,
        proxy_endpoint: "http://127.0.0.1:8787".to_string(),
        storage_root: "/var/lib/jcode-serverless".to_string(),
        active_turns: 1,
        working_sessions: Some(vec![("jeremy".into(), "sess_jcode_main".into())]),
        total_turns: 184,
        failed_turns: 3,
        auth_rejections: 1,
        total_worker_connections: 19,
        tenants_seen: 4,
        resumed_on_boot: 0,
        active_workers: vec![
            WorkerSnapshot {
                tenant_id: "jeremy".to_string(),
                session_id: "sess_jcode_main".to_string(),
                workdir: Some("/home/jeremy/jcode".to_string()),
                connected_at_unix_s: now.saturating_sub(4120),
                idle_since_unix_s: None,
            },
            WorkerSnapshot {
                tenant_id: "jeremy".to_string(),
                session_id: "sess_justrust".to_string(),
                workdir: Some("/home/jeremy/justrust".to_string()),
                connected_at_unix_s: now.saturating_sub(910),
                idle_since_unix_s: Some(now.saturating_sub(48)),
            },
            WorkerSnapshot {
                tenant_id: "team-ci".to_string(),
                session_id: "sess_pr_2441".to_string(),
                workdir: Some("/home/runner/work/jcode".to_string()),
                connected_at_unix_s: now.saturating_sub(145),
                idle_since_unix_s: Some(now.saturating_sub(110)),
            },
        ],
        tenant_hardware: Some(jcode_serverless::gateway::TenantHardwareSnapshot {
            turn_cpu_window_secs: Some(10),
            session_cpu_host_shares: [(
                "jeremy".to_string(),
                [("sess_jcode_main".to_string(), 0.072)].into(),
            )]
            .into(),
            session_disk_bytes: [(
                "jeremy".to_string(),
                [("sess_jcode_main".to_string(), 1_572_864)].into(),
            )]
            .into(),
            session_ram_bytes: [(
                "jeremy".to_string(),
                [("sess_jcode_main".to_string(), 44_040_192)].into(),
            )]
            .into(),
            ..Default::default()
        }),
        tenant_entitlements: vec![jcode_serverless::gateway::TenantEntitlementSnapshot {
            email: None,
            tenant_id: "jeremy".into(),
            account_created_at_unix_s: Some(now.saturating_sub(84 * 86400)),
            remaining_seconds: Some(153000),
            limit_seconds: Some(180000),
            plan: Some("Demo plan".into()),
        }],
        onboarding: vec![jcode_serverless::gateway::TenantOnboardingSnapshot {
            tenant_id: "jeremy".into(),
            feedback: None,
            state: "stuck".into(),
            tracked_since_unix_s: Some(now.saturating_sub(600)),
            first_completed_turn_unix_s: None,
            onboarding_sessions: vec!["sess_previous".into()],
            regular_sessions: Vec::new(),
            completed_sessions: 0,
            submitted_sessions: 1,
            reconstructed: false,
            events: vec![
                jcode_serverless::gateway::OnboardingEvent {
                    at_unix_s: now.saturating_sub(600),
                    kind: "grant".into(),
                    session_id: None,
                    detail: "login · anthropic · uploaded 0 · vault has []".into(),
                },
                jcode_serverless::gateway::OnboardingEvent {
                    at_unix_s: now.saturating_sub(125),
                    kind: "failed".into(),
                    session_id: Some("sess_previous".into()),
                    detail: "409 Conflict: selected account is not in the uploaded vault".into(),
                },
            ],
        }],
        session_usage: vec![jcode_serverless::gateway::SessionUsageSnapshot {
            tenant_id: "jeremy".into(),
            session_id: "sess_jcode_main".into(),
            provider: Some("anthropic".into()),
            model: Some("sonnet".into()),
            tokens: Some(12840),
            input_tokens: Some(12000),
            output_tokens: Some(840),
            api_cost_usd: Some(0.083),
            prompt_count: Some(3),
            last_prompt: Some("Run the tests".into()),
            last_error: Some(jcode_serverless::gateway::SessionErrorSnapshot {
                message: "409: selected serverless account is not in the uploaded vault".into(),
                at_unix_s: now.saturating_sub(125),
            }),
            client_version: Some("1.5.0-dev".into()),
            client_os: Some("linux".into()),
            execution_env: Some("demo-runner".into()),
            execution_env_local: Some(false),
            stable_version_at_use: Some("1.2.1".into()),
            runtime_version: Some("v1.2.1".into()),
            plan_title: Some("Test suite".into()),
        }],
        recent_turns: vec![
            TurnSnapshot {
                tenant_id: "jeremy".to_string(),
                session_id: "sess_jcode_main".to_string(),
                provider: "anthropic".to_string(),
                latency_ms: 1420,
                ok: true,
                status: "200 OK".to_string(),
                at_unix_s: now.saturating_sub(12),
            },
            TurnSnapshot {
                tenant_id: "jeremy".to_string(),
                session_id: "sess_justrust".to_string(),
                provider: "openai".to_string(),
                latency_ms: 890,
                ok: true,
                status: "200 OK".to_string(),
                at_unix_s: now.saturating_sub(48),
            },
            TurnSnapshot {
                tenant_id: "team-ci".to_string(),
                session_id: "sess_pr_2441".to_string(),
                provider: "anthropic".to_string(),
                latency_ms: 3120,
                ok: false,
                status: "502 Bad Gateway".to_string(),
                at_unix_s: now.saturating_sub(110),
            },
            TurnSnapshot {
                tenant_id: "jeremy".to_string(),
                session_id: "sess_jcode_main".to_string(),
                provider: "anthropic".to_string(),
                latency_ms: 1180,
                ok: true,
                status: "200 OK".to_string(),
                at_unix_s: now.saturating_sub(195),
            },
        ],
        host: Some(HostResources {
            cpu_pct: 6,
            mem_used_mb: 412,
            mem_total_mb: 1980,
            disk_used_gb: 2.4,
            disk_total_gb: 7.7,
            load_1m: 0.08,
            disk_profile: Some(jcode_serverless::gateway::DiskProfile {
                storage_kib: Some(384),
                logs_kib: Some(32 * 1024),
                runtime_kib: Some(96 * 1024),
            }),
            memory_profile: Some(MemoryProfile {
                gateway_rss_mb: 48,
                auth_proxy_rss_mb: 12,
                caddy_rss_mb: 34,
                session_data_kb: 128,
                other_rss_mb: 318,
            }),
        }),
        closed_sessions: vec![jcode_serverless::gateway::ClosedSessionSnapshot {
            tenant_id: "jeremy".into(),
            session_id: "sess_previous".into(),
            closed_at_unix_s: Some(now.saturating_sub(300)),
        }],
        connected_clients: vec![
            ConnectedClientSnapshot {
                id: "client-1".to_string(),
                kind: "tui-client".to_string(),
                tenant_id: "jeremy".to_string(),
                session_id: "sess_jcode_main".to_string(),
                detail: "/tmp/jcode-runtime-1.sock".to_string(),
            },
            ConnectedClientSnapshot {
                id: "worker:sess_jcode_main".to_string(),
                kind: "exec-worker".to_string(),
                tenant_id: "jeremy".to_string(),
                session_id: "sess_jcode_main".to_string(),
                detail: "/home/jeremy/jcode".to_string(),
            },
        ],
        vault: vec![VaultTenantSummary {
            tenant_id: "jeremy".to_string(),
            providers: vec!["anthropic".to_string(), "openai".to_string()],
            email: Some("jeremy@example.com".to_string()),
        }],
    }
}
