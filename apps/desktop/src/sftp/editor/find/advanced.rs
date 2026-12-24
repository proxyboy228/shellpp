//! Regex and Unicode folding operate on a snapshot off the UI thread.
//! Never allow Replace All to apply a partial or stale set of matches.
use super::*;

#[derive(Default)]
pub(super) struct Advanced {
    pub(super) regex: bool,
    pending: Option<gpui::Task<()>>,
    matches: Vec<Range<usize>>,
    current: usize,
    // Cheap identity and stale-result check for the editor's immutable text.
    snapshot: Option<gpui::SharedString>,
    pub(super) message: Option<&'static str>,
    resume: Option<usize>,
}
fn scan(
    text: &str,
    query: &str,
    regex: bool,
    case: bool,
) -> Result<Vec<Range<usize>>, (&'static str, &'static str)> {
    if query.is_empty() {
        return Ok(vec![]);
    }
    if query.len() > 4096 {
        return Err(("Query too long", "Слишком длинный запрос"));
    }
    let pattern = if regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    let re = regex::RegexBuilder::new(&pattern)
        .case_insensitive(!case)
        .multi_line(true)
        .size_limit(1024 * 1024)
        .dfa_size_limit(1024 * 1024)
        .build()
        .map_err(|_| {
            (
                "Invalid or too complex pattern",
                "Ошибка или слишком сложный шаблон",
            )
        })?;
    let mut ranges = Vec::new();
    let start = std::time::Instant::now();
    for found in re.find_iter(text) {
        if found.is_empty() {
            return Err((
                "Empty matches are unsupported",
                "Пустые совпадения не поддерживаются",
            ));
        }
        if ranges.len() >= 50000 || start.elapsed().as_secs() >= 2 {
            return Err((
                "Narrow the search before replacing",
                "Уточните запрос перед заменой",
            ));
        }
        ranges.push(found.range());
    }
    Ok(ranges)
}

impl Advanced {
    pub(super) fn clear(&mut self) {
        self.pending = None;
        self.snapshot = None;
        self.current = 0;
        self.matches.clear();
        self.message = None;
    }
    pub(super) fn count(&self) -> String {
        if self.pending.is_some() {
            return "…".into();
        }
        if self.matches.is_empty() {
            return "0".into();
        }
        format!("{} / {}", self.current + 1, self.matches.len())
    }
    pub(super) fn empty(&self) -> bool {
        self.matches.is_empty()
    }
}

impl TextEditor {
    pub(in crate::sftp::editor) fn advanced_mode(&self) -> bool {
        self.find.advanced.regex || !self.find.match_case
    }
    pub(super) fn schedule_scan(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.input.read(cx).value();
        let query = self.find.query.read(cx).value();
        let regex = self.find.advanced.regex;
        let case = self.find.match_case;
        self.input.update(cx, |field, cx| field.close_search(cx));
        self.find.advanced.pending = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            let (snapshot, found) = cx
                .background_executor()
                .spawn(async move {
                    let result = scan(&snapshot, &query, regex, case);
                    (snapshot, result)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let adv = &mut this.find.advanced;
                adv.pending = None;
                if this.input.read(cx).value() != snapshot {
                    return;
                }
                match found {
                    Ok(matches) => {
                        adv.matches = matches;
                        adv.snapshot = Some(snapshot);
                        if !adv.matches.is_empty() {
                            let resume = adv.resume.take().unwrap_or_default();
                            adv.current = adv.matches.partition_point(|r| r.start < resume)
                                % adv.matches.len();
                            let range = adv.matches[adv.current].clone();
                            this.input
                                .update(cx, |field, cx| field.set_selected_range(range, cx));
                        }
                    }
                    Err((en, ru)) => adv.message = Some(tr(en, ru)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    pub(super) fn advanced_step(&mut self, back: bool, cx: &mut Context<Self>) {
        let adv = &mut self.find.advanced;
        let len = adv.matches.len();
        if len == 0 || adv.snapshot.as_ref() != Some(&self.input.read(cx).value()) {
            return;
        }
        adv.current = (adv.current + if back { len - 1 } else { 1 }) % len;
        let range = adv.matches[adv.current].clone();
        self.input
            .update(cx, |field, cx| field.set_selected_range(range, cx));
        cx.notify();
    }
    pub(super) fn replace_advanced(
        &mut self,
        all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let adv = &mut self.find.advanced;
        let text = self.input.read(cx).value();
        if adv.snapshot.as_ref() != Some(&text) || adv.matches.is_empty() {
            return;
        }
        let current = &adv.matches[adv.current];
        let ranges = if all {
            adv.matches.as_slice()
        } else {
            std::slice::from_ref(current)
        };
        let replacement = self.find.replacement.read(cx).value();
        let Some(result) = replaced(&text, ranges, &replacement, &self.format) else {
            self.find.error = Some(tr(
                "Invalid text or larger than 1 MiB",
                "Недопустимый текст или размер больше 1 МиБ",
            ));
            cx.notify();
            return;
        };
        if result.as_str() == text.as_ref() {
            self.advanced_step(false, cx);
            return;
        }
        adv.resume = (!all).then_some(current.start + replacement.len());
        adv.clear();
        self.input
            .update(cx, |field, cx| field.replace_all(result, window, cx));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_match_ranges_preserve_original_utf8() {
        let text = "ёж ЁЖ 🐚 Ёж";
        let ranges = scan(text, "ёж", false, false).unwrap();
        assert_eq!(ranges.len(), 3);
        assert_eq!(
            replaced(text, &ranges, "x", &Format::default()).unwrap(),
            "x x 🐚 x"
        );
        assert_eq!(scan(text, "^ёж|Ёж$", true, true).unwrap().len(), 2);
        assert!(scan(text, "(", true, true).is_err());
        assert!(scan(text, "^", true, true).is_err());
        assert!(scan(&"a".repeat(50001), "a", true, true).is_err());
    }
}
