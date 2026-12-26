//! Keyboard invocation of the same menu as a right click. The pointer
//! trigger belongs to a virtualized row, so keep this popup on the screen.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, DismissEvent, Entity, Focusable as _, IntoElement,
    ParentElement as _, Pixels, Point, Subscription, Window, anchored, deferred,
};
use gpui_kit::component::menu::PopupMenu;
use uuid::Uuid;

use super::{CommandHandler, build_popup};
use crate::hosts::{HostsFilter, HostsListing, HostsScreen, HostsSort};
use crate::theme::metrics;

pub(in crate::hosts) struct KeyboardMenu {
    popup: Entity<PopupMenu>,
    position: Point<Pixels>,
    selection: Rc<MenuSelection>,
    _subscriptions: [Subscription; 2],
}

/// Never reinterpret an old menu against a different vault, list or selection.
struct MenuSelection {
    records: Vec<Uuid>,
    generation: u64,
    vault: Option<Uuid>,
    location: Option<Uuid>,
    filter: HostsFilter,
    sort: HostsSort,
    listing: HostsListing,
}

impl MenuSelection {
    fn current(&self, screen: &HostsScreen, cx: &App) -> bool {
        let state = screen.state.read(cx);
        state.is_unlocked()
            && self.generation == state.records_generation()
            && self.vault == state.vault_id()
            && self.location == state.location()
            && self.filter == screen.filter
            && self.sort == screen.sort
            && self.listing == screen.listing
            && self.records == screen.selected_on_screen(cx)
    }
}

impl HostsScreen {
    pub(in crate::hosts) fn open_keyboard_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let records = self.selected_on_screen(cx);
        let Some(&first) = records.first() else {
            return;
        };
        let state = self.state.read(cx);
        if !state.is_unlocked() {
            return;
        }
        let target = state
            .selection()
            .cursor()
            .filter(|id| records.contains(id))
            .unwrap_or(first);
        let selection = Rc::new(MenuSelection {
            records,
            generation: state.records_generation(),
            vault: state.vault_id(),
            location: state.location(),
            filter: self.filter.clone(),
            sort: self.sort,
            listing: self.listing.clone(),
        });
        let viewport = self.scroll.bounds();
        let mut position = viewport.origin;
        if self.layout_key != (0, 0, 0)
            && let Some(bounds) = self.card_bounds(cx).get(&target)
        {
            position = self.content_origin() + bounds.bottom_left();
            position.y = position.y.clamp(viewport.top(), viewport.bottom());
        }

        let screen = cx.entity().downgrade();
        let selected = selection.clone();
        let handler: CommandHandler = Rc::new(move |command, window, cx| {
            let _ = screen.update(cx, |this, cx| {
                if this
                    .keyboard_menu
                    .as_ref()
                    .is_some_and(|menu| Rc::ptr_eq(&menu.selection, &selected))
                    && selected.current(this, cx)
                {
                    this.run_command(command, selected.records.clone(), window, cx);
                }
            });
        });
        let entries = self.context_menu_for(target, cx);
        let focus = self.focus.clone();
        let popup = PopupMenu::build(window, cx, move |menu, window, cx| {
            build_popup(menu.action_context(focus), entries, handler, window, cx)
        });
        let dismiss = cx.subscribe(&popup, |this, popup, _: &DismissEvent, cx| {
            if this
                .keyboard_menu
                .as_ref()
                .is_some_and(|menu| menu.popup == popup)
            {
                this.keyboard_menu = None;
                cx.notify();
            }
        });
        // The screen is notified for filtering and sorting as well as state
        // events. Only observe it for the lifetime of this popup.
        let changed = cx.observe_in(&cx.entity(), window, |this, _, window, cx| {
            if let Some(menu) = &this.keyboard_menu
                && !menu.selection.current(this, cx)
            {
                if menu.popup.focus_handle(cx).contains_focused(window, cx) {
                    this.focus.focus(window, cx);
                }
                this.keyboard_menu = None;
                cx.notify();
            }
        });
        popup.focus_handle(cx).focus(window, cx);
        self.keyboard_menu = Some(KeyboardMenu {
            popup,
            position,
            selection,
            _subscriptions: [dismiss, changed],
        });
        cx.notify();
    }

    pub(in crate::hosts) fn keyboard_menu_layer(&self, cx: &App) -> Option<AnyElement> {
        let menu = self.keyboard_menu.as_ref()?;
        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window_with_margin(metrics::to_px(metrics::SPACE_2, cx))
                    .child(menu.popup.clone()),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY)
            .into_any_element(),
        )
    }
}
