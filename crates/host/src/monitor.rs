use crate::events::{Event, Events};
use ferrum_contract::{Metrics, Reading, Sample};
use ferrum_resources::Sampler;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Pause frequent sampling when a trusted performance page is not selected.
/// The worker owns all native sampler handles and never calls into client UI.
pub struct Monitor {
    request: Option<Sender<bool>>,
    worker: Option<JoinHandle<()>>,
    visible: bool,
}

impl Monitor {
    pub fn start(bus: Events) -> std::io::Result<Self> {
        let (request, changes) = mpsc::channel::<bool>();
        let worker = thread::Builder::new()
            .name("browser-sampler".into())
            .spawn(move || {
                let mut sampler = Sampler::new();
                let mut visible = false;
                loop {
                    let interval = Duration::from_secs(if visible { 2 } else { 30 });
                    match changes.recv_timeout(interval) {
                        Err(RecvTimeoutError::Disconnected) => return,
                        Ok(shown) => {
                            visible = shown;
                            if !visible {
                                continue;
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                    bus.send(Event::Metrics(sampler.sample()));
                }
            })?;
        Ok(Self {
            request: Some(request),
            worker: Some(worker),
            visible: false,
        })
    }

    pub fn visibility(&mut self, visible: bool) {
        if visible != self.visible {
            self.visible = visible;
            if let Some(tx) = &self.request {
                let _ = tx.send(visible);
            }
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.request.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub fn elapsed(timer: Instant) -> u64 {
    u64::try_from(timer.elapsed().as_millis()).unwrap_or(u64::MAX)
}

pub fn merge(previous: &mut Metrics, mut now: Metrics, startup: Instant) {
    now.startup_ms = std::mem::replace(&mut previous.startup_ms, Reading::Unavailable);
    now.last_restore_ms = std::mem::replace(&mut previous.last_restore_ms, Reading::Unavailable);
    now.samples = std::mem::take(&mut previous.samples);
    if now.samples.len() >= 90 {
        now.samples.remove(0);
    }
    now.samples.push(Sample {
        elapsed_ms: elapsed(startup),
        private_bytes: now.private_bytes.clone(),
        cpu_percent: now.cpu_percent.clone(),
    });
    *previous = now;
}
