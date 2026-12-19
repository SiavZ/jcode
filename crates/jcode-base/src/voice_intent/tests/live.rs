// Purpose: Exercise configured Jev classification with twenty candidates and representative desktop utterances.
// Invariants: Keep both paid network fixtures ignored by default and check returned intents against the offered choices.
// Outbound module/file tree:
// crates/jcode-base/src/voice_intent/tests/live.rs
// ├── crates/jcode-base/src/jev.rs
// ├── crates/jcode-base/src/voice_intent.rs
// ├── crates/jcode-base/src/voice_intent/tests.rs
// └── external: tokio [test]
use super::*;

#[tokio::test]
#[ignore = "live Jev fixture: requires configured credentials and sends tiny paid inference requests"]
async fn live_twenty_candidate_voice_report() {
    let client = crate::jev::JevClient::for_voice()
        .expect("configured Jcode or Typesafe voice credential required");
    assert!(matches!(client.provider_name(), "typesafe" | "jcode"));
    eprintln!(
        "Live voice provider: {} model: {}",
        client.provider_name(),
        client.model_id()
    );
    let mut offered = candidates(20);
    offered[19].title = "Orchid greenhouse irrigation planning".into();
    for (transcript, expected) in [
        (
            "Open my existing Jcode conversation about orchid greenhouse irrigation planning",
            VoiceIntent::OpenSession(offered[19].id.clone()),
        ),
        (
            "Start a new Jcode conversation",
            VoiceIntent::QuickAction(QuickAction::NewSession),
        ),
        (
            "Open a new session and implement login",
            VoiceIntent::CodingAgent,
        ),
    ] {
        let report = classify_with_report(transcript, &offered).await.unwrap();
        eprintln!(
            "Live 20-candidate fixture: {transcript:?} => {:?}, {} validated answers",
            report.intent,
            report.answers.len()
        );
        assert_eq!(report.answers.len(), 27);
        assert_eq!(
            report.intent, expected,
            "{transcript}: {:?}",
            report.answers
        );
    }
}

#[tokio::test]
#[ignore = "live Jev fixture: requires configured credentials and sends tiny paid inference requests"]
async fn live_voice_intent_fixtures() {
    let client = crate::jev::JevClient::for_voice()
        .expect("configured Jcode or Typesafe voice credential required");
    assert!(matches!(client.provider_name(), "typesafe" | "jcode"));
    eprintln!(
        "Live voice provider: {} model: {}",
        client.provider_name(),
        client.model_id()
    );
    let offered = vec![
        SessionCandidate {
            id: "db".into(),
            title: "Database migration debugging".into(),
            working_dir: Some("/project/backend".into()),
        },
        SessionCandidate {
            id: "ui".into(),
            title: "Desktop button styling".into(),
            working_dir: Some("/project/desktop".into()),
        },
    ];
    for (transcript, expected) in [
        (
            "Start a new Jcode conversation",
            VoiceIntent::QuickAction(QuickAction::NewSession),
        ),
        (
            "Switch to the next Jcode session",
            VoiceIntent::QuickAction(QuickAction::NextSession),
        ),
        (
            "Go to the previous Jcode conversation",
            VoiceIntent::QuickAction(QuickAction::PreviousSession),
        ),
        (
            "Open a new session and implement login",
            VoiceIntent::CodingAgent,
        ),
        (
            "Switch to my database migration conversation and fix its failing tests",
            VoiceIntent::CodingAgent,
        ),
        (
            "Explain how to open a new session",
            VoiceIntent::CodingAgent,
        ),
        ("Do not create a new session", VoiceIntent::CodingAgent),
        ("Delete all my sessions", VoiceIntent::CodingAgent),
        (
            "Create a new session then switch to the next session",
            VoiceIntent::CodingAgent,
        ),
        (
            "Open my existing Jcode conversation about database migration debugging",
            VoiceIntent::OpenSession("db".into()),
        ),
        (
            "Implement session switching and fix the open session function",
            VoiceIntent::CodingAgent,
        ),
        (
            "Open my existing Jcode conversation about gardening",
            VoiceIntent::CodingAgent,
        ),
        (
            "Open one of my existing Jcode conversations",
            VoiceIntent::CodingAgent,
        ),
        (
            "Do not switch sessions. Explain how database migrations work.",
            VoiceIntent::CodingAgent,
        ),
        (
            "Open my most recent Jcode conversation",
            VoiceIntent::OpenSession("db".into()),
        ),
    ] {
        let report = classify_with_report(transcript, &offered).await.unwrap();
        eprintln!(
            "Live voice fixture: {transcript:?} => {:?}, {} validated answers",
            report.intent,
            report.answers.len()
        );
        assert_eq!(report.answers.len(), 8);
        assert_eq!(
            report.intent, expected,
            "{transcript}: {:?}",
            report.answers
        );
    }
}
