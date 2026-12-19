// Purpose: Compare gzip and zstd buffer allocation strategies on repetitive, noisy and conversation-shaped input.
// Invariants: This ignored benchmark alternates policies, checks production byte equivalence and measures retained capacity separately from encode time.
// Outbound module/file tree:
// crates/jcode-provider-core/src/request_compression/allocation_tests.rs
// ├── crates/jcode-provider-core/src/request_compression.rs
// ├── crates/jcode-provider-core/src/request_compression_tests.rs
// ├── external: flate2 [test]
// └── external: std [test]
use super::*;

/// Run explicitly with --ignored --nocapture. Compare on the same host and
/// alternate input and policy order to reduce warm-cache/order bias.
/// Policies: 0 = original half-raw allocation, 1 = 64 KiB initial cap,
/// 2 = original allocation followed by final shrink (accepted gzip bodies).
/// 3/4 = zstd before/after final shrink. Noise and repeated zstd bodies are
/// codec-only controls: rejected bodies do not pay shrink cost in production.
#[test]
#[ignore = "allocation and latency benchmark"]
fn gzip_allocation_benchmark() {
    fn encode(raw: &[u8], policy: usize) -> Vec<u8> {
        if policy >= 3 {
            let mut bytes = zstd_fast(raw).unwrap();
            if policy == 4 {
                bytes.shrink_to_fit();
            }
            return bytes;
        }
        let capacity = if policy == 1 {
            (raw.len() / 2).min(64 * 1024)
        } else {
            raw.len() / 2
        };
        let mut encoder = flate2::write::GzEncoder::new(
            Vec::with_capacity(capacity),
            flate2::Compression::fast(),
        );
        encoder.write_all(raw).unwrap();
        let mut bytes = encoder.finish().unwrap();
        if policy == 2 {
            bytes.shrink_to_fit();
        }
        bytes
    }
    let size = 8 * 1024 * 1024;
    let mut conversation = Vec::with_capacity(size);
    let noise = deterministic_noise(size);
    for (i, chunk) in noise.chunks(32).enumerate() {
        write!(
            conversation,
            "{{\"role\":\"tool\",\"call_id\":{i},\"output\":\""
        )
        .unwrap();
        for byte in chunk {
            write!(conversation, "{byte:02x}").unwrap();
        }
        conversation.extend_from_slice(b" file.rs: let value = compute(input);\"},");
        if conversation.len() >= size {
            break;
        }
    }
    let inputs = [
        ("repeated-json", jsonish(size)),
        ("conversation", conversation),
        ("noise", noise),
    ];
    let mut timings = vec![vec![Vec::new(); 5]; inputs.len()];
    for round in 0..13 {
        for offset in 0..inputs.len() {
            let input = (round + offset) % inputs.len();
            let (name, raw) = &inputs[input];
            for offset in 0..5 {
                let policy = (round + offset) % 5;
                let started = Instant::now();
                let bytes = std::hint::black_box(encode(std::hint::black_box(raw), policy));
                let elapsed = started.elapsed().as_secs_f64() * 1000.0;
                if round == 0 {
                    eprintln!(
                        "{name} policy={policy} raw={} len={} capacity={}",
                        raw.len(),
                        bytes.len(),
                        bytes.capacity()
                    );
                    let expected = if policy >= 3 {
                        zstd_fast(raw).unwrap()
                    } else {
                        gzip_fast(raw).unwrap()
                    };
                    assert_eq!(bytes, expected);
                    if *name == "conversation" && matches!(policy, 2 | 4) {
                        let encoding = if policy == 4 {
                            BodyEncoding::Zstd
                        } else {
                            BodyEncoding::Gzip
                        };
                        let (_, selected) =
                            decide(raw, CompressionMode::Always, Some(encoding), 1e6);
                        let selected = selected.expect("conversation must be accepted");
                        assert_eq!(selected, bytes);
                        assert!(selected.capacity() <= selected.len() + 64 * 1024);
                    }
                } else {
                    timings[input][policy].push(elapsed);
                }
            }
        }
    }
    for (input, (name, _)) in inputs.iter().enumerate() {
        for (policy, values) in timings[input].iter_mut().enumerate() {
            values.sort_by(f64::total_cmp);
            eprintln!(
                "{name} policy={policy} median_ms={:.3} min_ms={:.3} max_ms={:.3} n={}",
                (values[5] + values[6]) / 2.0,
                values[0],
                values[11],
                values.len()
            );
        }
    }
}
