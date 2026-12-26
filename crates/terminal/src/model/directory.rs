//! OSC 7 is an untrusted hint for a user-initiated remote directory listing.
//! Never interpret the authority as a connection target or the path as input.
use super::limits::MAX_OSC_PAYLOAD;
use std::sync::{Mutex, PoisonError};

#[derive(Default)]
pub(super) struct Directory {
    state: State,
    payload: Vec<u8>,
}

#[derive(Default)]
enum State {
    #[default]
    Text,
    Escape,
    Osc,
    Seven,
    Path,
    End,
}

impl Directory {
    /// Scan before the OSC limiter so an oversized path cannot become a
    /// valid prefix. Publish only the last change per parser batch.
    pub(super) fn feed(&mut self, mut bytes: &[u8], slot: &Mutex<Option<String>>) {
        use State::*;
        let mut change = None;
        while !bytes.is_empty() {
            if matches!(self.state, Text) {
                let Some(i) = bytes.iter().position(|b| *b == 0x1b) else {
                    break;
                };
                bytes = &bytes[i..];
            }
            let byte = bytes[0];
            bytes = &bytes[1..];
            self.state = match (&self.state, byte) {
                (Escape, b']') => Osc,
                (Osc, b'7') => Seven,
                (Seven, b';') => {
                    self.payload.clear();
                    Path
                }
                (Path, 0x1b) => End,
                (Path, 7) | (End, b'\\') => {
                    change = Some(decode(&self.payload));
                    Text
                }
                (Path, _) if byte < 0x20 || self.payload.len() >= MAX_OSC_PAYLOAD - 2 => {
                    change = Some(None);
                    Text
                }
                (Path, _) => {
                    self.payload.push(byte);
                    Path
                }
                (End, b']') => Osc,
                (_, 0x1b) => Escape,
                _ => Text,
            };
        }
        if let Some(path) = change {
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = path;
        }
    }
}

fn decode(payload: &[u8]) -> Option<String> {
    let uri = std::str::from_utf8(payload).ok()?.strip_prefix("file://")?;
    let (authority, path) = uri.split_at(uri.find('/')?);
    if !authority
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
        || path.contains(['?', '#'])
    {
        return None;
    }
    let mut decoded = Vec::with_capacity(path.len());
    let mut bytes = path.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            let byte = (high * 16 + low) as u8;
            if byte == b'/' {
                return None;
            }
            decoded.push(byte);
        } else {
            decoded.push(b);
        }
    }
    let path = String::from_utf8(decoded).ok()?;
    if path.contains('\\')
        || path.contains("//")
        || path
            .chars()
            .any(|c| c.is_control() || super::is_bidi_control(c))
        || path
            .split('/')
            .any(|p| matches!(p, "." | "..") || p.trim() != p)
    {
        return None;
    }
    Some(
        path.strip_suffix('/')
            .filter(|p| !p.is_empty())
            .unwrap_or(&path)
            .to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_posix_paths_only() {
        assert_eq!(decode(b"file:///").as_deref(), Some("/"));
        assert_eq!(
            decode(b"file://dev-1/a%25%23+b/").as_deref(),
            Some("/a%#+b")
        );
        for uri in [
            "https://host/foo",
            "file://host",
            "file://user@host/tmp",
            "file:////share",
            "file:///a\\b",
            "file:///%2E%2e/x",
            "file:///a%2fb",
            "file:///a%00b",
            "file:///a%0Ab",
            "file:///a%FF",
            "file:///a%Q1",
            "file:///a%1",
            "file:///x?query",
            "file:///x#part",
            "file:///\u{202e}txt",
        ] {
            assert_eq!(decode(uri.as_bytes()), None, "{uri}");
        }
    }
}
