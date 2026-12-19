// Purpose: Build voice status line text and composer previews for built-in recording and companion push-to-talk, with a Braille level meter and live transcript tail.
// Invariants: Built-in recording wins over companion state, stale companion updates are hidden, and config switches gate both the composer preview and waveform.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/voice_input/preview.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/jarvis.rs
// ├── crates/jcode-tui/src/tui/app/voice_input.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// └── external: std [runtime]
use super::*;

impl App {
    /// Record push-to-talk state reported by `jcode companion`.
    pub(crate) fn apply_external_voice_activity(
        &mut self,
        activity: crate::protocol::VoiceActivity,
    ) {
        if matches!(activity, crate::protocol::VoiceActivity::Recording { .. }) {
            self.cancel_jarvis_speech();
        }
        self.external_voice = match activity {
            crate::protocol::VoiceActivity::Idle => None,
            activity => Some((activity, Instant::now())),
        };
    }

    /// Companion push-to-talk status, unless stale or turned off.
    fn external_voice_status_line(&self) -> Option<(bool, String)> {
        if !crate::config::config().companion.voice_waveform {
            return None;
        }
        let (activity, updated) = self.external_voice.as_ref()?;
        external_voice_line(activity, updated.elapsed())
    }

    /// Status-line text while voice input is active: `(recording, text)`.
    /// Empty when the composer shows it instead.
    pub(crate) fn voice_input_status_line(&self) -> Option<(bool, String)> {
        if !crate::config::config().dictation.composer_preview
            && let Some(status) = self.voice_status_line_text()
        {
            return Some(status);
        }
        None
    }

    /// Live voice state for the composer, built-in recording first, then
    /// companion push-to-talk.
    pub(crate) fn voice_composer_preview_state(&self) -> Option<crate::tui::VoiceComposerPreview> {
        if !crate::config::config().dictation.composer_preview {
            return None;
        }
        if let Some(voice) = self.voice_input.as_ref() {
            let key = self.voice_input_key_label().unwrap_or("/voice");
            let recording = voice.phase == VoicePhase::Recording;
            return Some(crate::tui::VoiceComposerPreview {
                recording,
                elapsed_secs: voice.started.elapsed().as_secs(),
                levels: voice.levels.iter().copied().collect(),
                live: voice.live.trim().to_string(),
                hint: if recording {
                    format!("{key} send · Esc cancel")
                } else {
                    "Esc discard".to_string()
                },
            });
        }
        if !crate::config::config().companion.voice_waveform {
            return None;
        }
        let (activity, updated) = self.external_voice.as_ref()?;
        external_voice_preview(activity, updated.elapsed())
    }

    fn voice_status_line_text(&self) -> Option<(bool, String)> {
        let Some(voice) = self.voice_input.as_ref() else {
            return self.external_voice_status_line();
        };
        let key = self.voice_input_key_label().unwrap_or("/voice");
        let live = live_tail(&voice.live);
        Some(match voice.phase {
            VoicePhase::Recording => {
                let secs = voice.started.elapsed().as_secs();
                let levels: Vec<f32> = voice.levels.iter().copied().collect();
                let meter = braille_meter(&levels, METER_BARS);
                let heard = if live.is_empty() {
                    "listening…".to_string()
                } else {
                    live
                };
                (
                    true,
                    format!(
                        "● {}:{:02} {meter} {heard} · {key} send · Esc cancel",
                        secs / 60,
                        secs % 60
                    ),
                )
            }
            VoicePhase::Transcribing => {
                let heard = if live.is_empty() {
                    String::new()
                } else {
                    format!(" {live}")
                };
                (false, format!("◌ Transcribing…{heard} · Esc discard"))
            }
        })
    }
}
/// Updates arrive every ~80 ms while recording. Past this, the sender is gone.
const EXTERNAL_VOICE_STALE: Duration = Duration::from_secs(3);
/// Transcribing can legitimately take a while with no updates.
const EXTERNAL_TRANSCRIBING_STALE: Duration = Duration::from_secs(60);

