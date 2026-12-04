//! Coalesced report writes never run on the window/input threads (portable may be on a share).
use std::{
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};
#[derive(Default)]
struct Pending {
    value: Option<(u64, serde_json::Value)>,
    submitted: u64,
    completed: u64,
    stop: bool,
    error: Option<String>,
}
pub struct Writer {
    state: Arc<(Mutex<Pending>, Condvar)>,
}
impl Writer {
    pub fn start(path: PathBuf) -> Self {
        Self::with_sink(move |value| {
            let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
            let temp = path.with_extension("json.tmp");
            std::fs::write(&temp, bytes).map_err(|e| e.to_string())?;
            std::fs::rename(temp, &path).map_err(|e| e.to_string())
        })
    }
    fn with_sink(
        mut sink: impl FnMut(&serde_json::Value) -> Result<(), String> + Send + 'static,
    ) -> Self {
        let state = Arc::new((Mutex::new(Pending::default()), Condvar::new()));
        let worker = state.clone();
        thread::spawn(move || loop {
            let (lock, cv) = &*worker;
            let (revision, value) = {
                let mut pending = lock.lock().unwrap();
                while pending.value.is_none() && !pending.stop {
                    pending = cv.wait(pending).unwrap();
                }
                let Some(value) = pending.value.take() else {
                    break;
                };
                value
            };
            let result = sink(&value);
            let mut pending = lock.lock().unwrap();
            pending.completed = revision;
            pending.error = result.err();
            cv.notify_all();
        });
        Self { state }
    }
    pub fn submit(&self, value: serde_json::Value) {
        let (lock, cv) = &*self.state;
        let mut pending = lock.lock().unwrap();
        pending.submitted += 1;
        let revision = pending.submitted;
        pending.value = Some((revision, value));
        cv.notify_one();
    }
    pub fn error(&self) -> Option<String> {
        self.state.0.lock().ok()?.error.take()
    }
    pub fn flush(&self, timeout: Duration) -> bool {
        let (lock, cv) = &*self.state;
        let deadline = Instant::now() + timeout;
        let mut pending = lock.lock().unwrap();
        let revision = pending.submitted;
        while pending.completed < revision {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            pending = cv.wait_timeout(pending, left).unwrap().0;
        }
        true
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        if let Ok(mut p) = self.state.0.lock() {
            p.stop = true;
            self.state.1.notify_one();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blocked_disk_does_not_block_ui_and_only_latest_snapshot_waits() {
        let (entered, waiting) = std::sync::mpsc::sync_channel(1);
        let (release, gate) = std::sync::mpsc::sync_channel(1);
        let (done, values) = std::sync::mpsc::channel();
        let mut first = true;
        let writer = Writer::with_sink(move |value| {
            if first {
                first = false;
                entered.send(()).unwrap();
                gate.recv().unwrap();
            }
            done.send(value.clone()).unwrap();
            Ok(())
        });
        writer.submit(serde_json::json!(0));
        waiting.recv_timeout(Duration::from_secs(2)).unwrap();
        let start = Instant::now();
        for n in 1..1000 {
            writer.submit(serde_json::json!(n));
        }
        assert!(start.elapsed() < Duration::from_millis(500));
        assert!(!writer.flush(Duration::from_millis(5)));
        release.send(()).unwrap();
        assert!(writer.flush(Duration::from_secs(2)));
        assert_eq!(
            values.try_iter().collect::<Vec<_>>(),
            vec![serde_json::json!(0), serde_json::json!(999)]
        );
    }
}
