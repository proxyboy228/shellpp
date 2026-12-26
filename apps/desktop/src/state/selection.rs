//! Selection of records on a screen (UI 2.3: single click selects, Ctrl
//! toggles, Shift selects a range from the anchor in screen order).

use std::collections::HashSet;
use std::sync::Arc;
use uuid::Uuid;

/// How a click changes the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectMode {
    /// Plain click: only this record.
    Replace,
    /// Ctrl+click (Cmd on macOS): add or remove this record.
    Toggle,
    /// Shift+click: everything between the anchor and this record, in the
    /// order the screen shows them.
    Range,
}

/// List actions only run from a focused grid or list. Text inputs, modal
/// dialogs and terminal panes keep their own bindings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SelectionKey {
    Clear,
    Invert,
    Toggle,
}

impl SelectionKey {
    pub(crate) fn parse(stroke: &gpui::Keystroke) -> Option<Self> {
        let primary = gpui::Modifiers::secondary_key();
        let additive = gpui::Modifiers {
            shift: true,
            ..primary
        };
        match stroke.key.as_str() {
            "a" if stroke.modifiers == additive => Some(Self::Clear),
            "i" if stroke.modifiers == primary => Some(Self::Invert),
            "space" if stroke.modifiers == primary => Some(Self::Toggle),
            _ => None,
        }
    }

    pub(crate) fn apply(self, selection: &mut Selection, order: &[Uuid]) {
        match self {
            Self::Clear => selection.clear(),
            Self::Invert => {
                let inverted = order
                    .iter()
                    .copied()
                    .filter(|id| !selection.contains(id))
                    .collect();
                selection.select_all(inverted);
            }
            Self::Toggle => {
                let cursor = selection
                    .cursor()
                    .filter(|id| order.contains(id))
                    .or_else(|| order.first().copied());
                if let Some(id) = cursor {
                    selection.apply(id, SelectMode::Toggle, order);
                }
            }
        }
    }
}

/// The selected record ids, in selection order, and the range anchor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    ids: Vec<Uuid>,
    // Keep click order in ids. Share the lookup table across snapshots so
    // rendering a long selection doesn't scan the entire range for each row.
    membership: Option<Arc<HashSet<Uuid>>>,
    anchor: Option<Uuid>,
    cursor: Option<Uuid>,
}

