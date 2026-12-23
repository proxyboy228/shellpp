//! Minimal, bounded OSC 133 command notifications. Only recognize an
//! exact start and an explicit numeric exit status, never prompt text,
//! output silence or the command line itself.
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Commands {
    state: State,
    start: Option<Instant>,
}

#[derive(Default)]
enum State {
    #[default]
    Text,
    Esc,
    Marker {
        bytes: [u8; 9],
        n: usize,
    },
    End {
        bytes: [u8; 9],
        n: usize,
    },
}

impl Commands {
    pub(super) fn feed(&mut self, mut input: &[u8], now: Instant) -> Option<(Duration, u8)> {
        let mut done = None;
        while !input.is_empty() {
            if matches!(self.state, State::Text) {
                let Some(i) = input.iter().position(|b| *b == 0x1b) else {
                    break;
                };
                input = &input[i..];
            }
            let byte = input[0];
            input = &input[1..];
            self.state = match (std::mem::take(&mut self.state), byte) {
                (State::Esc, b']') => State::Marker {
                    bytes: [0; 9],
                    n: 0,
                },
                (State::Marker { bytes, n }, 0x1b) => State::End { bytes, n },
                (State::Marker { bytes, n }, 7) | (State::End { bytes, n }, b'\\') => {
                    let marker = &bytes[..n];
                    match marker {
                        b"133;C" => self.start = Some(now),
                        b"133;A" | b"133;D" => self.start = None,
                        _ if marker.starts_with(b"133;D;") => {
                            let raw = &marker[6..];
                            if let Some(start) = self.start.take()
                                && !raw.is_empty()
                                && raw.iter().all(u8::is_ascii_digit)
                                && let Ok(code) =
                                    std::str::from_utf8(raw).unwrap_or("").parse::<u8>()
                            {
                                done = Some((now.saturating_duration_since(start), code));
                            }
                        }
                        _ => {}
                    }
                    State::Text
                }
                (_, 0x1b) => State::Esc,
                (State::Marker { mut bytes, n }, 0x20..=0x7e) if n < bytes.len() => {
                    bytes[n] = byte;
                    State::Marker { bytes, n: n + 1 }
                }
                _ => State::Text,
            };
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_paired_start_and_exit_status_complete_a_command() {
        let mut detector = Commands::default();
        let now = Instant::now();
        let later = now + Duration::from_secs(75);
        assert!(detector.feed(b"\x1b]133;D;0\x07", now).is_none());
        for byte in b"\x1b]133;C\x1b\\" {
            assert!(detector.feed(&[*byte], now).is_none());
        }
        assert!(
            detector
                .feed(b"no output for a while...\x1b]13", later)
                .is_none()
        );
        assert_eq!(
            detector.feed(b"3;D;42\x07", later),
            Some((Duration::from_secs(75), 42))
        );
        assert!(detector.feed(b"\x1b]133;D;0\x07", later).is_none());
        assert!(
            detector
                .feed(b"\x1b]133;C\x07\x1b]133;A\x07\x1b]133;D;0\x07", later)
                .is_none()
        );
        assert!(
            detector
                .feed(b"\x1b]133;C\x07\x1b]133;D;260\x07", later)
                .is_none()
        );
    }
}
