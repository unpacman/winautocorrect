//! Hold keys typed while a word is being fixed, then replay them in order.
//!
//! This is the idea behind AutoCorrect2's `InputBuffer` (Descolada, AutoHotkey forum t=122865):
//! when the word before a delimiter may be corrected, keys the user types during the short time it
//! takes to decide and send the fix are captured and replayed afterwards. Without it a fast typist
//! either loses the fix (the freshness check sees newer keys and aborts) or, worse, gets keys mixed
//! into the middle of the fix.
//!
//! The state here is platform-agnostic so it can be unit-tested; the Windows keyboard hook owns one
//! instance on its own thread. The hook never allocates: held keys live in a fixed ring.
//!
//! Life cycle:
//! 1. A delimiter key-down passes through the hook and is queued for the pipeline with sequence
//!    number `n`; the hook calls [`InputHold::wait_for`]`(n)`.
//! 2. Every key (down or up) that reaches the hook while waiting is held ([`HoldVerdict::Hold`]).
//! 3. When the worker has finished event `n` (decision and any replacement sent), the host thread
//!    calls [`InputHold::on_processed`]; if that ends the wait, it takes a batch with
//!    [`InputHold::take_batch`] and replays it with a replay tag.
//! 4. Replayed keys reach the hook again; they pass through, are reported to the pipeline as normal
//!    typing, and are counted with [`InputHold::on_replayed`]. A batch stops after the first
//!    delimiter key-down, so the word it ends gets its own wait (step 1) before later keys go out.
//! 5. A deadline ([`HOLD_DEADLINE_MS`]) releases everything if the worker is slow, so typing can
//!    never stall for long.

/// Held key events at most. A person cannot type this many in one hold; when it is full, later
/// keys pass through unheld (order may then differ, but no key is lost).
pub const HOLD_CAPACITY: usize = 256;

/// Longest time keys are held while waiting for the worker. Deciding a word normally takes a few
/// milliseconds; this only bounds the worst case (a slow focus probe, a stalled worker).
pub const HOLD_DEADLINE_MS: u64 = 150;

/// Replayed keys that never come back to the hook (another hook swallowed them, the session
/// locked) stop counting as "in flight" after this long.
pub const REPLAY_STALE_MS: u64 = 1_000;

/// One key event as the hook saw it, enough to send it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HeldKey {
    /// Virtual-key code (`VK_PACKET` for injected Unicode).
    pub vk: u16,
    /// Hardware scan code (or the UTF-16 unit for `VK_PACKET`).
    pub scan: u16,
    /// The key is an extended key (right Ctrl/Alt, arrows, numpad Enter...).
    pub extended: bool,
    /// Key release rather than press.
    pub key_up: bool,
    /// The event was injected by other software (kept so it is still treated as untrackable).
    pub foreign_injected: bool,
    /// Press of a key that usually ends a word (space, Enter, Tab, punctuation). Only a hint
    /// for where a replay batch stops; classification happens again when it is replayed.
    pub delimiter_hint: bool,
}

/// What the hook does with a key that reached it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldVerdict {
    /// Let it through now.
    Pass,
    /// It was stored; swallow it (it will be replayed).
    Hold,
}

/// What the host should do after a replayed key came back through the hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterReplay {
    /// Nothing: more of the batch is on its way, or a new wait has started.
    Nothing,
    /// The batch is done, no wait is pending and keys are still held: send the next batch.
    SendNext,
}

/// Hold/replay state for the keyboard hook thread.
#[derive(Debug)]
pub struct InputHold {
    ring: [HeldKey; HOLD_CAPACITY],
    head: usize,
    len: usize,
    waiting_for: Option<u64>,
    wait_since_ms: u64,
    in_flight: usize,
    replay_since_ms: u64,
    enabled: bool,
}

impl Default for InputHold {
    fn default() -> Self {
        Self::new()
    }
}

