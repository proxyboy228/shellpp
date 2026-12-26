//! Remote Desktop views belong to a single window. A private SSH tunnel
//! never becomes a terminal pane, broadcast target or workspace snapshot.
use super::*;
use crate::rdp::{RdpTab, TitleChanged};
use gpui::Focusable as _;

pub(super) fn status(tab: &RdpTab) -> Option<PaneStatus> {
    if tab.is_online() {
        Some(PaneStatus::Connected)
    } else {
        tab.is_connected().then_some(PaneStatus::Connecting)
    }
}

impl Shell {
    pub(super) fn rdp_tabs(&self) -> impl Iterator<Item = &Entity<RdpTab>> {
        self.contents
            .iter()
            .filter_map(|(_, content)| match content {
                TabContent::Rdp {
                    view: Some((tab, _)),
                    ..
                } => Some(tab),
                _ => None,
            })
    }

    pub(super) fn lock_rdp_tabs(&self, cx: &mut Context<Self>) {
        for tab in self.rdp_tabs() {
            tab.update(cx, |tab, cx| tab.lock(cx));
        }
    }

    /// Returning to Vaults via a panel and starting Rename can bypass the
    /// usual tab focus path. Release held remote keys on those paths too.
    pub(super) fn switch_content(&mut self, next: TopTab, cx: &mut Context<Self>) {
        if self.top_tab != next
            && let TopTab::Session(id) = self.top_tab
            && let Some(TabContent::Rdp {
                view: Some((tab, _)),
                ..
            }) = self.content(id)
        {
            tab.update(cx, |tab, cx| tab.deactivate(cx));
        }
        self.top_tab = next;
    }

    pub(super) fn prepare_rdp_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let TopTab::Session(id) = self.top_tab else {
            return;
        };
        let Some((_, TabContent::Rdp { prefill, view })) =
            self.contents.iter_mut().find(|(key, _)| *key == id)
        else {
            return;
        };
        if !self.state.read(cx).is_unlocked() {
            return;
        }
        let (tab, _) = view.get_or_insert_with(|| {
            let host = prefill.take().and_then(|host| {
                self.state
                    .read(cx)
                    .host(host)
                    .map(|host| host.address.clone())
            });
            let tab = cx.new(|cx| RdpTab::new(self.state.clone(), host, window, cx));
            let title_changed = cx.subscribe(&tab, move |shell, _, event: &TitleChanged, cx| {
                let title = sessions::clean_title(&event.0)
                    .unwrap_or_else(|| SessionKind::Rdp.default_title().to_owned());
                if shell
                    .sessions
                    .retitle(id, title.into(), SessionKind::Rdp.default_icon())
                {
                    cx.notify();
                }
            });
            // Text edits and incoming frames do not change the tab strip.
            let mut last = status(tab.read(cx));
            let status_changed = cx.observe(&tab, move |_, tab, cx| {
                let current = status(tab.read(cx));
                if current != last {
                    last = current;
                    cx.notify();
                }
            });
            (tab, [title_changed, status_changed])
        });
        if self.focus_page && !window.has_active_dialog(cx) {
            self.focus_page = false;
            let shell = cx.weak_entity();
            let tab = tab.downgrade();
            window.defer(cx, move |window, cx| {
                let (Some(shell), Some(tab)) = (shell.upgrade(), tab.upgrade()) else {
                    return;
                };
                let shell = shell.read(cx);
                if shell.state.read(cx).is_unlocked()
                    && shell.top_tab == TopTab::Session(id)
                    && shell.renaming.is_none()
                    && shell.search.is_none()
                    && !window.has_active_dialog(cx)
                {
                    window.focus(&tab.read(cx).focus_handle(cx), cx);
                }
            });
        }
    }
}