fn external_voice_preview(
    activity: &crate::protocol::VoiceActivity,
    age: Duration,
) -> Option<crate::tui::VoiceComposerPreview> {
    use crate::protocol::VoiceActivity;
    match activity {
        VoiceActivity::Recording {
            elapsed_ms,
            levels,
            live,
        } if age <= EXTERNAL_VOICE_STALE => Some(crate::tui::VoiceComposerPreview {
            recording: true,
            elapsed_secs: elapsed_ms / 1000,
            levels: levels.clone(),
            live: live.trim().to_string(),
            hint: "release to send".to_string(),
        }),
        VoiceActivity::Transcribing { live } if age <= EXTERNAL_TRANSCRIBING_STALE => {
            Some(crate::tui::VoiceComposerPreview {
                recording: false,
                elapsed_secs: 0,
                levels: Vec::new(),
                live: live.trim().to_string(),
                hint: String::new(),
            })
        }
        _ => None,
    }
}

pub(super) fn external_voice_line(
    activity: &crate::protocol::VoiceActivity,
    age: Duration,
) -> Option<(bool, String)> {
    use crate::protocol::VoiceActivity;
    match activity {
        VoiceActivity::Recording {
            elapsed_ms,
            levels,
            live,
        } => {
            if age > EXTERNAL_VOICE_STALE {
                return None;
            }
            let secs = elapsed_ms / 1000;
            let meter = braille_meter(levels, METER_BARS);
            let live = live_tail(live);
            let heard = if live.is_empty() {
                "listening…".to_string()
            } else {
                live
            };
            Some((
                true,
                format!(
                    "● {}:{:02} {meter} {heard} · release to send",
                    secs / 60,
                    secs % 60
                ),
            ))
        }
        VoiceActivity::Transcribing { live } => {
            if age > EXTERNAL_TRANSCRIBING_STALE {
                return None;
            }
            let live = live_tail(live);
            let heard = if live.is_empty() {
                String::new()
            } else {
                format!(" {live}")
            };
            Some((false, format!("◌ Transcribing…{heard}")))
        }
        VoiceActivity::Idle => None,
    }
}
/// Normalize an RMS level to 0..=1 relative to the visible window's peak.
fn meter_height(level: f32, peak: f32) -> f32 {
    const NOISE_FLOOR: f32 = 0.002;
    const MIN_PEAK: f32 = 0.03;
    if level <= NOISE_FLOOR {
        return 0.0;
    }
    let span = (peak.max(MIN_PEAK) - NOISE_FLOOR).max(f32::EPSILON);
    ((level - NOISE_FLOOR) / span).clamp(0.0, 1.0).powf(0.55)
}

/// Pack up to `cells * 2` recent RMS levels into 2-column Braille dot bars,
/// newest on the right.
pub(super) fn braille_meter(levels: &[f32], cells: usize) -> String {
    const LEFT_COL: [u32; 4] = [0x40, 0x44, 0x46, 0x47];
    const RIGHT_COL: [u32; 4] = [0x80, 0xA0, 0xB0, 0xB8];
    let max_samples = cells * 2;
    let start = levels.len().saturating_sub(max_samples);
    let visible = &levels[start..];
    let peak = visible.iter().copied().fold(0.03f32, f32::max);
    let mut out = String::with_capacity(visible.len().div_ceil(2) * 3);
    let mut i = 0;
    if visible.len() % 2 == 1 {
        let r = RIGHT_COL[(meter_height(visible[0], peak) * 3.0).round() as usize];
        out.push(char::from_u32(0x2800 | r).unwrap_or('⣀'));
        i = 1;
    }
    while i + 1 < visible.len() {
        let l = LEFT_COL[(meter_height(visible[i], peak) * 3.0).round() as usize];
        let r = RIGHT_COL[(meter_height(visible[i + 1], peak) * 3.0).round() as usize];
        out.push(char::from_u32(0x2800 | l | r).unwrap_or('⣀'));
        i += 2;
    }
    out
}

pub(super) fn live_tail(text: &str) -> String {
    let text = text.trim();
    let count = text.chars().count();
    if count <= LIVE_TAIL_CHARS {
        return text.to_string();
    }
    let tail: String = text.chars().skip(count - LIVE_TAIL_CHARS).collect();
    format!("…{}", tail.trim_start())
}
