//! The visible screen as a binary snapshot for the Kotlin view
//! (`docs/mobile/architecture.md` 6.1): copied under the terminal's lock in
//! one pass, colors resolved by the model's palette, nothing for the view to
//! parse but fixed-size little-endian fields.
//!
//! Layout:
//!
//! - header, 44 bytes: `cols` u16, `rows` u16, cursor column u16, cursor row
//!   u16, cursor visible u8, cursor shape u8 (0 block, 1 underline, 2 beam,
//!   3 hollow block), modes u8 ([`MODE_APP_CURSOR`] and the others), bell
//!   u8 (1 when the program rang the bell since the bell was last taken;
//!   only the terminal's own snapshots take it, D223, D224);
//!   then u32 colors `0x00RRGGBB`: background, foreground, cursor, cursor
//!   text, the selection (`0xAARRGGBB`), and the scroll offset u32, the
//!   number of rows of the scrollback above u32, lock wait in nanoseconds u32;
//! - `rows` bytes: 1 when that row continues on the next (the line wraps);
//! - if MODE_PLAIN_ASCII is set, the next two items (planes and combining
//!   table) are replaced by rows × cols printable ASCII bytes, spaces for
//!   blanks, then rows × u16 text widths excluding trailing spaces;
//! - four contiguous arrays, each with `rows × cols` entries in row-major
//!   order: code points u32 (0 for an empty cell), foregrounds u32,
//!   backgrounds u32, flags u16 ([`FLAG_BOLD`] and the others). No padding
//!   between arrays. This lets Screen.parse copy each array in bulk;
//! - the combining marks and emoji sequences: a count u32, then per entry
//!   column u16, row u16, length u16 and that many bytes of UTF-8: the
//!   cell's whole text;
//! - time spent in the Rust snapshot including lock wait, nanoseconds u32;
//! - number of evicted buffer lines u64, read while holding the same lock.

use alacritty_terminal::grid::Dimensions as _;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{CursorShape, Rgb};
use shellpp_terminal::TerminalHandle;
use shellpp_terminal::journal::Buffer as _;

use crate::input::{Cell, Modes};

pub const HEADER_BYTES: usize = 44;
pub const CELL_BYTES: usize = 14;

pub const MODE_APP_CURSOR: u8 = 1;
pub const MODE_MOUSE: u8 = 2;
pub const MODE_SGR_MOUSE: u8 = 4;
pub const MODE_BRACKETED_PASTE: u8 = 8;
pub const MODE_ALT_SCREEN: u8 = 16;
pub const MODE_PLAIN_ASCII: u8 = 32;

pub const FLAG_BOLD: u16 = 1;
pub const FLAG_ITALIC: u16 = 2;
pub const FLAG_UNDERLINE: u16 = 4;
pub const FLAG_STRIKEOUT: u16 = 8;
pub const FLAG_WIDE: u16 = 16;
pub const FLAG_WIDE_SPACER: u16 = 32;
pub const FLAG_COMBINED: u16 = 64;

fn rgb(color: Rgb) -> u32 {
    (u32::from(color.r) << 16) | (u32::from(color.g) << 8) | u32::from(color.b)
}

fn mode_bits(mode: TermMode) -> u8 {
    let mut bits = 0;
    if mode.contains(TermMode::APP_CURSOR) {
        bits |= MODE_APP_CURSOR;
    }
    if mode.intersects(TermMode::MOUSE_REPORT_CLICK | TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION)
    {
        bits |= MODE_MOUSE;
    }
    if mode.contains(TermMode::SGR_MOUSE) {
        bits |= MODE_SGR_MOUSE;
    }
    if mode.contains(TermMode::BRACKETED_PASTE) {
        bits |= MODE_BRACKETED_PASTE;
    }
    if mode.contains(TermMode::ALT_SCREEN) {
        bits |= MODE_ALT_SCREEN;
    }
    bits
}

/// The modes that change what keys and taps send.
pub fn modes(handle: &TerminalHandle) -> Modes {
    let mode = *handle.term().lock().mode();
    let bits = mode_bits(mode);
    Modes {
        app_cursor: bits & MODE_APP_CURSOR != 0,
        mouse: bits & MODE_MOUSE != 0,
        sgr_mouse: bits & MODE_SGR_MOUSE != 0,
        utf8_mouse: mode.contains(TermMode::UTF8_MOUSE),
        alt_screen: bits & MODE_ALT_SCREEN != 0,
    }
}

