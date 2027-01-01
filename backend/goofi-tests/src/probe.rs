//! Watching an asynchronous graph from a test.
//!
//! A probe must be opened BEFORE the frame it waits for — the data services carry
//! `history_size(0)`, so a probe opened later has missed what the producer already emitted.

use goofi_core::Data;

use goofi_graph::{Graph, Uid};
use goofi_transport::{Hub, Payload, Subscriber};

/// A subscriber on one output slot — a viewer, with no privileged path into the node (§7).
pub struct OutputProbe {
    subscriber: std::cell::RefCell<Subscriber>,
    /// The newest frame seen so far. Kept because the subscriber's queue is one deep and
    /// latest-wins.
    latest: std::cell::RefCell<Option<Data>>,
    /// Frames taken so far. `latest` alone cannot tell a stopped stream from a quiet one.
    seen: std::cell::Cell<u64>,
}

impl OutputProbe {
    /// Open a probe on `(uid, slot)`. Panics for a missing node or slot, which would otherwise
    /// answer "silent" forever and read as a passing test.
    pub fn open(hub: &Hub, g: &Graph, uid: Uid, slot: &str) -> OutputProbe {
        let manifest = g.manifest(uid).unwrap_or_else(|| panic!("no node {uid}"));
        assert!(
            manifest.outputs.iter().any(|o| o.name == slot),
            "`{}` declares no output slot `{slot}`",
            manifest.type_name,
        );
        let service = goofi_bridge::output_service_of(g, uid, slot);
        OutputProbe { subscriber: std::cell::RefCell::new(hub.subscribe(&service)), latest: std::cell::RefCell::new(None), seen: std::cell::Cell::new(0) }
    }

    /// Take what waits, the newest. Answers whether anything arrived.
    fn poll(&self) -> bool {
        let Some(payload) = self.subscriber.borrow_mut().receive() else { return false };
        let decoded = match payload {
            Payload::Data(frame) | Payload::View(frame) => Some(frame),
            Payload::Wire(bytes) => goofi_codec::decode(&bytes).ok(),
        };
        // As a viewer reads it: a texture is the array of its pixels.
        match decoded.and_then(|frame| frame.pixels_as_array().ok()) {
            Some(frame) => {
                *self.latest.borrow_mut() = Some(frame);
                self.seen.set(self.seen.get() + 1);
                true
            }
            None => false,
        }
    }

    /// How many frames have arrived, looking once and waiting for nothing — so a caller can ask
    /// whether a stream STOPPED, which the newest frame alone cannot say.
    pub fn count(&self) -> u64 {
        self.poll();
        self.seen.get()
    }

    /// The newest frame seen so far, looking once and waiting for nothing.
    pub fn latest(&self) -> Option<Data> {
        self.poll();
        self.latest.borrow().clone()
    }

    /// The newest frame of a graph driven directly, its status drained at each look; a failure
    /// names what was being waited for. A [`crate::Goofi`] waits with `until`.
    pub fn expect_frame(&self, g: &mut Graph, what: &str) -> Data {
        crate::until(&format!("a frame: {what}"), || {
            g.drain_status();
            self.latest()
        })
    }

    /// Wait until a settle window passes with no frame, and answer how many have arrived.
    pub fn settled(&self, g: &crate::Goofi, what: &str) -> u64 {
        g.until(what, |g| {
            let seen = self.count();
            g.stays(|_| self.count() == seen).then_some(seen)
        })
    }

    /// Wait until a frame arrives past the ones seen so far.
    pub fn flows(&self, g: &crate::Goofi, what: &str) {
        let seen = self.count();
        g.until(what, |_| (self.count() > seen).then_some(()));
    }
}
