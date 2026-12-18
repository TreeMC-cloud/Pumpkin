//! Bounded, per-boot resource-pack diagnostics. No player, network or URL fields.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};

static CLOCK: AtomicU64 = AtomicU64::new(0);
static NEXT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy)]
pub(crate) struct Attempt {
    pub(crate) pack: u128,
    pub(crate) status: i32,
    number: u64,
    start: u64,
}

impl Attempt {
    pub(crate) fn begin(pack: u128, status: i32) -> Self {
        let attempt = Self {
            pack,
            status,
            number: NEXT.fetch_add(1, Ordering::Relaxed),
            start: CLOCK.load(Ordering::Relaxed),
        };
        attempt.log(status);
        attempt
    }

    pub(crate) fn update(&mut self, status: i32) -> bool {
        if self.status == status {
            return false;
        }
        self.status = status;
        self.log(status);
        true
    }

    pub(crate) fn finish(self) {
        if matches!(self.status, -1 | 3 | 4) {
            self.log(-3);
        }
    }

    fn log(self, status: i32) {
        TRACE.lock().unwrap_or_else(|e| e.into_inner()).record(
            CLOCK.load(Ordering::Relaxed),
            self,
            status,
        );
    }
}
static TRACE: LazyLock<Mutex<Trace>> = LazyLock::new(Default::default);
#[derive(Default)]
struct Trace {
    events: VecDeque<String>,
    dirty: bool,
}
fn stage(status: i32) -> &'static str {
    match status {
        -3 => "ended_pending",
        -2 => "offer_failed",
        -1 => "offered",
        0 => "applied",
        1 => "declined",
        2 => "download_failed",
        3 => "accepted",
        4 => "downloaded",
        5 => "invalid_url",
        6 => "reload_failed",
        7 => "discarded",
        _ => "unknown",
    }
}
impl Trace {
    fn record(&mut self, tick: u64, attempt: Attempt, status: i32) {
        if self.events.len() >= 64 {
            self.events.pop_front();
        }
        self.events.push_back(format!(
            "{tick}\t{:08x}\t{status}\t{}\t{}\t{}\n",
            attempt.pack >> 96,
            stage(status),
            attempt.number,
            tick.saturating_sub(attempt.start)
        ));
        self.dirty = true;
    }
    fn snapshot(&mut self) -> Option<String> {
        if !self.dirty {
            return None;
        }
        self.dirty = false;
        let mut buf =
            String::from("boot_tick\tpack_sha1_prefix\tcode\tstage\tattempt\telapsed_ticks\n");
        for line in &self.events {
            buf.push_str(line);
        }
        Some(buf)
    }
}
#[cfg(not(test))]
pub(crate) fn tick(host: &dyn mod_api::ServerHost) {
    if CLOCK.fetch_add(1, Ordering::Relaxed) % 40 != 0 {
        return;
    }
    let snapshot = TRACE.lock().unwrap_or_else(|e| e.into_inner()).snapshot();
    if let Some(data) = snapshot {
        let Ok(path) = mod_api::ConfigPath::new("pack-events.tsv") else {
            return;
        };
        if host.data_files().write(&path, data.as_bytes()).is_err() {
            TRACE.lock().unwrap_or_else(|e| e.into_inner()).dirty = true;
        }
    }
}
#[cfg(test)]
pub(crate) fn tick<T: ?Sized>(_: &T) {}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded() {
        let mut t = Trace::default();
        let attempt = Attempt::begin(0, -1);
        for i in 0..100 {
            t.record(i, attempt, 2);
        }
        let s = t.snapshot().unwrap();
        assert_eq!(s.lines().count(), 65);
        assert!(s.lines().nth(1).unwrap().starts_with("36\t"));
        assert!(t.snapshot().is_none());
    }
    #[test]
    fn stages() {
        assert_eq!(stage(2), "download_failed");
        assert_eq!(stage(6), "reload_failed");
        assert_eq!(stage(1), "declined");
        assert_eq!(stage(0), "applied");
    }
    #[test]
    fn fixed_fields() {
        let mut t = Trace::default();
        let a = Attempt {
            pack: 0x06c02bb1be5e66c13685c749d62ec583,
            number: 7,
            start: 12,
            status: -1,
        };
        t.record(20, a, 3);
        assert_eq!(
            t.snapshot().unwrap().lines().last(),
            Some("20\t06c02bb1\t3\taccepted\t7\t8")
        );
    }

    #[test]
    fn overlapping_offers_and_retry() {
        let mut a = Attempt::begin(9, -1);
        let mut b = Attempt::begin(9, -1);
        assert_ne!(a.number, b.number);
        assert!(a.update(3));
        assert!(!a.update(3));
        assert!(b.update(0));
        a.finish();
        b.finish();
        let retry = Attempt::begin(9, -1);
        assert_ne!(retry.number, a.number);
        let events = TRACE.lock().unwrap();
        let ended = |n| {
            events
                .events
                .iter()
                .any(|e| e.contains(&format!("\tended_pending\t{n}\t")))
        };
        assert!(ended(a.number));
        assert!(!ended(b.number));
    }
}
