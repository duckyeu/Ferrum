//! Tells when Ferrum has become silent.
use crate::events::{Event, Events};
use std::time::Duration;

const PAUSE: Duration = Duration::from_secs(2);

/// At most one thread, and only while a tab shows that it plays something.
#[derive(Default)]
pub struct Ears {
    busy: bool,
}

impl Ears {
    /// Sends one `Event::Sound` after a while.
    pub fn listen(&mut self, bus: &Events) {
        if self.busy {
            return;
        }
        let bus = bus.clone();
        self.busy = std::thread::Builder::new()
            .name("browser-sound".into())
            .spawn(move || {
                let root = std::process::id();
                loop {
                    std::thread::sleep(PAUSE);
                    let playing = ferrum_resources::playing(root);
                    if playing != Some(true) {
                        return bus.send(Event::Sound(playing));
                    }
                }
            })
            .is_ok();
    }
}