/// The page of Shift+PgUp and PgDn: the screen's rows less one, as on the
/// desktop.
pub fn page(handle: &TerminalHandle) -> i32 {
    use alacritty_terminal::grid::Dimensions;
    let rows = handle.term().lock().screen_lines();
    i32::try_from(rows.max(2) - 1).unwrap_or(i32::MAX)
}

/// Whether the program switched to the alternate screen (a full-screen
/// program: an editor, a pager, `htop`).
pub fn alternate_screen(handle: &TerminalHandle) -> bool {
    handle.term().lock().mode().contains(TermMode::ALT_SCREEN)
}

/// The cursor's cell on the screen and which rows wrap onto the next, for
/// [`crate::input::walk_to`]; `None` while the view is scrolled back.
pub fn cursor_and_wraps(handle: &TerminalHandle) -> Option<(Cell, u16, Vec<bool>)> {
    let term = handle.term().lock();
    let content = term.renderable_content();
    if content.display_offset != 0 {
        return None;
    }
    let cols = term.columns();
    let rows = term.screen_lines();
    let last = alacritty_terminal::index::Column(cols.saturating_sub(1));
    let wraps = (0..rows)
        .map(|row| {
            let line = alacritty_terminal::index::Line(row as i32);
            term.grid()[line][last].flags.contains(Flags::WRAPLINE)
        })
        .collect();
    let point = content.cursor.point;
    let cell = Cell {
        col: u16::try_from(point.column.0).ok()?,
        row: u16::try_from(point.line.0).ok()?,
    };
    Some((cell, u16::try_from(cols).ok()?, wraps))
}

