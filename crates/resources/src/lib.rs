//! Worker-owned sampling and side-effect-free reclamation advice.
#[cfg(windows)]
mod audio;
pub mod policy;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use audio::playing;

use ferrum_contract::Metrics;

#[derive(Default)]
pub struct Sampler {
    #[cfg(windows)]
    previous: Option<windows::Baseline>,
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
            windows::sample(&mut self.previous, &mut metrics);
            metrics
        }
        #[cfg(not(windows))]
        Metrics::default()
    }
}