impl InputHold {
    pub const fn new() -> Self {
        Self {
            ring: [HeldKey {
                vk: 0,
                scan: 0,
                extended: false,
                key_up: false,
                foreign_injected: false,
                delimiter_hint: false,
            }; HOLD_CAPACITY],
            head: 0,
            len: 0,
            waiting_for: None,
            wait_since_ms: 0,
            in_flight: 0,
            replay_since_ms: 0,
            enabled: true,
        }
    }

    /// Turns holding on or off. Turning it off ends any wait (held keys are still released by
    /// the next [`InputHold::take_batch`]).
    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
        if !on {
            self.waiting_for = None;
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Number of held key events.
    pub fn held(&self) -> usize {
        self.len
    }

    /// Sequence number being waited for, if any.
    pub fn waiting_for(&self) -> Option<u64> {
        self.waiting_for
    }

    /// Replayed events not yet seen by the hook.
    pub fn in_flight(&self) -> usize {
        self.in_flight
    }

    /// True while new keys must be held: waiting for the worker, a replay is still passing
    /// through, or earlier keys are still held (order must be kept).
    pub fn is_active(&self) -> bool {
        self.waiting_for.is_some() || self.in_flight > 0 || self.len > 0
    }

    /// A key from the user (or other software) reached the hook. Replayed keys must not come
    /// here; they go to [`InputHold::on_replayed`].
    pub fn on_live_key(&mut self, key: HeldKey) -> HoldVerdict {
        if !self.is_active() || self.len == HOLD_CAPACITY {
            return HoldVerdict::Pass;
        }
        let idx = (self.head + self.len) % HOLD_CAPACITY;
        self.ring[idx] = key;
        self.len += 1;
        HoldVerdict::Hold
    }

    /// Holds a key even though no wait is running yet: used for an Enter or Tab press that must
    /// reach the app only after the word before it is handled. The caller then starts the wait.
    /// False (key not held, let it through) when holding is off or the ring is full.
    pub fn hold_now(&mut self, key: HeldKey) -> bool {
        if !self.enabled || self.len == HOLD_CAPACITY {
            return false;
        }
        let idx = (self.head + self.len) % HOLD_CAPACITY;
        self.ring[idx] = key;
        self.len += 1;
        true
    }

    /// Starts (or extends) a wait for the worker to finish event `seq`. Returns true when the
    /// host should arm its deadline timer.
    pub fn wait_for(&mut self, seq: u64, now_ms: u64) -> bool {
        if !self.enabled || seq == 0 {
            return false;
        }
        self.waiting_for = Some(self.waiting_for.map_or(seq, |w| w.max(seq)));
        self.wait_since_ms = now_ms;
        true
    }

    /// The worker finished event `seq`. True when that ends the wait (then send a batch).
    pub fn on_processed(&mut self, seq: u64) -> bool {
        match self.waiting_for {
            Some(w) if seq >= w => {
                self.waiting_for = None;
                true
            }
            _ => false,
        }
    }

    /// Ends the wait early (mouse press, focus change, hold switched off). True if one was
    /// pending.
    pub fn cancel_wait(&mut self) -> bool {
        self.waiting_for.take().is_some()
    }

    /// Deadline check, from the host timer. True when a wait ran out (then send a batch).
    /// Also forgets replayed keys that never came back.
    pub fn on_tick(&mut self, now_ms: u64) -> bool {
        if self.in_flight > 0 && now_ms.saturating_sub(self.replay_since_ms) >= REPLAY_STALE_MS {
            self.in_flight = 0;
        }
        match self.waiting_for {
            Some(_) if now_ms.saturating_sub(self.wait_since_ms) >= HOLD_DEADLINE_MS => {
                self.waiting_for = None;
                true
            }
            _ => false,
        }
    }

    /// Moves the next batch of held keys into `out` (cleared first): everything up to and
    /// including the first delimiter press, or all of them. Returns nothing while a wait or an
    /// earlier batch is still pending. The caller must report how many events it actually sent
    /// with [`InputHold::mark_sent`].
    pub fn take_batch(&mut self, out: &mut Vec<HeldKey>) {
        out.clear();
        if self.waiting_for.is_some() || self.in_flight > 0 {
            return;
        }
        while self.len > 0 {
            let key = self.ring[self.head];
            self.head = (self.head + 1) % HOLD_CAPACITY;
            self.len -= 1;
            out.push(key);
            if key.delimiter_hint && !key.key_up {
                break;
            }
        }
        if self.len == 0 {
            self.head = 0;
        }
    }

    /// Records that `count` replayed events were handed to the OS.
    pub fn mark_sent(&mut self, count: usize, now_ms: u64) {
        self.in_flight = count;
        self.replay_since_ms = now_ms;
    }

    /// A replayed key came back through the hook (after it was reported to the pipeline and,
    /// for a delimiter, after [`InputHold::wait_for`] was called for it).
    pub fn on_replayed(&mut self) -> AfterReplay {
        self.in_flight = self.in_flight.saturating_sub(1);
        if self.in_flight == 0 && self.waiting_for.is_none() && self.len > 0 {
            AfterReplay::SendNext
        } else {
            AfterReplay::Nothing
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(vk: u16, up: bool, delim: bool) -> HeldKey {
        HeldKey {
            vk,
            scan: vk,
            key_up: up,
            delimiter_hint: delim && !up,
            ..HeldKey::default()
        }
    }

    /// Replays one batch the way the host + hook would, collecting what reached the app and
    /// starting a wait after each replayed delimiter (as the hook does).
    fn replay_batch(h: &mut InputHold, now: u64, next_seq: &mut u64, app: &mut Vec<HeldKey>) {
        let mut batch = Vec::new();
        h.take_batch(&mut batch);
        h.mark_sent(batch.len(), now);
        for k in batch {
            app.push(k);
            if !k.key_up {
                *next_seq += 1;
                if k.delimiter_hint {
                    h.wait_for(*next_seq, now);
                }
            }
            let _ = h.on_replayed();
        }
    }

    #[test]
    fn idle_hold_passes_everything() {
        let mut h = InputHold::new();
        assert!(!h.is_active());
        assert_eq!(h.on_live_key(key(0x41, false, false)), HoldVerdict::Pass);
        assert_eq!(h.on_live_key(key(0x41, true, false)), HoldVerdict::Pass);
        assert_eq!(h.held(), 0);
    }

    #[test]
    fn keys_after_a_delimiter_wait_for_the_worker_then_replay_in_order() {
        let mut h = InputHold::new();
        assert!(h.wait_for(7, 1000));
        // "x" down/up and space-up typed while the worker decides.
        let typed = [
            key(0x20, true, true),
            key(0x58, false, false),
            key(0x58, true, false),
        ];
        for k in typed {
            assert_eq!(h.on_live_key(k), HoldVerdict::Hold);
        }
        // An older event finishing does not release.
        assert!(!h.on_processed(6));
        let mut out = Vec::new();
        h.take_batch(&mut out);
        assert!(out.is_empty(), "nothing goes out while waiting");
        assert!(h.on_processed(7));
        h.take_batch(&mut out);
        assert_eq!(out, typed.to_vec());
        h.mark_sent(out.len(), 1005);
        assert!(
            h.is_active(),
            "keys typed during the replay must still be held"
        );
        assert_eq!(h.on_live_key(key(0x59, false, false)), HoldVerdict::Hold);
        assert_eq!(h.on_replayed(), AfterReplay::Nothing);
        assert_eq!(h.on_replayed(), AfterReplay::Nothing);
        assert_eq!(h.on_replayed(), AfterReplay::SendNext);
        h.take_batch(&mut out);
        assert_eq!(out, vec![key(0x59, false, false)]);
        h.mark_sent(1, 1006);
        assert_eq!(h.on_replayed(), AfterReplay::Nothing);
        assert!(!h.is_active());
    }

    #[test]
    fn a_batch_stops_after_the_first_delimiter_so_each_word_gets_its_turn() {
        let mut h = InputHold::new();
        h.wait_for(1, 0);
        // "ab cd" typed during the first wait.
        let typed = [
            key(0x41, false, false),
            key(0x42, false, false),
            key(0x20, false, true),
            key(0x43, false, false),
            key(0x44, false, false),
        ];
        for k in typed {
            assert_eq!(h.on_live_key(k), HoldVerdict::Hold);
        }
        assert!(h.on_processed(1));
        let mut seq = 1;
        let mut app = Vec::new();
        replay_batch(&mut h, 10, &mut seq, &mut app);
        assert_eq!(app, typed[..3].to_vec(), "first batch ends with the space");
        assert_eq!(
            h.waiting_for(),
            Some(4),
            "the replayed space starts a new wait"
        );
        assert_eq!(h.held(), 2);
        let mut out = Vec::new();
        h.take_batch(&mut out);
        assert!(out.is_empty());
        assert!(h.on_processed(4));
        replay_batch(&mut h, 20, &mut seq, &mut app);
        assert_eq!(app, typed.to_vec(), "every key arrives once, in order");
        assert!(!h.is_active());
    }

    #[test]
    fn deadline_releases_when_the_worker_is_slow() {
        let mut h = InputHold::new();
        h.wait_for(3, 1000);
        h.on_live_key(key(0x41, false, false));
        assert!(!h.on_tick(1000 + HOLD_DEADLINE_MS - 1));
        assert!(h.on_tick(1000 + HOLD_DEADLINE_MS));
        let mut out = Vec::new();
        h.take_batch(&mut out);
        assert_eq!(out.len(), 1);
        // A late "processed" for the old wait does nothing.
        assert!(!h.on_processed(3));
    }

    #[test]
    fn replayed_keys_that_never_return_stop_blocking() {
        let mut h = InputHold::new();
        let mut out = Vec::new();
        h.wait_for(1, 0);
        h.on_live_key(key(0x41, false, false));
        h.on_processed(1);
        h.take_batch(&mut out);
        h.mark_sent(out.len(), 50);
        assert!(h.is_active());
        h.on_tick(50 + REPLAY_STALE_MS);
        assert!(!h.is_active());
    }

    #[test]
    fn full_ring_passes_keys_instead_of_losing_them() {
        let mut h = InputHold::new();
        h.wait_for(1, 0);
        for _ in 0..HOLD_CAPACITY {
            assert_eq!(h.on_live_key(key(0x41, false, false)), HoldVerdict::Hold);
        }
        assert_eq!(h.on_live_key(key(0x42, false, false)), HoldVerdict::Pass);
        assert!(h.on_processed(1));
        let mut out = Vec::new();
        h.take_batch(&mut out);
        assert_eq!(out.len(), HOLD_CAPACITY);
        assert_eq!(h.held(), 0);
    }

    #[test]
    fn disabled_hold_never_waits_and_waits_only_grow() {
        let mut h = InputHold::new();
        h.set_enabled(false);
        assert!(!h.wait_for(5, 0));
        assert!(!h.is_active());
        h.set_enabled(true);
        assert!(!h.wait_for(0, 0), "seq 0 means the event was not queued");
        h.wait_for(9, 0);
        h.wait_for(4, 0);
        assert_eq!(h.waiting_for(), Some(9));
        assert!(h.cancel_wait());
        assert!(!h.is_active());
    }

    #[test]
    fn a_held_enter_goes_out_after_the_word_and_its_key_up_follows_it() {
        let mut h = InputHold::new();
        let enter = key(0x0D, false, true);
        assert!(h.hold_now(enter));
        assert!(h.wait_for(3, 0));
        // Its key-up arrives while waiting: held behind it.
        assert_eq!(h.on_live_key(key(0x0D, true, true)), HoldVerdict::Hold);
        let mut out = Vec::new();
        h.take_batch(&mut out);
        assert!(out.is_empty(), "nothing before the worker is done");
        assert!(h.on_processed(3));
        h.take_batch(&mut out);
        assert_eq!(out, vec![enter], "the press goes first, alone");
        h.mark_sent(out.len(), 1);
        assert_eq!(h.on_replayed(), AfterReplay::SendNext);
        h.take_batch(&mut out);
        assert_eq!(out, vec![key(0x0D, true, true)]);
        // Holding off: never held.
        let mut off = InputHold::new();
        off.set_enabled(false);
        assert!(!off.hold_now(enter));
    }

}