impl Selection {
    pub fn ids(&self) -> &[Uuid] {
        &self.ids
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn contains(&self, id: &Uuid) -> bool {
        match &self.membership {
            Some(ids) => ids.contains(id),
            None => self.ids.contains(id),
        }
    }

    fn reindex(&mut self) {
        self.membership =
            (self.ids.len() > 16).then(|| Arc::new(self.ids.iter().copied().collect()));
    }

    /// The only selected record, if exactly one is selected.
    pub fn single(&self) -> Option<Uuid> {
        match self.ids.as_slice() {
            [id] => Some(*id),
            _ => None,
        }
    }

    pub fn anchor(&self) -> Option<Uuid> {
        self.anchor
    }

    /// The moving end of a keyboard or mouse range.
    pub(crate) fn cursor(&self) -> Option<Uuid> {
        self.cursor
    }

    pub(crate) fn select_all(&mut self, ids: Vec<Uuid>) {
        self.anchor = ids.first().copied();
        self.cursor = ids.last().copied();
        self.ids = ids;
        self.reindex();
    }

    /// Add an inclusive range without dropping earlier disjoint selections.
    pub(crate) fn add_range(&mut self, id: Uuid, order: &[Uuid]) {
        let mut previous = std::mem::take(&mut self.ids);
        self.apply(id, SelectMode::Range, order);
        let present: HashSet<_> = previous.iter().copied().collect();
        previous.extend(self.ids.drain(..).filter(|id| !present.contains(id)));
        self.ids = previous;
        self.reindex();
    }

    pub fn clear(&mut self) {
        self.cursor = None;
        self.ids.clear();
        self.membership = None;
        self.anchor = None;
    }

    /// Applies a click on `id`. `order` is the screen order, used by
    /// [`SelectMode::Range`]; without an anchor in `order`, a range click
    /// acts like a plain click.
    pub fn apply(&mut self, id: Uuid, mode: SelectMode, order: &[Uuid]) {
        self.cursor = Some(id);
        match mode {
            SelectMode::Replace => {
                self.ids = vec![id];
                self.anchor = Some(id);
            }
            SelectMode::Toggle => {
                if let Some(position) = self.ids.iter().position(|selected| *selected == id) {
                    self.ids.remove(position);
                } else {
                    self.ids.push(id);
                }
                self.anchor = Some(id);
            }
            SelectMode::Range => {
                let from = self
                    .anchor
                    .and_then(|anchor| order.iter().position(|item| *item == anchor));
                let to = order.iter().position(|item| *item == id);
                match (from, to) {
                    (Some(from), Some(to)) => {
                        let (start, end) = if from <= to { (from, to) } else { (to, from) };
                        self.ids = order[start..=end].to_vec();
                    }
                    _ => return self.apply(id, SelectMode::Replace, order),
                }
            }
        }
        self.reindex();
    }

    /// Drops ids that no longer exist (after a reload or a delete).
    pub fn retain(&mut self, exists: impl Fn(&Uuid) -> bool) {
        let before = self.ids.len();
        self.ids.retain(|id| exists(id));
        if self.ids.len() != before {
            self.reindex();
        }
        if self.cursor.is_some_and(|cursor| !exists(&cursor)) {
            self.cursor = None;
        }
        if self.anchor.is_some_and(|anchor| !exists(&anchor)) {
            self.anchor = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: usize) -> Vec<Uuid> {
        (0..n).map(|_| Uuid::now_v7()).collect()
    }

    #[test]
    fn list_shortcuts_use_the_filtered_order_and_keep_a_toggled_cursor() {
        let order = ids(42);
        let mut selection = Selection::default();
        selection.select_all(order[..20].to_vec());
        SelectionKey::Invert.apply(&mut selection, &order[12..40]);
        assert_eq!(selection.ids(), &order[20..40]);
        SelectionKey::Toggle.apply(&mut selection, &order);
        assert_eq!(selection.cursor(), Some(order[39]));
        assert!(!selection.contains(&order[39]));
        SelectionKey::Toggle.apply(&mut selection, &order);
        assert_eq!(selection.ids(), &order[20..40]);
        SelectionKey::Clear.apply(&mut selection, &order);
        assert!(selection.is_empty());
        assert_eq!(selection.cursor(), None);
        SelectionKey::Toggle.apply(&mut selection, &order[12..]);
        assert_eq!(selection.single(), Some(order[12]));
    }

    #[test]
    fn replace_toggle_and_range() {
        let order = ids(5);
        let mut selection = Selection::default();
        selection.apply(order[1], SelectMode::Replace, &order);
        assert_eq!(selection.ids(), &[order[1]]);
        assert_eq!(selection.single(), Some(order[1]));

        selection.apply(order[3], SelectMode::Toggle, &order);
        assert_eq!(selection.ids(), &[order[1], order[3]]);
        assert_eq!(selection.single(), None);
        selection.apply(order[3], SelectMode::Toggle, &order);
        assert_eq!(selection.ids(), &[order[1]]);

        selection.apply(order[1], SelectMode::Replace, &order);
        selection.apply(order[4], SelectMode::Range, &order);
        assert_eq!(selection.ids(), &order[1..=4]);
        selection.apply(order[0], SelectMode::Range, &order);
        assert_eq!(selection.ids(), &order[0..=1]);
    }

    #[test]
    fn range_without_anchor_selects_one() {
        let order = ids(3);
        let mut selection = Selection::default();
        selection.apply(order[2], SelectMode::Range, &order);
        assert_eq!(selection.ids(), &[order[2]]);
    }

    #[test]
    fn retain_drops_missing_ids_and_anchor() {
        let order = ids(3);
        let mut selection = Selection::default();
        selection.apply(order[0], SelectMode::Replace, &order);
        selection.apply(order[1], SelectMode::Toggle, &order);
        selection.retain(|id| *id != order[1]);
        assert_eq!(selection.ids(), &[order[0]]);
        assert_eq!(selection.anchor(), None);
        selection.clear();
        assert!(selection.is_empty());
    }
}
