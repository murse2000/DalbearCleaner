//! Debounced background save worker used by clipboard history persistence.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

enum SaveCommand<T> {
    Save(T),
    Flush(Sender<()>),
    Shutdown,
}

/// A single background thread that coalesces rapid save requests and writes
/// only the latest snapshot after a short quiet period.
pub struct SaveWorker<T: Send + 'static> {
    tx: Sender<SaveCommand<T>>,
    handle: Option<JoinHandle<()>>,
}

impl<T: Send + 'static> SaveWorker<T> {
    pub fn spawn(
        debounce: Duration,
        save: impl Fn(&T) -> Result<(), String> + Send + 'static,
        on_error: impl Fn(String) + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let handle = thread::Builder::new()
            .name("dalbear-clipboard-save".into())
            .spawn(move || worker_loop(rx, debounce, save, on_error))
            .ok();
        Self { tx, handle }
    }

    /// Queue the newest snapshot; pending snapshots are replaced while waiting.
    pub fn schedule(&self, value: T) {
        let _ = self.tx.send(SaveCommand::Save(value));
    }

    /// Write any pending snapshot immediately and wait until it is persisted.
    pub fn flush(&mut self) {
        if self.handle.is_none() {
            return;
        }
        let (ack_tx, ack_rx) = mpsc::channel();
        if self.tx.send(SaveCommand::Flush(ack_tx)).is_ok() {
            let _ = ack_rx.recv();
        }
    }

    /// Flush pending work, then stop and join the worker thread.
    pub fn shutdown(&mut self) {
        let Some(handle) = self.handle.take() else {
            return;
        };
        let _ = self.tx.send(SaveCommand::Shutdown);
        let _ = handle.join();
    }
}

impl<T: Send + 'static> Drop for SaveWorker<T> {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn worker_loop<T: Send + 'static>(
    rx: Receiver<SaveCommand<T>>,
    debounce: Duration,
    save: impl Fn(&T) -> Result<(), String>,
    on_error: impl Fn(String),
) {
    let persist = |value: &T| {
        if let Err(err) = save(value) {
            on_error(err);
        }
    };
    let mut pending: Option<T> = None;
    loop {
        if pending.is_none() {
            match rx.recv() {
                Ok(SaveCommand::Save(value)) => pending = Some(value),
                Ok(SaveCommand::Flush(ack)) => {
                    let _ = ack.send(());
                }
                Ok(SaveCommand::Shutdown) | Err(_) => break,
            }
            if pending.is_none() {
                continue;
            }
        }
        let deadline = Instant::now() + debounce;
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            match rx.recv_timeout(deadline - now) {
                Ok(SaveCommand::Save(value)) => pending = Some(value),
                Ok(SaveCommand::Flush(ack)) => {
                    if let Some(value) = pending.take() {
                        persist(&value);
                    }
                    let _ = ack.send(());
                    break;
                }
                Ok(SaveCommand::Shutdown) => {
                    if let Some(value) = pending.take() {
                        persist(&value);
                    }
                    return;
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    if let Some(value) = pending.take() {
                        persist(&value);
                    }
                    return;
                }
            }
        }
        if let Some(value) = pending.take() {
            persist(&value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn debounces_to_latest_snapshot_and_flush_forces_write() {
        let saved = Arc::new(Mutex::new(Vec::<u32>::new()));
        let (done_tx, done_rx) = mpsc::channel();
        let saved_clone = saved.clone();
        let done = done_tx.clone();
        let mut worker = SaveWorker::spawn(
            Duration::from_millis(60),
            move |value: &u32| {
                let len = {
                    let mut guard = saved_clone.lock().unwrap();
                    guard.push(*value);
                    guard.len()
                };
                let _ = done.send(len);
                Ok(())
            },
            |_| {},
        );
        worker.schedule(1);
        worker.schedule(2);
        worker.schedule(3);
        assert_eq!(done_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
        assert_eq!(*saved.lock().unwrap(), vec![3]);

        worker.flush();
        assert!(done_rx.recv_timeout(Duration::from_millis(80)).is_err());

        worker.schedule(4);
        worker.flush();
        assert_eq!(done_rx.recv_timeout(Duration::from_secs(2)).unwrap(), 2);
        assert_eq!(*saved.lock().unwrap(), vec![3, 4]);
    }

    #[test]
    fn reports_final_error_and_saves_pending_on_drop() {
        let saved = Arc::new(Mutex::new(Vec::<u32>::new()));
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let saved_clone = saved.clone();
        let errors_clone = errors.clone();
        let worker = SaveWorker::spawn(
            Duration::from_secs(30),
            move |value: &u32| {
                saved_clone.lock().unwrap().push(*value);
                Err(format!("boom {value}"))
            },
            move |err| errors_clone.lock().unwrap().push(err),
        );
        worker.schedule(7);
        worker.schedule(8);
        drop(worker);
        assert_eq!(*saved.lock().unwrap(), vec![8]);
        assert_eq!(*errors.lock().unwrap(), vec!["boom 8".to_string()]);
    }
}
