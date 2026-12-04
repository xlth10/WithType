//! Only confirmed WithType insertion ranges are observed; this never writes AX.
use super::{worker_slot::WorkerSlot, *};
use crate::delivery::FocusedCorrectionField;
use std::{
    sync::{mpsc, Arc},
    thread,
    time::{Duration, Instant},
};
use tauri::Emitter;

// One bounded worker even when an accessibility provider stops responding.
static WORKER: WorkerSlot = WorkerSlot::new();
struct WorkerGuard(u64);
impl Drop for WorkerGuard {
    fn drop(&mut self) {
        WORKER.release(self.0);
    }
}
pub(super) fn cancel_active() {
    WORKER.cancel();
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Correction {
    original: String,
    edited: String,
    session_id: String,
}

pub(crate) fn start_confirmed(
    app: tauri::AppHandle,
    delivered: String,
    session_id: String,
    field: FocusedCorrectionField,
    mut anchors: Option<Anchors>,
    before: Option<String>,
    mut witnessed: bool,
    cancelled: Arc<AtomicBool>,
) {
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    WORKER.cancel();
    if !is_enabled() || delivered.trim().is_empty() || delivered.chars().count() > 12000 {
        return;
    }
    let (control_tx, control_rx) = mpsc::channel();
    if !WORKER.claim(
        generation,
        Instant::now() + Duration::from_millis(100),
        control_tx,
    ) {
        return;
    }
    let guard = WorkerGuard(generation);
    let _ = thread::Builder::new()
        .name("vocabulary-monitor".into())
        .spawn(move || {
            let _worker = guard;
            let started = Instant::now();
            let active = || {
                GENERATION.load(Ordering::SeqCst) == generation
                    && is_enabled()
                    && !cancelled.load(Ordering::SeqCst)
            };
            let mut observation = Observation::new(delivered.clone());
            let notifications = field.value_notifications();
            while active() && started.elapsed() < Duration::from_secs(60) {
                if !crate::delivery::learning_permission_granted() {
                    return;
                }
                let value = field.is_focused().then(|| field.read()).flatten();
                if !active() || !crate::delivery::learning_permission_granted() {
                    return;
                }
                let focused = field.is_focused();
                if !witnessed {
                    if !focused || started.elapsed() >= Duration::from_secs(2) {
                        return;
                    }
                    if let Some(value) = value.as_deref() {
                        if anchors
                            .as_ref()
                            .is_none_or(|a| !a.witnesses_delivery(value, &delivered))
                        {
                            if let Some(found) = before
                                .as_deref()
                                .and_then(|old| Anchors::capture(old, value, &delivered))
                            {
                                anchors = Some(found);
                            }
                        }
                        witnessed = anchors
                            .as_ref()
                            .is_some_and(|a| a.witnesses_delivery(value, &delivered));
                    }
                }
                let segment = value
                    .as_deref()
                    .and_then(|value| anchors.as_ref()?.segment(value));
                match if witnessed {
                    observation.sample(started.elapsed(), focused, segment)
                } else {
                    Observed::Pending
                } {
                    Observed::Pending => {}
                    Observed::Stop => return,
                    Observed::Correction(edited) => {
                        if active() {
                            let _ = app.emit_to(
                                "main",
                                "vocabulary-correction",
                                Correction {
                                    original: delivered,
                                    edited,
                                    session_id,
                                },
                            );
                        }
                        return;
                    }
                }
                let interval = sample_interval(started.elapsed());
                if let Some(notifications) = &notifications {
                    if !wait_for_sample(&control_rx, interval, |timeout| notifications.wait_for_change(timeout)) {
                        return;
                    }
                } else if !matches!(control_rx.recv_timeout(interval), Err(mpsc::RecvTimeoutError::Timeout)) {
                    return;
                }
            }
        });
}


fn sample_interval(elapsed: Duration) -> Duration {
    // Most immediate edits happen just after the paste. Some providers coalesce
    // AX notifications, so sample more often during that first second.
    if elapsed < Duration::from_secs(1) {
        Duration::from_millis(60)
    } else {
        Duration::from_millis(250)
    }
}

fn wait_for_sample(
    control: &mpsc::Receiver<super::worker_slot::Control>,
    poll_interval: Duration,
    mut wait_for_change: impl FnMut(Duration) -> bool,
) -> bool {
    // Keep cancellation responsive even while the notification source is idle.
    let deadline = Instant::now() + poll_interval;
    loop {
        if !matches!(control.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            return false;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || wait_for_change(remaining.min(Duration::from_millis(25))) {
            return true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::worker_slot::Control;

    #[test]
    fn immediate_post_paste_edits_have_a_shorter_sampling_gap() {
        assert_eq!(sample_interval(Duration::from_millis(999)), Duration::from_millis(60));
        assert_eq!(sample_interval(Duration::from_secs(1)), Duration::from_millis(250));
    }

    #[test]
    fn a_value_notification_wakes_the_sampler_and_cancellation_takes_priority() {
        let (send, control) = mpsc::channel();
        let mut waits = 0;
        assert!(wait_for_sample(&control, Duration::from_secs(2), |timeout| {
            assert!(timeout <= Duration::from_millis(25));
            waits += 1;
            true
        }));
        assert_eq!(waits, 1);
        send.send(Control::Cancel).unwrap();
        assert!(!wait_for_sample(&control, Duration::from_secs(2), |_| panic!("cancelled")));
        assert!(wait_for_sample(&control, Duration::ZERO, |_| panic!("poll is due")));
    }
}
