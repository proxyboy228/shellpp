//! One bounded read on a separate SSH channel. Never write into a PTY.
use super::{SessionHandle, SessionKind};
use std::sync::Arc;
use std::time::Duration;

// No interpolation, server-side files, sudo, daemons or shell history.
// Only numeric values cross the UI boundary. Keep fields independent of locale.
const QUERY: &str = r#"export LC_ALL=C
test -r /proc/uptime && test -r /proc/loadavg && test -r /proc/meminfo || exit 1
awk 'FNR==1 {print $1}' /proc/uptime
awk 'FNR==1 {split($4,t,"/"); print $1,$2,$3,t[1],t[2]}' /proc/loadavg
awk '/^MemTotal:/ {t=$2} /^MemAvailable:/ {a=$2} /^SwapTotal:/ {s=$2} /^SwapFree:/ {f=$2} END {print t,a,s,f}' /proc/meminfo
awk '/^cpu / {print $2,$3,$4,$5,$6,$7,$8,$9} /^cpu[0-9]+ / {n++} END {print n+0}' /proc/stat
if test -r /proc/net/dev; then
    awk 'NR>2 && $0 !~ /^[[:space:]]*lo:/ {sub(/^[^:]*:/,""); rx+=$1; tx+=$9} END {printf "%.0f %.0f\n",rx,tx}' /proc/net/dev
else
    echo "- -"
fi
if test -r /proc/self/mountinfo && test -r /proc/diskstats; then
    awk 'NR==FNR {if ($5=="/") device=$3; next} ($1 ":" $2)==device && NF>=10 {print $1,$2,$6,$10; found=1; exit} END {if(!found) print "- - - -"}' /proc/self/mountinfo /proc/diskstats
else
    echo "- - - -"
fi
df -Pk / | awk 'NR==2 {print $2,$3}'"#;

#[derive(Clone, Copy, Debug)]
pub struct LinuxSnapshot {
    pub uptime_seconds: u64,
    pub load: [f64; 3],
    pub logical_cpus: u32,
    pub runnable_tasks: u64,
    pub total_tasks: u64,
    root_sectors: Option<(u32, u32, u64, u64)>,
    pub memory_total_kib: u64,
    pub memory_available_kib: u64,
    pub swap_total_kib: u64,
    pub swap_free_kib: u64,
    pub root_total_kib: u64,
    pub root_used_kib: u64,
    uptime_centiseconds: u64,
    cpu_ticks: [u64; 8],
    network_bytes: Option<(u64, u64)>,
}

impl LinuxSnapshot {
    /// Busy CPU across all cores. Guest time is already counted in user/nice.
    /// Idle and iowait count as waiting. Treat counter resets as a new baseline.
    pub fn cpu_percent_since(&self, previous: &Self) -> Option<f64> {
        if self.uptime_centiseconds <= previous.uptime_centiseconds {
            return None;
        }
        let mut total = 0u64;
        let mut busy = 0u64;
        for (i, ticks) in self.cpu_ticks.iter().enumerate() {
            let delta = ticks.checked_sub(previous.cpu_ticks[i])?;
            total = total.checked_add(delta)?;
            if !matches!(i, 3 | 4) {
                busy = busy.checked_add(delta)?;
            }
        }
        (total > 0).then(|| 100.0 * busy as f64 / total as f64)
    }

    /// Read/write throughput for the block device mounted at /, when
    /// available. Linux diskstats sectors are always 512 bytes.
    pub fn disk_bytes_per_second_since(&self, previous: &Self) -> Option<(f64, f64)> {
        let (major, minor, read, written) = self.root_sectors?;
        let (old_major, old_minor, old_read, old_written) = previous.root_sectors?;
        if (major, minor) != (old_major, old_minor) {
            return None;
        }
        let elapsed = self
            .uptime_centiseconds
            .checked_sub(previous.uptime_centiseconds)?;
        if elapsed == 0 {
            return None;
        }
        let scale = 51200.0 / elapsed as f64;
        Some((
            read.checked_sub(old_read)? as f64 * scale,
            written.checked_sub(old_written)? as f64 * scale,
        ))
    }

    /// Received / transmitted bytes per second across non-loopback interfaces.
    /// Remote uptime accounts for irregular reads and variable SSH latency.
    pub fn network_bytes_per_second_since(&self, previous: &Self) -> Option<(f64, f64)> {
        let elapsed = self
            .uptime_centiseconds
            .checked_sub(previous.uptime_centiseconds)?;
        if elapsed == 0 {
            return None;
        }
        let (rx, tx) = self.network_bytes?;
        let (old_rx, old_tx) = previous.network_bytes?;
        let seconds = elapsed as f64 / 100.0;
        Some((
            rx.checked_sub(old_rx)? as f64 / seconds,
            tx.checked_sub(old_tx)? as f64 / seconds,
        ))
    }
}

