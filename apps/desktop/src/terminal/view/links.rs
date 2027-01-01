//! Resolve links only at the pointer. OSC 8 labels are untrusted; never
//! use their visible text as a fallback for a rejected destination.
use super::super::journal::Buffer;
use super::{App, Context, TerminalView, Window};
use crate::language::tr;
use alacritty_terminal::index::Column;
use alacritty_terminal::term::cell::Flags;
use gpui::{
    InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::WindowExt as _;

const LIMIT: usize = 2048;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Link {
    pub(super) url: String,
    pub(super) row: usize,
    pub(super) start: usize,
    pub(super) end: usize,
}

fn allowed(url: &str) -> bool {
    if url.len() > LIMIT
        || !url.bytes().all(|b| {
            b.is_ascii_graphic()
                && !matches!(b, b'\\' | b'<' | b'>' | b'"' | b'\'' | b'|' | b'\x60')
        })
    {
        return false;
    }
    let Ok(uri) = url
        .split('#')
        .next()
        .unwrap_or("")
        .parse::<ureq::http::Uri>()
    else {
        return false;
    };
    if !matches!(uri.scheme_str(), Some("https" | "http")) {
        return false;
    }
    let Some(authority) = uri.authority() else {
        return false;
    };
    let host = authority.host();
    if host.is_empty() || authority.as_str().contains(['@', '%']) {
        return false;
    }
    if host.starts_with('[') {
        if host
            .trim_matches(['[', ']'])
            .parse::<std::net::Ipv6Addr>()
            .is_err()
        {
            return false;
        }
    } else {
        for label in host.trim_end_matches('.').split('.') {
            if label.is_empty()
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            {
                return false;
            }
        }
        let last = host.trim_end_matches('.').rsplit('.').next().unwrap_or("");
        if (last.bytes().all(|b| b.is_ascii_digit()) || last.to_ascii_lowercase().starts_with("0x"))
            && host.parse::<std::net::Ipv4Addr>().is_err()
        {
            return false;
        }
    }
    let Some(suffix) = authority.as_str().strip_prefix(host) else {
        return false;
    };
    suffix.is_empty()
        || suffix.strip_prefix(':').is_some_and(|port| {
            port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|n| n > 0)
        })
}

fn plain(text: &str, at: usize) -> Option<(usize, usize)> {
    let valid = |c: char| {
        c.is_ascii_graphic() && !matches!(c, '<' | '>' | '"' | '\'' | '\x60' | '|' | '\\')
    };
    let left = text.get(..at)?.rfind(|c| !valid(c)).map_or(0, |i| i + 1);
    let prefix = &text[left..];
    let begin = prefix.find("https://").or_else(|| prefix.find("http://"))?;
    let token = &prefix[begin..];
    let token = token[..token.find(|c| !valid(c)).unwrap_or(token.len())]
        .trim_end_matches(['.', ',', ';', ':', '!', '?']);
    let mut url = token;
    for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
        let unmatched = url
            .matches(close)
            .count()
            .saturating_sub(url.matches(open).count());
        for _ in 0..unmatched {
            if let Some(shorter) = url.strip_suffix(close) {
                url = shorter
            }
        }
    }
    let start = left + begin;
    let end = start + url.len();
    (start <= at && at < end && allowed(url)).then_some((start, end))
}

impl TerminalView {
    pub(super) fn link_at(&self, row: usize, column: usize) -> Option<Link> {
        let term = self.handle.term().lock();
        self.handle.with_lines(&term, |lines| {
            let cols = lines.cols();
            if column >= cols || row >= lines.rows() {
                return None;
            }
            let current = lines.view_top() + row;
            let cells = lines.row(current);
            if cells[Column(column)].flags.contains(Flags::HIDDEN) {
                return None;
            }
            if let Some(link) = cells[Column(column)].hyperlink() {
                if !allowed(link.uri()) {
                    return None;
                }
                let same = |i| {
                    !cells[Column(i)].flags.contains(Flags::HIDDEN)
                        && cells[Column(i)].hyperlink().as_ref() == Some(&link)
                };
                let mut start = column;
                let mut end = column + 1;
                while start > 0 && same(start - 1) {
                    start -= 1
                }
                while end < cols && same(end) {
                    end += 1
                }
                return Some(Link {
                    url: link.uri().to_owned(),
                    row,
                    start,
                    end,
                });
            }
            // One byte per cell keeps ASCII offsets and terminal columns
            // aligned, including around wide glyphs. Bound wrapped-line work.
            let mut first = current;
            while first > 0 && (current - first) * cols < LIMIT && lines.wraps(first - 1) {
                first -= 1
            }
            let offset = (current - first) * cols;
            let mut text = String::new();
            for index in first..lines.total() {
                let part = lines.row(index);
                for i in 0..cols {
                    let cell = &part[Column(i)];
                    text.push(
                        if !cell.flags.contains(Flags::HIDDEN)
                            && cell.c.is_ascii()
                            && cell.hyperlink().is_none()
                        {
                            cell.c
                        } else {
                            ' '
                        },
                    );
                }
                if !lines.wraps(index) || text.len() > offset + column + LIMIT {
                    break;
                }
            }
            let (start, end) = plain(&text, offset + column)?;
            Some(Link {
                url: text[start..end].to_owned(),
                row,
                start: start.saturating_sub(offset),
                end: (end - offset).min(cols),
            })
        })
    }

    pub(super) fn link_motion(&mut self, cell: Option<(usize, usize)>, cx: &mut Context<Self>) {
        if self.link_cell == cell {
            return;
        }
        self.link_cell = cell;
        let next = cell.and_then(|(row, col)| self.link_at(row, col));
        if self.link != next {
            self.link = next;
            cx.notify();
        }
    }
}

pub(super) fn confirm(url: String, window: &mut Window, cx: &mut App) {
    if !allowed(&url) {
        return;
    }
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let url = url.clone();
        let body = div()
            .id("terminal-url")
            .test_support()
            .max_h(crate::theme::metrics::rpx(180.))
            .overflow_y_scroll()
            .on_scroll_wheel(crate::panels::widgets::contain_scroll)
            .child(
                url.as_bytes()
                    .chunks(40)
                    .map(|part| std::str::from_utf8(part).unwrap_or_default())
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        dialog
            .title(tr(
                "Open this address in your browser?",
                "Открыть этот адрес в браузере?",
            ))
            .description(body)
            .show_cancel(true)
            .ok_text(tr("Open", "Открыть"))
            .on_ok(move |_, window, cx| {
                if !crate::shell::Shell::terminal_unlocked(window, cx) {
                    return false;
                }
                cx.open_url(&url);
                true
            })
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_unambiguous_web_destinations() {
        for url in [
            "https://example.org/a?x=1#title",
            "http://[::1]:8080/",
            "https://example.com/a%20b",
        ] {
            assert!(allowed(url), "{url}");
        }
        for url in [
            "file:///tmp/x",
            "ssh://host",
            "javascript:alert(1)",
            "https://user:pw@example.org",
            "https://example.org\\@evil",
            "https://example.org/\n",
            "https://127.1/",
            concat!("http://0x", "7f000001/"),
            "https://e%78ample.org",
            "https://site.test:65536",
            "https://site.test/\u{202e}txt",
        ] {
            assert!(!allowed(url), "{url}");
        }
        let line = "docs (https://example.org/page(1)). rest";
        let (start, end) = plain(line, 12).unwrap();
        assert_eq!(&line[start..end], "https://example.org/page(1)");
        assert!(plain(line, 0).is_none());
    }
}
