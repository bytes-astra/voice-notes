use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::gated_audio_warning;
use crate::asr::{AsrSession, StreamEvent, NO_SEGMENT_WARN_SECONDS, SAMPLE_RATE};
use crate::log;

const HOLD: Duration = Duration::from_millis(700);
const PREROLL_SAMPLES: usize = SAMPLE_RATE as usize * 2 / 5;

/// 本地流式与云端客户端断句共享的门控。时钟由录音循环推进一次；
/// 重放预录时，必须使用当时记录的终点。
pub(super) struct SpeechGate {
    label: &'static str,
    last_voice: Instant,
    active: bool,
    preroll: Vec<f32>,
    preroll_end: usize,
    gated_seconds: f32,
    gated_peak: f32,
}

impl SpeechGate {
    pub(super) fn new(label: &'static str) -> Self {
        Self {
            label,
            last_voice: Instant::now(),
            active: false,
            preroll: Vec::new(),
            preroll_end: 0,
            gated_seconds: 0.0,
            gated_peak: 0.0,
        }
    }

    fn speaking_at(&mut self, detected: bool, now: Instant) -> bool {
        if detected {
            self.last_voice = now;
        }
        now.duration_since(self.last_voice) < HOLD
    }

    pub(super) fn process(
        &mut self,
        session: &mut impl AsrSession,
        samples: &[f32],
        end: usize,
        detected: bool,
        discard: &AtomicBool,
        mut emit: impl FnMut(Vec<StreamEvent>),
    ) {
        let discarded = || discard.load(Ordering::Relaxed);
        if self.speaking_at(detected, Instant::now()) {
            if !self.active && !self.preroll.is_empty() && !discarded() {
                emit(session.push_at(&self.preroll, self.preroll_end));
                self.preroll.clear();
            }
            self.active = true;
            self.gated_seconds = 0.0;
            self.gated_peak = 0.0;
            if !discarded() {
                emit(session.push(samples));
            }
            return;
        }

        if self.active {
            self.active = false;
            if !discarded() {
                emit(session.force_end());
            }
        }
        self.gated_seconds += samples.len() as f32 / SAMPLE_RATE as f32;
        self.gated_peak = samples
            .iter()
            .fold(self.gated_peak, |peak, s| peak.max(s.abs()));
        if self.gated_seconds >= NO_SEGMENT_WARN_SECONDS {
            if let Some(message) =
                gated_audio_warning(self.label, self.gated_seconds, self.gated_peak)
            {
                log::warn(message);
                if !discarded() {
                    emit(vec![StreamEvent::SilentHint]);
                }
            }
            self.gated_seconds = 0.0;
            self.gated_peak = 0.0;
        }

        // 只复制下一次开口还能用到的样本，大批静音也只占一个预录窗口。
        let keep = samples.len().min(PREROLL_SAMPLES);
        let excess = (self.preroll.len() + keep).saturating_sub(PREROLL_SAMPLES);
        self.preroll.drain(..excess);
        self.preroll
            .extend_from_slice(&samples[samples.len() - keep..]);
        self.preroll_end = end;
    }
}

#[cfg(test)]
mod tests;
