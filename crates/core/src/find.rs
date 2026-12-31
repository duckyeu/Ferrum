//! CEF assigns identifiers inside Chromium. Tag notifications at callback time
//! as well, so replacing a query invalidates results waiting on the UI queue.
#[derive(Default)]
pub struct FindRequests {
    generation: u64,
    active: bool,
    last_identifier: Option<i32>,
    previous_query_end: Option<i32>,
}

impl FindRequests {
    pub fn begin(&mut self, fresh: bool) {
        self.generation += 1;
        if fresh {
            self.previous_query_end = self.last_identifier;
        }
        self.active = true;
    }

    pub fn stop(&mut self) {
        self.active = false;
    }

    pub fn observe(&mut self, identifier: i32) -> Option<u64> {
        if !self.active
            || self
                .previous_query_end
                .is_some_and(|last| identifier <= last)
            || self.last_identifier.is_some_and(|last| identifier < last)
        {
            return None;
        }
        self.last_identifier = Some(identifier);
        Some(self.generation)
    }

    pub fn accepts(&self, generation: u64) -> bool {
        self.active && generation == self.generation
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacement_and_close_invalidate_queued_results() {
        let mut requests = FindRequests::default();
        requests.begin(true);
        let earlier = requests.observe(10).unwrap();
        assert!(requests.accepts(earlier));
        requests.begin(true);
        assert!(!requests.accepts(earlier));
        assert!(requests.observe(10).is_none());
        let next = requests.observe(12).unwrap();
        assert!(requests.observe(11).is_none());
        assert_eq!(requests.observe(12), Some(next));
        requests.begin(false);
        assert!(!requests.accepts(next));
        let current = requests.observe(13).unwrap();
        requests.stop();
        assert!(requests.observe(14).is_none());
        assert!(!requests.accepts(current));
    }
}
