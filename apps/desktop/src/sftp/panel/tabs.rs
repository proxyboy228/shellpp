//! Folder tabs share the panel's connection. Only the visible folder
//! has a listing, so a switch always rechecks its contents.
use super::*;
use crate::language::tr;
use crate::sftp::display_name;
use gpui_kit::component::{
    Selectable as _,
    button::{Button, ButtonVariants as _},
};

const MAX_TABS: usize = 12;

struct FolderTab {
    id: u64,
    history: History,
    filter: String,
}

pub(super) struct FolderTabs {
    items: Vec<FolderTab>,
    active: usize,
    next_id: u64,
    scroll: gpui::ScrollHandle,
}

impl FolderTabs {
    pub(super) fn new(path: &str) -> Self {
        Self {
            items: vec![FolderTab {
                id: 0,
                history: History::new(path),
                filter: String::new(),
            }],
            active: 0,
            next_id: 1,
            scroll: gpui::ScrollHandle::new(),
        }
    }

    pub(super) fn active(&self) -> &History {
        &self.items[self.active].history
    }

    pub(super) fn active_mut(&mut self) -> &mut History {
        &mut self.items[self.active].history
    }
}

impl FilePanel {
    pub(crate) fn folder_slots_full(&self) -> bool {
        self.folders.items.len() >= MAX_TABS
    }

    pub(crate) fn new_folder_tab(
        &mut self,
        child: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.folder_slots_full()
            || !self.is_ready()
            || self.path().is_empty()
            || !self.state.read(cx).is_unlocked()
        {
            return;
        }
        let path = match child {
            Some(name)
                if valid_name(name)
                    && self
                        .rows
                        .iter()
                        .any(|entry| entry.name == name && entry.kind == Kind::Folder) =>
            {
                self.child_path(name)
            }
            None => self.path().to_owned(),
            _ => return,
        };
        let id = self.folders.next_id;
        self.folders.next_id += 1;
        self.folders.items.push(FolderTab {
            id,
            history: History::new(&path),
            filter: String::new(),
        });
        self.switch_folder_tab(id, window, cx);
    }

    fn switch_folder_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_ready() || !self.state.read(cx).is_unlocked() {
            return;
        }
        let Some(index) = self.folders.items.iter().position(|tab| tab.id == id) else {
            return;
        };
        if index == self.folders.active {
            return;
        }
        self.folders.items[self.folders.active].filter = self.filter.read(cx).value().to_string();
        self.folders.active = index;
        self.reload_tab(window, cx);
    }

    fn close_folder_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.folders.active;
        if self.folders.items.len() < 2
            || self.folders.items[active].id != id
            || !self.state.read(cx).is_unlocked()
        {
            return;
        }
        self.folders.items.remove(active);
        self.folders.active = active.min(self.folders.items.len() - 1);
        self.reload_tab(window, cx);
    }

    fn reload_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.unlink(cx);
        let filter = self.folders.items[self.folders.active].filter.clone();
        self.filter
            .update(cx, |field, cx| field.set_value(filter, window, cx));
        self.enter_folder(cx);
        self.focus.focus(window, cx);
        let scroll = self.folders.scroll.clone();
        let index = self.folders.active;
        window.on_next_frame(move |_, _| scroll.scroll_to_item(index));
    }

    pub(super) fn render_folder_tabs(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if self.folders.items.len() < 2 {
            return None;
        }
        let active = self.folders.items[self.folders.active].id;
        let tabs = self.folders.items.iter().map(|tab| {
            let path = tab.history.current();
            let title = listing::breadcrumbs(path, self.style)
                .pop()
                .map_or_else(|| path.to_owned(), |crumb| crumb.label);
            let id = tab.id;
            let location = display_name(path);
            Button::new(self.id(&format!("folder-tab-{id}")))
                .ghost()
                .flex_none()
                .h(metrics::rpx(28.))
                .max_w(metrics::rpx(164.))
                .accessibility_label(location.clone())
                .tooltip(location)
                .selected(id == active)
                .child(div().truncate().child(display_name(&title)))
                .on_click(cx.listener(move |panel, _: &ClickEvent, window, cx| {
                    panel.switch_folder_tab(id, window, cx)
                }))
        });
        Some(
            h_flex()
                .flex_none()
                .w_full()
                .gap(metrics::SPACE_1)
                .child(
                    h_flex()
                        .id(self.id("folder-tabs"))
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .gap(metrics::SPACE_1)
                        .overflow_x_scroll()
                        .track_scroll(&self.folders.scroll)
                        .children(tabs),
                )
                .child(
                    ControlButton::new(self.id("new-folder-tab"), ControlKind::Ghost)
                        .icon(Lucide::Plus)
                        .tooltip(tr("New folder tab", "Новая вкладка папки"))
                        .disabled(self.folder_slots_full())
                        .height(metrics::rpx(28.))
                        .on_click(cx.listener(|panel, _: &ClickEvent, window, cx| {
                            panel.new_folder_tab(None, window, cx)
                        })),
                )
                .child(
                    ControlButton::new(self.id("close-folder-tab"), ControlKind::Ghost)
                        .icon(Lucide::X)
                        .tooltip(tr("Close folder tab", "Закрыть вкладку папки"))
                        .height(metrics::rpx(28.))
                        .on_click(cx.listener(move |panel, _: &ClickEvent, window, cx| {
                            panel.close_folder_tab(active, window, cx)
                        })),
                )
                .into_any_element(),
        )
    }
}