fn parse(bytes: &[u8]) -> Option<LinuxSnapshot> {
    let mut fields = std::str::from_utf8(bytes).ok()?.split_ascii_whitespace();
    let (seconds, fraction) = fields.next()?.split_once('.')?;
    if fraction.len() != 2 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let seconds: u64 = seconds.parse().ok()?;
    let uptime_centiseconds = seconds
        .checked_mul(100)?
        .checked_add(fraction.parse().ok()?)?;
    let load: [f64; 3] = [
        fields.next()?.parse().ok()?,
        fields.next()?.parse().ok()?,
        fields.next()?.parse().ok()?,
    ];
    let runnable_tasks = fields.next()?.parse().ok()?;
    let total_tasks = fields.next()?.parse().ok()?;
    let memory_total_kib = fields.next()?.parse().ok()?;
    let memory_available_kib = fields.next()?.parse().ok()?;
    let swap_total_kib = fields.next()?.parse().ok()?;
    let swap_free_kib = fields.next()?.parse().ok()?;
    let mut cpu_ticks = [0; 8];
    for ticks in &mut cpu_ticks {
        *ticks = fields.next()?.parse().ok()?;
    }
    let logical_cpus = fields.next()?.parse().ok()?;
    let network_bytes = match (fields.next()?, fields.next()?) {
        ("-", "-") => None,
        (rx, tx) => Some((rx.parse().ok()?, tx.parse().ok()?)),
    };
    let root_sectors = match (
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
    ) {
        ("-", "-", "-", "-") => None,
        (a, b, r, w) => Some((
            a.parse().ok()?,
            b.parse().ok()?,
            r.parse().ok()?,
            w.parse().ok()?,
        )),
    };
    let root_total_kib = fields.next()?.parse().ok()?;
    let root_used_kib = fields.next()?.parse().ok()?;
    if fields.next().is_some()
        || !load.iter().all(|n| n.is_finite() && *n >= 0.0 && *n < 1e9)
        || logical_cpus == 0
        || runnable_tasks > total_tasks
        || total_tasks == 0
        || memory_total_kib == 0
        || memory_available_kib > memory_total_kib
        || swap_free_kib > swap_total_kib
        || root_total_kib == 0
        || root_used_kib > root_total_kib
    {
        return None;
    }
    Some(LinuxSnapshot {
        uptime_seconds: seconds,
        logical_cpus,
        runnable_tasks,
        total_tasks,
        root_sectors,
        load,
        memory_total_kib,
        memory_available_kib,
        swap_total_kib,
        swap_free_kib,
        root_total_kib,
        root_used_kib,
        uptime_centiseconds,
        cpu_ticks,
        network_bytes,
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
        self.linux_snapshot_for(self.successful_reconnections())
    }

    /// Restrict every read in a series to the original SSH login. Capture
    /// [Self::successful_reconnections] once when the user opens the monitor.
    pub fn linux_snapshot_for(
        &self,
        generation: u64,
    ) -> Option<tokio::task::JoinHandle<Option<LinuxSnapshot>>> {
        if self.kind() != SessionKind::Ssh {
            return None;
        }
        let remote = self.live_remote()?;
        {
            let mut state = self.session.lock();
            if state.snapshot_pending || state.connected_count.checked_sub(1) != Some(generation) {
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
        let snapshot = parse(SAMPLE.as_bytes()).unwrap();
        assert_eq!(snapshot.uptime_seconds, 987);
        assert_eq!(snapshot.load, [0.1, 0.2, 0.3]);
        assert_eq!(snapshot.memory_available_kib, 3000);
        assert_eq!(snapshot.swap_total_kib, 512);
        for bad in [
            SAMPLE.replace("987.42", "987.x"),
            SAMPLE.replace("987.42", "18446744073709551615.42"),
            SAMPLE.replace("0.1", "NaN"),
            SAMPLE.replace("4096", "2000"),
            SAMPLE.replace("512", "123"),
            SAMPLE.replace("9000", "999"),
            SAMPLE.replace("1200", ""),
            format!("{SAMPLE} extra"),
        ] {
            assert!(parse(bad.as_bytes()).is_none());
        }
    }

    const SAMPLE: &str = "987.42\n0.1 0.2 0.3 2 140\n4096 3000 512 256\n100 20 50 500 5 1 2 3 4\n123 456\n8 1 200 300\n9000 1200\n";

    #[test]
    fn rates_use_remote_elapsed_time_and_ignore_discontinuities() {
        let baseline = parse(SAMPLE.as_bytes()).unwrap();
        let mut next = parse(SAMPLE.replace("987.42", "989.92").as_bytes()).unwrap();
        assert_eq!(baseline.logical_cpus, 4);
        next.root_sectors = Some((8, 1, 205, 310));
        assert_eq!(
            next.disk_bytes_per_second_since(&baseline),
            Some((1024., 2048.))
        );
        next.root_sectors = Some((8, 2, 205, 310));
        assert!(next.disk_bytes_per_second_since(&baseline).is_none());
        assert!(
            parse(SAMPLE.replace("8 1 200 300", "- - - -").as_bytes())
                .unwrap()
                .root_sectors
                .is_none()
        );
        next.cpu_ticks = [110, 22, 53, 570, 15, 2, 4, 5];
        next.network_bytes = Some((2623, 1706));
        assert_eq!(next.cpu_percent_since(&baseline), Some(20.0));
        assert_eq!(
            next.network_bytes_per_second_since(&baseline),
            Some((1000.0, 500.0))
        );
        for previous in [baseline, next] {
            assert!(baseline.cpu_percent_since(&previous).is_none());
            assert!(baseline.network_bytes_per_second_since(&previous).is_none());
        }
        next.cpu_ticks[0] = 0;
        next.network_bytes = Some((1, 2000));
        assert!(next.cpu_percent_since(&baseline).is_none());
        assert!(next.network_bytes_per_second_since(&baseline).is_none());
        next.cpu_ticks = [u64::MAX; 8];
        assert!(next.cpu_percent_since(&baseline).is_none());
    }

    #[test]
    fn no_swap_or_restricted_network_still_returns_other_metrics() {
        let sample = SAMPLE.replace("512 256", "0 0").replace("123 456", "- -");
        let snapshot = parse(sample.as_bytes()).unwrap();
        assert_eq!(snapshot.swap_free_kib, 0);
        assert_eq!(snapshot.network_bytes, None);
    }
}