/// Writes the snapshot of the visible screen; `take_bell`: the terminal
/// view's own snapshot, which takes the bell (a preview's leaves it).
pub fn snapshot(handle: &TerminalHandle, take_bell: bool) -> Vec<u8> {
    let entered = std::time::Instant::now();
    let palette = handle.outbox().palette();
    let started = std::time::Instant::now();
    let term = handle.term().lock();
    let wait = u32::try_from(started.elapsed().as_nanos()).unwrap_or(u32::MAX);
    let cols = term.columns();
    let rows = term.screen_lines();
    // The compressed journal and the live grid share one coordinate system.
    let (history, offset) = handle.with_lines(&term, |lines| (lines.above(), lines.view_offset()));
    let evicted = handle.evicted_lines() as u64;
    let content = term.renderable_content();
    let mode = content.mode;
    let colors = content.colors;
    let cursor = content.cursor;

    let mut out = Vec::with_capacity(HEADER_BYTES + rows * 3 + rows * cols + 12);
    let u16_of = |value: usize| u16::try_from(value).unwrap_or(u16::MAX);
    let cursor_row = cursor.point.line.0 + offset as i32;
    let cursor_visible = mode.contains(TermMode::SHOW_CURSOR)
        && cursor.shape != CursorShape::Hidden
        && (0..rows as i32).contains(&cursor_row);
    out.extend_from_slice(&u16_of(cols).to_le_bytes());
    out.extend_from_slice(&u16_of(rows).to_le_bytes());
    out.extend_from_slice(&u16_of(cursor.point.column.0).to_le_bytes());
    out.extend_from_slice(&u16::try_from(cursor_row.max(0)).unwrap_or(0).to_le_bytes());
    out.push(u8::from(cursor_visible));
    out.push(match cursor.shape {
        CursorShape::Underline => 1,
        CursorShape::Beam => 2,
        CursorShape::HollowBlock => 3,
        _ => 0,
    });
    out.push(mode_bits(mode));
    // The terminal view takes the bell (it rings while the session is on
    // the screen); a preview (the Connections card) leaves it there.
    out.push(u8::from(take_bell && handle.outbox().take_events().bell));
    let selection = palette.selection();
    for color in [
        rgb(palette.background()),
        rgb(palette.foreground()),
        rgb(palette.cursor()),
        rgb(palette.cursor_text()),
        (u32::from(selection.alpha) << 24) | rgb(selection.rgb),
        u32::try_from(offset).unwrap_or(u32::MAX),
        u32::try_from(history).unwrap_or(u32::MAX),
        wait,
    ] {
        out.extend_from_slice(&color.to_le_bytes());
    }

    let wraps_at = out.len();
    out.resize(wraps_at + rows, 0);
    let count = rows * cols;
    let chars_at = out.len();
    // Most interactive shells display ordinary ASCII in the default colors.
    // Write those cells straight into the wire format, without allocating,
    // filling and then discarding four full planes. Fall back while the
    // same grid is still locked so both encodings observe a single frame.
    let plain = handle.with_lines(&term, |lines| {
        let top = lines.view_top();
        let mut previous = None;
        for row in 0..rows {
            let line = lines.row(top + row);
            for col in 0..cols {
                let cell = &line[alacritty_terminal::index::Column(col)];
                if !(cell.flags - Flags::WRAPLINE).is_empty()
                    || cell.zerowidth().is_some()
                    || !(' '..='~').contains(&cell.c)
                {
                    return false;
                }
                let style = (cell.fg, cell.bg);
                if previous != Some(style) {
                    let (fg, bg) = palette.cell_colors(cell.fg, cell.bg, cell.flags, true, colors);
                    if fg != palette.foreground()
                        || bg.unwrap_or(palette.background()) != palette.background()
                    {
                        return false;
                    }
                    previous = Some(style);
                }
                if col + 1 == cols && cell.flags.contains(Flags::WRAPLINE) {
                    out[wraps_at + row] = 1;
                }
                out.push(cell.c as u8);
            }
        }
        true
    });
    if plain {
        drop(term);
        out[10] |= MODE_PLAIN_ASCII;
        for row in 0..rows {
            let start = chars_at + row * cols;
            let width = out[start..start + cols].trim_ascii_end().len();
            out.extend_from_slice(&u16_of(width).to_le_bytes());
        }
    } else {
        out.truncate(chars_at);
        // Include the combining count and trailer so a rich frame without
        // marks does not need another allocation after filling the planes.
        out.reserve_exact(count * CELL_BYTES + 16);
        let fg_at = chars_at + count * 4;
        let bg_at = fg_at + count * 4;
        let flags_at = bg_at + count * 4;
        out.resize(chars_at + count * CELL_BYTES, 0);
        let mut combined: Vec<(u16, u16, String)> = Vec::new();
        // A row of plain output resolves its palette once. Local to this
        // snapshot because both palette and dynamic terminal colors can change.
        let mut previous = None;
        handle.with_lines(&term, |lines| {
            let top = lines.view_top();
            for row in 0..rows {
                let line = lines.row(top + row);
                for col in 0..cols {
                    let cell = &line[alacritty_terminal::index::Column(col)];
                    if col + 1 == cols && cell.flags.contains(Flags::WRAPLINE) {
                        out[wraps_at + row] = 1;
                    }
                    let style = (cell.fg, cell.bg, cell.flags);
                    let (fg, bg) = match previous {
                        Some((last, pair)) if last == style => pair,
                        _ => {
                            let pair =
                                palette.cell_colors(cell.fg, cell.bg, cell.flags, true, colors);
                            previous = Some((style, pair));
                            pair
                        }
                    };
                    let mut flags = 0u16;
                    for (flag, bit) in [
                        (Flags::BOLD, FLAG_BOLD),
                        (Flags::ITALIC, FLAG_ITALIC),
                        (Flags::ALL_UNDERLINES, FLAG_UNDERLINE),
                        (Flags::STRIKEOUT, FLAG_STRIKEOUT),
                        (Flags::WIDE_CHAR, FLAG_WIDE),
                        (Flags::WIDE_CHAR_SPACER, FLAG_WIDE_SPACER),
                    ] {
                        if cell.flags.intersects(flag) {
                            flags |= bit;
                        }
                    }
                    // Concealed text must not reach JNI, accessibility, copy or previews.
                    let hidden = cell.flags.contains(Flags::HIDDEN);
                    if !hidden && let Some(marks) = cell.zerowidth() {
                        flags |= FLAG_COMBINED;
                        let mut text = String::from(cell.c);
                        text.extend(marks.iter());
                        combined.push((u16_of(col), u16_of(row), text));
                    }
                    let c = if hidden
                        || cell.flags.contains(Flags::WIDE_CHAR_SPACER)
                        || cell.c == ' '
                    {
                        0
                    } else {
                        u32::from(cell.c)
                    };
                    let i = row * cols + col;
                    let bg = bg.unwrap_or(palette.background());
                    out[chars_at + i * 4..][..4].copy_from_slice(&c.to_le_bytes());
                    out[fg_at + i * 4..][..4].copy_from_slice(&rgb(fg).to_le_bytes());
                    out[bg_at + i * 4..][..4].copy_from_slice(&rgb(bg).to_le_bytes());
                    out[flags_at + i * 2..][..2].copy_from_slice(&flags.to_le_bytes());
                }
            }
        });
        drop(term);
        out.extend_from_slice(&u32::try_from(combined.len()).unwrap_or(0).to_le_bytes());
        for (col, row, text) in combined {
            let bytes = text.as_bytes();
            let length = u16::try_from(bytes.len()).unwrap_or(0);
            out.extend_from_slice(&col.to_le_bytes());
            out.extend_from_slice(&row.to_le_bytes());
            out.extend_from_slice(&length.to_le_bytes());
            out.extend_from_slice(&bytes[..usize::from(length)]);
        }
    }
    let elapsed = u32::try_from(entered.elapsed().as_nanos()).unwrap_or(u32::MAX);
    out.extend_from_slice(&elapsed.to_le_bytes());
    out.extend_from_slice(&evicted.to_le_bytes());
    out
}

