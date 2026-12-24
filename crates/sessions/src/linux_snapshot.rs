//! One user-initiated read on a separate SSH channel. Never write into a PTY.
use super::{SessionHandle, SessionKind};
use std::sync::Arc;
use std::time::Duration;

// No interpolation, server-side files, sudo, daemons or shell history.
// Only numeric values cross the UI boundary. Keep fields independent of locale.
const QUERY: &str = r#"export LC_ALL=C
test -r /proc/uptime && test -r /proc/loadavg && test -r /proc/meminfo || exit 1
awk 'FNR==1 {print $1}' /proc/uptime
awk 'FNR==1 {print $1,$2,$3}' /proc/loadavg
awk '/^MemTotal:/ {t=$2} /^MemAvailable:/ {a=$2} END {print t,a}' /proc/meminfo
df -Pk / | awk 'NR==2 {print $2,$3}'"#;

#[derive(Clone, Copy, Debug)]
pub struct LinuxSnapshot {
    pub uptime_seconds: u64,
    pub load: [f64; 3],
    pub memory_total_kib: u64,
    pub memory_available_kib: u64,
    pub root_total_kib: u64,
    pub root_used_kib: u64,
}

fn parse(bytes: &[u8]) -> Option<LinuxSnapshot> {
    let mut fields = std::str::from_utf8(bytes).ok()?.split_ascii_whitespace();
    let seconds = fields.next()?.split('.').next()?.parse().ok()?;
    let load: [f64; 3] = [
        fields.next()?.parse().ok()?,
        fields.next()?.parse().ok()?,
        fields.next()?.parse().ok()?,
    ];
    let memory_total_kib = fields.next()?.parse().ok()?;
    let memory_available_kib = fields.next()?.parse().ok()?;
    let root_total_kib = fields.next()?.parse().ok()?;
    let root_used_kib = fields.next()?.parse().ok()?;
    if fields.next().is_some()
        || !load.iter().all(|n| n.is_finite() && *n >= 0.0 && *n < 1e9)
        || memory_total_kib == 0
        || memory_available_kib > memory_total_kib
        || root_total_kib == 0
        || root_used_kib > root_total_kib
    {
        return None;
    }
    Some(LinuxSnapshot {
        uptime_seconds: seconds,
        load,
        memory_total_kib,
        memory_available_kib,
        root_total_kib,
        root_used_kib,
    })
}

struct Pending(SessionHandle);
impl Drop for Pending {
    fn drop(&mut self) {
        self.0.session.lock().snapshot_pending = false;
    }
}

impl SessionHandle {
    /// Explicit request only. Never follow a reconnect to a new login.
    pub fn linux_snapshot(&self) -> Option<tokio::task::JoinHandle<Option<LinuxSnapshot>>> {
        if self.kind() != SessionKind::Ssh {
            return None;
        }
        let remote = self.live_remote()?;
        {
            let mut state = self.session.lock();
            if state.snapshot_pending {
                return None;
            }
            state.snapshot_pending = true;
        }
        let pending = Pending(self.clone());
        Some(self.spawn(async move {
            let guard = pending;
            let current = || {
                guard
                    .0
                    .live_remote()
                    .is_some_and(|conn| Arc::ptr_eq(&conn, &remote))
            };
            if !current() {
                return None;
            }
            // The SSH layer closes its channel on its own deadline. Allow
            // that close to finish before cancelling a stuck transport.
            let timeout = Duration::from_secs(5);
            let output = tokio::time::timeout(
                timeout + Duration::from_secs(2),
                remote.exec(QUERY.to_owned(), timeout, 1024),
            )
            .await
            .ok()?
            .ok()?;
            if !current() || output.truncated || output.timed_out || output.exit_status != Some(0) {
                return None;
            }
            parse(&output.stdout)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_complete_numeric_snapshot_is_shown() {
        let snapshot = parse(b"987.42\n0.1 0.2 0.3\n4096 3000\n9000 1200\n").unwrap();
        assert_eq!(snapshot.uptime_seconds, 987);
        assert_eq!(snapshot.load, [0.1, 0.2, 0.3]);
        assert_eq!(snapshot.memory_available_kib, 3000);
        for bad in [
            "12 0 0 0 1024 64 1",
            "12 NaN 0 0 1024 64 1 1",
            "12 0 0 0 100 101 1 1",
            "12 1 2 3 400 320 3 4",
            "12 1 2 3 400 320 3 2 extra",
        ] {
            assert!(parse(bad.as_bytes()).is_none());
        }
    }
}
