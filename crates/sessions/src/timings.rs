//! Monotonic timings for the latest SSH attempt. Keep one total per
//! stage, including time spent waiting for the user across all hops.
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SshStage {
    Prepare,
    Resolve,
    Transport,
    Handshake,
    HostKey,
    Authenticate,
    OpenChannel,
}

#[derive(Default)]
pub(crate) struct Timings {
    current: Option<(SshStage, Instant)>,
    totals: Vec<(SshStage, Duration)>,
}

impl Timings {
    pub(crate) fn begin(&mut self, now: Instant) {
        self.totals.clear();
        self.current = Some((SshStage::Prepare, now));
    }

    pub(crate) fn enter(&mut self, stage: SshStage, now: Instant) {
        if self.current.is_some() {
            self.finish(now);
            self.current = Some((stage, now));
        }
    }

    pub(crate) fn finish(&mut self, now: Instant) {
        if let Some((stage, start)) = self.current.take() {
            // Move a repeated stage to the end so the last entry also
            // identifies where the connection failed.
            let mut duration = now.saturating_duration_since(start);
            if let Some(i) = self.totals.iter().position(|(s, _)| *s == stage) {
                duration += self.totals.remove(i).1;
            }
            self.totals.push((stage, duration));
        }
    }

    pub(crate) fn snapshot(&self) -> Vec<(SshStage, Duration)> {
        let mut copy = Self {
            current: self.current,
            totals: self.totals.clone(),
        };
        copy.finish(Instant::now());
        copy.totals
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_hops_are_bounded_and_retries_start_over() {
        let mut timing = Timings::default();
        let t = Instant::now();
        let ms = Duration::from_millis;
        timing.begin(t);
        timing.enter(SshStage::Transport, t + ms(1));
        timing.enter(SshStage::Handshake, t + ms(5));
        timing.enter(SshStage::Transport, t + ms(6));
        timing.finish(t + ms(10));
        timing.finish(t + ms(60));
        assert_eq!(
            timing.snapshot(),
            vec![
                (SshStage::Prepare, ms(1)),
                (SshStage::Handshake, ms(1)),
                (SshStage::Transport, ms(8))
            ]
        );
        timing.begin(t + ms(100));
        timing.finish(t + ms(103));
        assert_eq!(timing.snapshot(), vec![(SshStage::Prepare, ms(3))]);
    }
}