/// A single literal result in buffer coordinates. No output text crosses JNI.
/// Starting at -1 selects the last result, giving the most recent output first.
pub fn search(handle: &TerminalHandle, query: &str, index: i32) -> Vec<i64> {
    use shellpp_terminal::search::{self, SearchState};

    if query.is_empty() || query.len() > 1024 {
        return Vec::new();
    }
    let pattern = format!("literal:{query}");
    let term = handle.term().lock();
    handle.with_lines(&term, |lines| {
        let matches = search::find(lines, &pattern, search::MAX_MATCHES);
        let count = matches.list.len();
        if count == 0 {
            return Vec::new();
        }
        let selected = index.rem_euclid(count as i32) as usize;
        let found = matches.list[selected];
        let offset = SearchState::offset_showing(lines, 0, found);
        vec![
            count as i64,
            selected as i64,
            i64::from(matches.truncated),
            offset as i64 - lines.view_offset() as i64,
            lines.above() as i64,
            term.columns() as i64,
            found.start.line as i64,
            found.start.column as i64,
            found.end.line as i64,
            found.end.column as i64,
            handle.evicted_lines() as i64,
            term.screen_lines() as i64,
            i64::from(term.mode().contains(TermMode::ALT_SCREEN)),
        ]
    })
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::vte::ansi::CursorShape;
    use shellpp_terminal::model::{ModelOptions, TerminalSize};

    use super::*;

    fn terminal(cols: u16, rows: u16) -> (TerminalHandle, async_channel::Receiver<()>) {
        with_scrollback(cols, rows, 100)
    }
    fn with_scrollback(
        cols: u16,
        rows: u16,
        scrollback: usize,
    ) -> (TerminalHandle, async_channel::Receiver<()>) {
        let (wake, woken) = async_channel::bounded(1);
        let handle = TerminalHandle::spawn(
            ModelOptions {
                size: TerminalSize::cells(cols, rows),
                scrollback,
                cursor_shape: CursorShape::Block,
            },
            crate::theme::palette(true),
            wake,
        );
        (handle, woken)
    }

    fn u16_at(bytes: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([bytes[at], bytes[at + 1]])
    }

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }

    fn char_at(rows: usize, cols: usize, col: usize, row: usize) -> usize {
        HEADER_BYTES + rows + (row * cols + col) * 4
    }

    fn flags_at(rows: usize, cols: usize, col: usize, row: usize) -> usize {
        HEADER_BYTES + rows + rows * cols * 12 + (row * cols + col) * 2
    }

    #[test]
    fn search_wraps_around_and_does_not_scroll_or_read_concealed_text() {
        let (handle, _woken) = terminal(10, 4);
        handle
            .feed_blocking(b"0123456789XY\r\n\x1b[8msecret\x1b[0m\r\nxy\r\na\r\nb\r\nc\r\nd")
            .unwrap();
        handle.flush_blocking();
        assert!(search(&handle, "secret", 0).is_empty());
        assert!(search(&handle, "re:.*", 0).is_empty());
        assert!(search(&handle, "", 0).is_empty());
        let first = search(&handle, "xy", 2);
        assert_eq!(&first[..3], &[2, 0, 0]);
        assert!(first[3] > 0);
        assert_eq!(&first[6..10], &[1, 0, 1, 1]);
        assert_eq!(search(&handle, "XY", -1)[1], 1);
        assert_eq!(&search(&handle, "89xy", 0)[6..10], &[0, 8, 1, 1]);
        assert_eq!(handle.view_offset(), 0);
    }

    #[test]
    fn search_origin_tracks_evictions_even_when_history_stays_full() {
        let (handle, _woken) = terminal(10, 4);
        handle.feed_blocking(&b"row\r\n".repeat(106)).unwrap();
        handle.feed_blocking(b"anchor\r\n").unwrap();
        handle.flush_blocking();
        let before = search(&handle, "anchor", 0);
        handle.feed_blocking(&b"row\r\n".repeat(5)).unwrap();
        handle.flush_blocking();
        let after = search(&handle, "anchor", 0);
        assert_eq!(before[4], after[4]);
        assert_eq!(before[6] + before[10], after[6] + after[10]);
        assert_eq!(before[10] + 5, after[10]);
        let frame = snapshot(&handle, true);
        let origin = i64::from_le_bytes(frame[frame.len() - 8..].try_into().unwrap());
        assert_eq!(after[10], origin);
    }

    #[test]
    fn search_and_snapshot_share_the_compacted_journal() {
        let (handle, _woken) = with_scrollback(10, 4, 2000);
        handle.feed_blocking(&b"row\r\n".repeat(1400)).unwrap();
        handle.feed_blocking(b"anchor\r\n").unwrap();
        handle.feed_blocking(&b"row\r\n".repeat(1300)).unwrap();
        handle.flush_blocking();
        let found = search(&handle, "anchor", 0);
        assert!(found[3] > 500);
        handle.scroll(alacritty_terminal::grid::Scroll::Delta(found[3] as i32));
        let frame = snapshot(&handle, true);
        assert_eq!(i64::from(u32_at(&frame, 36)), found[4]);
        let top = found[4] - i64::from(u32_at(&frame, 32));
        let row = usize::try_from(found[6] - top).unwrap();
        assert!(row < 4);
        assert_ne!(frame[10] & MODE_PLAIN_ASCII, 0);
        let start = HEADER_BYTES + 4 + row * 10;
        assert_eq!(&frame[start..start + 10], b"anchor    ");
        assert_eq!(u16_at(&frame, HEADER_BYTES + 4 + 40 + row * 2), 6);
        assert_eq!(search(&handle, "anchor", 0)[3], 0);
    }

    #[test]
    fn compact_screen_preserves_wrapped_spaces_cursor_and_widths() {
        let (handle, _woken) = terminal(5, 3);
        handle.feed_blocking(b"!a ~ 8").unwrap();
        handle.flush_blocking();
        let frame = snapshot(&handle, true);
        assert_ne!(frame[10] & MODE_PLAIN_ASCII, 0);
        assert_eq!((u16_at(&frame, 4), u16_at(&frame, 6)), (1, 1));
        assert_eq!(&frame[HEADER_BYTES..HEADER_BYTES + 3], [1, 0, 0]);
        let start = HEADER_BYTES + 3;
        assert_eq!(&frame[start..start + 15], b"!a ~ 8         ");
        assert_eq!(&frame[start + 15..start + 21], [4, 0, 1, 0, 0, 0]);
        assert_eq!(frame.len(), start + 21 + 12);
    }

    #[test]
    fn rich_cells_keep_full_planes_even_on_an_otherwise_plain_screen() {
        for sample in [
            "\x1b[31mred",
            "\x1b[44m ",
            "\x1b[4m ",
            "\x1b[1mb",
            "e\u{301}",
            "漢",
            "👩\u{200d}💻",
        ] {
            let (handle, _woken) = terminal(12, 3);
            handle.feed_blocking(b"plain\r\n").unwrap();
            handle.feed_blocking(sample.as_bytes()).unwrap();
            handle.flush_blocking();
            let frame = snapshot(&handle, true);
            assert_eq!(frame[10] & MODE_PLAIN_ASCII, 0, "{sample:?}");
            assert_eq!(u32_at(&frame, char_at(3, 12, 0, 0)), u32::from('p'));
        }
    }

    #[test]
    fn concealed_cells_and_combining_marks_never_cross_the_snapshot_boundary() {
        let (handle, _woken) = terminal(10, 4);
        handle
            .feed_blocking("\x1b[8ma\u{301}b\x1b[0mc".as_bytes())
            .unwrap();
        handle.flush_blocking();
        for preview in [false, true] {
            let frame = snapshot(&handle, preview);
            assert_eq!(u32_at(&frame, char_at(4, 10, 0, 0)), 0);
            assert_eq!(u16_at(&frame, flags_at(4, 10, 0, 0)) & FLAG_COMBINED, 0);
            assert_eq!(u32_at(&frame, char_at(4, 10, 1, 0)), 0);
            assert_eq!(u32_at(&frame, char_at(4, 10, 2, 0)), u32::from('c'));
            let table = HEADER_BYTES + 4 + 4 * 10 * CELL_BYTES;
            assert_eq!(u32_at(&frame, table), 0);
        }
    }

    /// Byte 11: the bell once, for the view's snapshot only (D223, D224).
    #[test]
    fn the_bell_goes_to_the_views_snapshot_once() {
        let (handle, _woken) = terminal(10, 4);
        handle.feed_blocking(b"\x07").unwrap();
        handle.flush_blocking();
        assert_eq!(snapshot(&handle, false)[11], 0, "a preview leaves the bell");
        assert_eq!(snapshot(&handle, true)[11], 1);
        assert_eq!(snapshot(&handle, true)[11], 0, "taken once");
    }

    #[test]
    fn the_snapshot_holds_text_colors_cursor_and_wraps() {
        let (handle, _woken) = terminal(10, 4);
        // "ab" in red bold, then a line that wraps, then a combining mark.
        handle
            .feed_blocking(b"\x1b[1;31mab\x1b[0m\r\n0123456789xy\r\ne\xcc\x81")
            .unwrap();
        handle.flush_blocking();
        let bytes = snapshot(&handle, true);
        assert_eq!(u16_at(&bytes, 0), 10);
        assert_eq!(u16_at(&bytes, 2), 4);
        // The cursor after "é" on row 3.
        assert_eq!((u16_at(&bytes, 4), u16_at(&bytes, 6)), (1, 3));
        assert_eq!(bytes[8], 1);
        let palette = crate::theme::palette(true);
        let a = char_at(4, 10, 0, 0);
        assert_eq!(u32_at(&bytes, a), u32::from('a'));
        // Bold red is drawn bright red (the theme's bold-is-bright rule).
        assert_eq!(u32_at(&bytes, a + 4 * 40), rgb(palette.indexed(9)));
        assert_eq!(u32_at(&bytes, a + 8 * 40), rgb(palette.background()));
        assert_eq!(u16_at(&bytes, flags_at(4, 10, 0, 0)) & FLAG_BOLD, FLAG_BOLD);
        // Row 1 wraps onto row 2.
        assert_eq!(&bytes[HEADER_BYTES..HEADER_BYTES + 4], [0, 1, 0, 0]);
        let x = char_at(4, 10, 0, 2);
        assert_eq!(u32_at(&bytes, x), u32::from('x'));
        // "é" as e plus a combining acute accent.
        let e = flags_at(4, 10, 0, 3);
        assert_eq!(u16_at(&bytes, e) & FLAG_COMBINED, FLAG_COMBINED);
        let table = HEADER_BYTES + 4 + 4 * 10 * CELL_BYTES;
        assert_eq!(u32_at(&bytes, table), 1);
        assert_eq!(
            (u16_at(&bytes, table + 4), u16_at(&bytes, table + 6)),
            (0, 3)
        );
        let length = usize::from(u16_at(&bytes, table + 8));
        assert_eq!(
            &bytes[table + 10..table + 10 + length],
            "e\u{301}".as_bytes()
        );
        let (cursor, cols, wraps) = cursor_and_wraps(&handle).unwrap();
        assert_eq!((cursor, cols), (Cell { col: 1, row: 3 }, 10));
        assert_eq!(wraps, [false, true, false, false]);
    }

    #[test]
    fn modes_follow_the_program() {
        let (handle, _woken) = terminal(10, 4);
        assert_eq!(modes(&handle), Modes::default());
        handle
            .feed_blocking(b"\x1b[?1h\x1b[?1000h\x1b[?1006h")
            .unwrap();
        handle.flush_blocking();
        assert_eq!(
            modes(&handle),
            Modes {
                app_cursor: true,
                mouse: true,
                sgr_mouse: true,
                utf8_mouse: false,
                alt_screen: false,
            }
        );
        let bytes = snapshot(&handle, true);
        assert_eq!(
            bytes[10],
            MODE_APP_CURSOR | MODE_MOUSE | MODE_SGR_MOUSE | MODE_PLAIN_ASCII
        );
        handle
            .feed_blocking(b"\x1b[?1006l\x1b[?1005h\x1b[?1049h")
            .unwrap();
        handle.flush_blocking();
        let after = modes(&handle);
        assert!(after.utf8_mouse && after.alt_screen && !after.sgr_mouse);
    }
}
