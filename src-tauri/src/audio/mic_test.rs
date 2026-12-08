use super::{is_silent, trim_digital_silence, voiced_sample_count, OUTPUT_RATE};
use serde::Serialize;
use std::time::Duration;

pub(super) const MAX_TEST_DURATION: Duration = Duration::from_secs(10);
const QUIET_DB: f32 = -38.0;
const MIN_PEAK_DB: f32 = -50.0;
const CLIP_SAMPLE: f32 = 0.98;
const MAX_CLIP_FRACTION: f32 = 0.005;
const MIN_CLIPPED_SAMPLES: usize = 8;

fn dbfs(amplitude: f32) -> f32 {
    20.0 * amplitude.max(0.00001).log10()
}

#[derive(Clone, Copy, Default)]
pub(super) struct Clipping {
    total: usize,
    clipped: usize,
}

impl Clipping {
    pub(super) fn add(&mut self, samples: &[f32]) {
        // Check device samples before downmixing and resampling can mask overload.
        self.total += samples.len();
        self.clipped += samples
            .iter()
            .filter(|value| value.abs() >= CLIP_SAMPLE)
            .count();
    }

    fn clipped(self) -> bool {
        self.clipped >= MIN_CLIPPED_SAMPLES
            && (self.clipped as f32 / self.total.max(1) as f32) >= MAX_CLIP_FRACTION
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Level {
    pub rms_db: f32,
    pub peak_db: f32,
    pub level_ratio: f32,
    pub clipping: bool,
}

impl Level {
    pub(super) fn measure(samples: &[f32], clipping: Clipping) -> Self {
        let (energy, peak) = samples
            .iter()
            .fold((0.0_f64, 0.0_f32), |(energy, peak), &value| {
                (energy + f64::from(value).powi(2), peak.max(value.abs()))
            });
        let rms_db = dbfs((energy / samples.len().max(1) as f64).sqrt() as f32);
        Self {
            rms_db,
            peak_db: dbfs(peak),
            level_ratio: ((rms_db + 60.0) / 60.0).clamp(0.0, 1.0),
            clipping: clipping.clipped(),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MicTestResult {
    passed: bool,
    level: &'static str,
    voiced_fraction: f32,
    rms_db: f32,
    peak_db: f32,
    message: &'static str,
}

impl MicTestResult {
    pub(super) fn device_error() -> Self {
        Self {
            passed: false,
            level: "error",
            voiced_fraction: 0.0,
            rms_db: dbfs(0.0),
            peak_db: dbfs(0.0),
            message: "无法读取麦克风，请检查系统麦克风权限和设备连接，或切换麦克风。",
        }
    }

    pub(super) fn evaluate(samples: &[f32], clipping: Clipping, accepted: bool) -> Self {
        let samples = trim_digital_silence(samples);
        let voiced_fraction = voiced_sample_count(samples) as f32 / samples.len().max(1) as f32;
        let overall = Level::measure(samples, clipping);
        // Measure speech-level RMS over windows with sustained signal. Pauses
        // count towards the shared silence gate, but should not dilute the RMS.
        let window = OUTPUT_RATE as usize / 50;
        let (energy, count) = samples
            .chunks(window)
            .filter(|chunk| voiced_sample_count(chunk) >= window / 10)
            .flatten()
            .fold((0.0_f64, 0_usize), |(sum, count), &sample| {
                (sum + f64::from(sample).powi(2), count + 1)
            });
        let rms_db = if count == 0 {
            overall.rms_db
        } else {
            dbfs((energy / count as f64).sqrt() as f32)
        };
        let (level, message) = if overall.clipping {
            (
                "clipping",
                "输入音量过大，可能出现爆音。请适当调低系统输入音量后再试。",
            )
        } else if is_silent(samples) || overall.peak_db < MIN_PEAK_DB {
            (
                "silent",
                "未检测到有效人声，请检查系统麦克风权限、设备静音开关，或切换麦克风。",
            )
        } else if rms_db < QUIET_DB || !accepted {
            (
                "too_low",
                "有效收音偏弱。请靠近麦克风或调高系统输入音量，然后用正常音量多说几个字。",
            )
        } else {
            ("good", "收音已达到语音转录要求。")
        };
        Self {
            passed: level == "good",
            level,
            voiced_fraction,
            rms_db,
            peak_db: overall.peak_db,
            message,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(samples: &[f32], accepted: bool) -> MicTestResult {
        let mut clipping = Clipping::default();
        clipping.add(samples);
        MicTestResult::evaluate(samples, clipping, accepted)
    }

    #[test]
    fn uses_the_recording_silence_gate_and_rejects_short_impulses() {
        let mut samples = vec![0.0; OUTPUT_RATE as usize];
        samples[8000] = 0.9;
        assert_eq!(report(&samples, false).level, "silent");
        samples.fill(0.02);
        assert_eq!(report(&samples, false).level, "too_low");
    }

    #[test]
    fn pauses_do_not_dilute_speech_rms() {
        let mut samples = vec![0.0; OUTPUT_RATE as usize * 5];
        samples[8000..16000].fill(0.02);
        let result = report(&samples, true);
        assert!(result.passed);
        assert!((result.rms_db + 33.9794).abs() < 0.01);
        assert!(result.voiced_fraction > 0.01 && result.voiced_fraction < 1.0);
    }

    #[test]
    fn distinguishes_quiet_signal_clipping_and_device_failure() {
        assert_eq!(report(&[0.006; 5000], true).level, "too_low");
        assert_eq!(report(&[0.99; 5000], true).level, "clipping");
        let mut clipping = Clipping::default();
        clipping.add(&[0.99; 5000]);
        assert_eq!(
            MicTestResult::evaluate(&[0.2; 5000], clipping, true).level,
            "clipping"
        );
        assert_eq!(MicTestResult::device_error().level, "error");
        assert!(report(&[], false).rms_db.is_finite());
    }
}
