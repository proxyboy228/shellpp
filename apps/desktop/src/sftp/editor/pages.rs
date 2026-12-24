//! Byte windows overlap by four bytes to recover split Unicode characters.
use super::*;

fn decoded(codec: Encoding, bytes: &[u8], page: u64, last: bool) -> Option<String> {
    if page == 0 {
        return Format::decode(bytes, true).ok().map(|(_, text)| text);
    }
    let prefix = bytes.get(..4)?;
    let start = match codec {
        Encoding::Utf8 | Encoding::Utf8Bom if bytes.get(4).is_some_and(|b| b & 0xc0 == 0x80) => {
            prefix.iter().rposition(|b| b & 0xc0 != 0x80)?
        }
        Encoding::Utf8 | Encoding::Utf8Bom => 4,
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let pair = [prefix[2], prefix[3]];
            let unit = if matches!(codec, Encoding::Utf16Le) {
                u16::from_le_bytes(pair)
            } else {
                u16::from_be_bytes(pair)
            };
            if (0xd800..=0xdbff).contains(&unit) {
                2
            } else {
                4
            }
        }
    };
    let mut raw = match codec {
        Encoding::Utf16Le => vec![0xff, 0xfe],
        Encoding::Utf16Be => vec![0xfe, 0xff],
        _ => vec![0xef, 0xbb, 0xbf],
    };
    raw.extend_from_slice(&bytes[start..]);
    Format::decode(&raw, !last).ok().map(|(_, text)| text)
}

impl TextEditor {
    pub(super) fn pages(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let total = self.original.as_ref().map_or(1, Document::page_count);
        let mut row =
            h_flex()
                .gap(metrics::SPACE_1)
                .child(div().text_size(metrics::FONT_SIZE_DENSE).child(format!(
                    "{} {} / {}",
                    tr("Page", "Страница"),
                    self.page + 1,
                    total
                )));
        for (id, label, target) in [
            ("sftp-first", tr("First", "Первая"), 0),
            (
                "sftp-prev",
                tr("Previous", "Назад"),
                self.page.saturating_sub(1),
            ),
            (
                "sftp-next",
                tr("Next", "Далее"),
                (self.page + 1).min(total - 1),
            ),
            ("sftp-last", tr("Last", "Последняя"), total - 1),
        ] {
            row = row.child(
                ControlButton::new(id, ControlKind::Ghost)
                    .label(label)
                    .disabled(target == self.page)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.load_page(target, window, cx)
                    })),
            );
        }
        row
    }

    fn load_page(&mut self, target: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.mode, Mode::Edit) || !self.readonly {
            return;
        }
        let Some(doc) = self
            .original
            .as_ref()
            .filter(|d| d.truncated() && target < d.page_count())
            .cloned()
        else {
            return;
        };
        let Some(handle) = self.panel.upgrade().and_then(|p| {
            let panel = p.read(cx);
            if !Arc::ptr_eq(&panel.sftp()?, &self.channel) {
                return None;
            }
            panel.handle().cloned()
        }) else {
            self.status = tr("Connection changed", "Подключение изменилось").into();
            cx.notify();
            return;
        };
        if self.find.open || self.find.line_open {
            self.hide_find(window, cx);
        }
        self.mode = Mode::Loading;
        let channel = self.channel.clone();
        let path = self.path.clone();
        let codec = self.format.encoding;
        let read = handle.spawn(async move {
            let bytes = channel.preview_page(&path, &doc, target).await.ok()?;
            decoded(codec, &bytes, target, target + 1 == doc.page_count())
        });
        cx.spawn_in(window, async move |this, cx| {
            let text = read.await.ok().flatten();
            let _ = this.update_in(cx, |this, window, cx| {
                this.mode = Mode::Edit;
                if let Some(text) = text {
                    this.page = target;
                    this.status.clear();
                    this.input.update(cx, |field, cx| {
                        field.set_value(text, window, cx);
                        field.set_selected_range(0..0, cx);
                        field.focus(window, cx);
                    });
                } else {
                    this.status = tr(
                        "Cannot read page. Check the file and connection.",
                        "Страница недоступна. Проверьте файл и подключение.",
                    )
                    .into();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_boundaries_never_drop_split_scalars() {
        for codec in [
            Encoding::Utf8,
            Encoding::Utf8Bom,
            Encoding::Utf16Le,
            Encoding::Utf16Be,
        ] {
            let raw = codec.encode("abcdef🐚z");
            for i in 5..raw.len() {
                if matches!(codec, Encoding::Utf16Le | Encoding::Utf16Be) && i % 2 != 0 {
                    continue;
                }
                let a = decoded(codec, &raw[..i], 0, false).unwrap();
                let b = decoded(codec, &raw[i - 4..], 1, true).unwrap();
                assert_eq!(a + &b, "abcdef🐚z");
            }
        }
        assert!(decoded(Encoding::Utf8, b"abcd\x00", 1, true).is_none());
    }
}
