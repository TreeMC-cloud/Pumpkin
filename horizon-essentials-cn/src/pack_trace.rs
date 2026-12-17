//! Bounded, per-boot resource-pack diagnostics. No player, network or URL fields.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};

static CLOCK: AtomicU64 = AtomicU64::new(0);
static TRACE: LazyLock<Mutex<Trace>> = LazyLock::new(Default::default);
#[derive(Default)]
struct Trace {
    events: VecDeque<String>,
    dirty: bool,
}
fn stage(status: i32) -> &'static str {
    match status {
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
    fn record(&mut self, tick: u64, id: u128, status: i32) {
        if self.events.len() >= 64 {
            self.events.pop_front();
        }
        self.events.push_back(format!(
            "{tick}\t{:08x}\t{status}\t{}\n",
            id >> 96,
            stage(status)
        ));
        self.dirty = true;
    }
    fn snapshot(&mut self) -> Option<String> {
        if !self.dirty {
            return None;
        }
        self.dirty = false;
        let mut buf = String::from("boot_tick\tpack_sha1_prefix\tcode\tstage\n");
        for line in &self.events {
            buf.push_str(line);
        }
        Some(buf)
    }
}
pub(crate) fn record(id: u128, status: i32) {
    TRACE.lock().unwrap_or_else(|e| e.into_inner()).record(
        CLOCK.load(Ordering::Relaxed),
        id,
        status,
    );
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
        for i in 0..100 {
            t.record(i, 0, 2);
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
        t.record(20, 0x06c02bb1be5e66c13685c749d62ec583, 3);
        assert_eq!(
            t.snapshot().unwrap().lines().last(),
            Some("20\t06c02bb1\t3\taccepted")
        );
    }
}
