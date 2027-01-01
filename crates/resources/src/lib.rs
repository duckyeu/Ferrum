//! Worker-owned sampling and side-effect-free reclamation advice.
#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod low;
pub mod policy;
pub mod share;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use audio::playing;
use ferrum_contract::{Metrics, Reading};
#[cfg(windows)]
pub use low::LowMemory;

/// One process of the last sample.
#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub id: u32,
    pub private_bytes: Reading<u64>,
    /// Share of all processors since the sample before. Needs two samples.
    pub cpu_percent: Reading<f64>,
}

/// Installed memory and pressure without looking at any process.
pub fn system_memory() -> Metrics {
    let mut metrics = Metrics::default();
    #[cfg(windows)]
    windows::system_memory(&mut metrics);
    metrics
}

#[derive(Default)]
pub struct Sampler {
    #[cfg(windows)]
    previous: Option<windows::Baseline>,
    processes: Vec<Process>,
}

impl Sampler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Retain the same sampler between calls. Unsupported platforms return no readings.
    pub fn sample(&mut self) -> Metrics {
        #[cfg(windows)]
        {
            let mut metrics = Metrics::default();
            self.processes = windows::sample(&mut self.previous, &mut metrics);
            metrics
        }
        #[cfg(not(windows))]
        Metrics::default()
    }

    /// The processes behind the last sample. Empty if that was incomplete.
    pub fn processes(&self) -> &[Process] {
        &self.processes
    }
}
