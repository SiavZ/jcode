// Purpose: Convert mono audio into sample-timed onset, pause, resume and end events with adaptive noise estimation.
// Invariants: Retain pre-roll, ignore brief clicks and cap utterances at twenty seconds.
// Outbound module/file tree:
// crates/jcode-voice/src/continuous/segment.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-voice/src/continuous/segment.rs
// ├── crates/jcode-voice/src/continuous.rs
// ├── crates/jcode-voice/src/continuous/tests/capture.rs
// ├── crates/jcode-voice/src/continuous_capture_loop.rs
// └── crates/jcode-voice/src/continuous_tests.rs
use std::collections::VecDeque;
// Sample-clock deadlines cannot fire late after speech resumes.
pub(super) const PAUSE_MS: usize = 700;
pub(super) const COMMIT_GRACE_MS: usize = 600;
pub(super) const HARD_LIMIT_MS: usize = 20_000;
const BASE_SPEECH_RMS: f32 = 0.018;
const MAX_ACTIVE_NOISE_FLOOR: f32 = 0.05;
const RESUME_VOICED_SAMPLES: usize = 960; // 60ms at 16kHz; ignore brief clicks during trailing silence

#[derive(Default)]
pub(super) struct Segmenter {
    pending: VecDeque<i16>,
    pub(super) pre: VecDeque<i16>,
    speech_len: usize,
    voiced: usize,
    quiet: usize,
    pub(super) noise_floor: f32,
    pub(super) active: bool,
}
/// Streaming segmentation events, so transcription can start while the user speaks.
#[derive(Debug, PartialEq)]
pub(super) enum Seg {
    /// Speech onset, carrying the pre-roll and the voiced onset audio.
    Start(Vec<i16>),
    /// More audio inside the current utterance (silence tail included).
    Audio(Vec<i16>),
    Pause,
    Resume,
    /// End of utterance after the trailing silence or the length cap.
    End,
}
impl Segmenter {
    #[cfg(test)]
    pub(super) fn push(&mut self, input: &[i16]) -> Vec<Vec<i16>> {
        let mut output = Vec::new();
        let mut current = Vec::new();
        for event in self.push_stream(input) {
            match event {
                Seg::Start(audio) | Seg::Audio(audio) => current.extend(audio),
                Seg::Pause | Seg::Resume => (),
                Seg::End => output.push(std::mem::take(&mut current)),
            }
        }
        output
    }
    fn speech_threshold(&self) -> f32 {
        (self.noise_floor * 1.65)
            .max(self.noise_floor + 0.012)
            .max(BASE_SPEECH_RMS)
    }
    pub(super) fn is_voiced(&self, amplitude: f32) -> bool {
        amplitude >= self.speech_threshold()
    }
    pub(super) fn reset_utterance(&mut self) {
        self.pending.clear();
        self.pre.clear();
        self.speech_len = 0;
        self.voiced = 0;
        self.quiet = 0;
        self.active = false;
    }
    fn update_noise_floor(&mut self, frame_rms: f32, voice: bool) {
        if frame_rms < self.noise_floor {
            self.noise_floor = self.noise_floor * 0.85 + frame_rms * 0.15;
        } else if !voice {
            self.noise_floor = self.noise_floor * 0.95 + frame_rms * 0.05;
        } else {
            // Slowly adapt upward even while active so steady background noise
            // above BASE_SPEECH_RMS cannot pin the segmenter in `active` forever.
            let target = frame_rms.min(MAX_ACTIVE_NOISE_FLOOR);
            if target > self.noise_floor {
                self.noise_floor = self.noise_floor * 0.985 + target * 0.015;
            }
        }
    }
    pub(super) fn push_stream(&mut self, input: &[i16]) -> Vec<Seg> {
        let mut output = Vec::new();
        for &sample in input {
            self.pending.push_back(sample);
            if self.pending.len() < 320 {
                continue;
            }
            let frame: Vec<_> = self.pending.drain(..).collect();
            let frame_rms = rms(&frame);
            let voice = self.is_voiced(frame_rms);
            self.update_noise_floor(frame_rms, voice);
            if !self.active {
                self.pre.extend(frame.iter().copied());
                while self.pre.len() > 4800 {
                    self.pre.pop_front();
                }
                self.voiced = if voice { self.voiced + 320 } else { 0 };
                if self.voiced >= 2880 {
                    self.active = true;
                    let onset: Vec<i16> = self.pre.drain(..).collect();
                    self.speech_len = onset.len();
                    output.push(Seg::Start(onset));
                    self.voiced = 0;
                    self.quiet = 0;
                }
            } else {
                self.speech_len += frame.len();
                match output.last_mut() {
                    Some(Seg::Audio(audio)) => audio.extend(frame),
                    _ => output.push(Seg::Audio(frame)),
                }
                if voice {
                    self.voiced += 320;
                    if self.quiet == 0 || self.voiced >= RESUME_VOICED_SAMPLES {
                        if self.quiet >= PAUSE_MS * 16 {
                            output.push(Seg::Resume);
                        }
                        self.quiet = 0;
                    }
                } else {
                    self.voiced = 0;
                    self.quiet += 320;
                }
                if self.quiet == PAUSE_MS * 16 {
                    output.push(Seg::Pause);
                }
                if self.quiet >= (PAUSE_MS + COMMIT_GRACE_MS) * 16
                    || self.speech_len >= HARD_LIMIT_MS * 16
                {
                    output.push(Seg::End);
                    self.speech_len = 0;
                    self.active = false;
                    self.voiced = 0;
                    self.quiet = 0;
                }
            }
        }
        output
    }
}
pub(super) fn rms(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples
        .iter()
        .map(|s| (f64::from(*s) / 32768.0).powi(2))
        .sum::<f64>()
        / samples.len() as f64)
        .sqrt() as f32
}
