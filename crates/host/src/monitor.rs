use crate::events::{Event, Events};
use ferrum_contract::{Metrics, Reading, Sample};
use ferrum_resources::Sampler;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    /// Nothing shows a measurement.
    Off,
    /// A total in the sidebar.
    Slow,
    /// The performance page.
    Fast,
}

impl Pace {
    fn interval(self) -> Duration {
        Duration::from_secs(match self {
            // Asleep until something changes.
            Self::Off => 1 << 32,
            Self::Slow => 10,
            Self::Fast => 2,
        })
    }
}

/// Pause frequent sampling when a trusted performance page is not selected.
/// The worker owns all native sampler handles and never calls into client UI.
pub struct Monitor {
    request: Option<Sender<Pace>>,
    worker: Option<JoinHandle<()>>,
    pace: Pace,
}

impl Monitor {
    pub fn start(bus: Events) -> std::io::Result<Self> {
        let (request, changes) = mpsc::channel::<Pace>();
        let worker = thread::Builder::new()
            .name("browser-sampler".into())
            .spawn(move || {
                let mut sampler = Sampler::new();
                let mut pace = Pace::Off;
                loop {
                    match changes.recv_timeout(pace.interval()) {
                        Err(RecvTimeoutError::Disconnected) => return,
                        Ok(wanted) => {
                            pace = wanted;
                            if pace == Pace::Off {
                                continue;
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                    let metrics = sampler.sample();
                    bus.send(Event::Metrics(metrics, sampler.processes().to_vec()));
                }
            })?;
        Ok(Self {
            request: Some(request),
            worker: Some(worker),
            pace: Pace::Off,
        })
    }

    pub fn pace(&mut self, pace: Pace) {
        if pace != self.pace {
            self.pace = pace;
            if let Some(tx) = &self.request {
                let _ = tx.send(pace);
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
