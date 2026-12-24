//! Both dialogs display the same saved tab trees. A tab has no persistent
//! ID, so keep its original slot throughout editing, including after a move.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, SharedString, div, prelude::*};
use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use serde_json::{Value, json};
use shellpp_core::model::{history_entry::host_link, workspace::host_links};
use shellpp_core::service::last_session::{SavedPane, SavedSession, SavedTab, SplitDirection};
use uuid::Uuid;

use super::{ControlButton, ControlKind, label, metrics, strings, tr};
use crate::state::AppState;

pub(super) struct Tabs {
    original: Vec<SavedTab>,
    order: Rc<RefCell<Vec<usize>>>,
    names: HashMap<Uuid, SharedString>,
}

impl Tabs {
    pub(super) fn new(tabs: Vec<SavedTab>, source: Option<&super::WorkspaceView>) -> Self {
        let names = source
            .into_iter()
            .flat_map(|view| &view.host_names)
            .map(|(link, name)| (link.record_id, SharedString::from(name.clone())))
            .collect();
        Self {
            order: Rc::new(RefCell::new((0..tabs.len()).collect())),
            original: tabs,
            names,
        }
    }

    pub(super) fn ordered(&self) -> Vec<SavedTab> {
        self.order
            .borrow()
            .iter()
            .map(|&id| self.original[id].clone())
            .collect()
    }

    pub(super) fn saved_names(&self) -> Vec<Value> {
        host_links(&self.original)
            .iter()
            .filter_map(|link| {
                let name = self
                    .names
                    .get(&link.record_id)
                    .filter(|name| !name.is_empty())?;
                Some(json!({"host": host_link(*link), "name": name.as_ref()}))
            })
            .collect()
    }

    pub(super) fn available(&self, state: &AppState) -> bool {
        self.original
            .iter()
            .flat_map(|tab| tab.root.sessions())
            .any(|session| match session {
                SavedSession::Host(link) | SavedSession::Telnet(link) => {
                    state.host(link.record_id).is_some()
                }
                SavedSession::Local { .. } => true,
                SavedSession::Quick { .. } => false,
            })
    }

    fn describe(&self, pane: &SavedPane, state: &AppState, missing: &mut bool) -> String {
        match pane {
            SavedPane::Split {
                direction,
                children,
                ..
            } => {
                let joiner = match direction {
                    SplitDirection::Row => "  |  ",
                    SplitDirection::Column => "  /  ",
                };
                let children = children
                    .iter()
                    .map(|child| self.describe(child, state, missing))
                    .collect::<Vec<_>>();
                format!("({})", children.join(joiner))
            }
            SavedPane::Leaf { session } => match session {
                SavedSession::Host(link) | SavedSession::Telnet(link) => {
                    let Some(host) = state.host(link.record_id) else {
                        *missing = true;
                        let name = self
                            .names
                            .get(&link.record_id)
                            .filter(|name| !name.is_empty())
                            .map_or(label(strings::UNKNOWN_HOST), |name| name.as_ref());
                        return format!("{} · {name}", tr("Skipped", "Пропущен"));
                    };
                    let ssh = matches!(session, SavedSession::Host(_));
                    let protocol = if ssh { "SSH" } else { "Telnet" };
                    let mut text = format!("{protocol} · {}", host.title());
                    if host.title() != host.address {
                        text.push_str(&format!(" ({})", host.address));
                    }
                    if ssh
                        && host
                            .data
                            .pointer("/ssh/startup_snippet_id")
                            .and_then(Value::as_str)
                            .is_some()
                    {
                        text.push_str(tr(" · startup snippet", " · стартовый сниппет"));
                    }
                    text
                }
                SavedSession::Local { shell } => shell
                    .clone()
                    .unwrap_or_else(|| label(strings::LOCAL_TERMINAL).to_owned()),
                SavedSession::Quick { .. } => {
                    unreachable!("workspace validation excludes quick connections")
                }
            },
        }
    }

    pub(super) fn render(
        &self,
        editable: bool,
        state: &AppState,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let order = self.order.borrow();
        let rows = order.iter().enumerate().map(|(position, &id)| {
            let tab = &self.original[id];
            let mut missing = false;
            let description = self.describe(&tab.root, state, &mut missing);
            let number = position + 1;
            let title = match &tab.title {
                Some(title) => format!("{number}. {title}"),
                None => format!("{} {number}", tr("Tab", "Вкладка")),
            };
            let row = h_flex().flex_none().gap(metrics::SPACE_2).child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(div().text_size(metrics::FONT_SIZE_BODY).child(title))
                    .child(
                        div()
                            .text_size(metrics::FONT_SIZE_CAPTION)
                            .text_color(if missing {
                                cx.theme().warning
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(description),
                    ),
            );
            if !editable {
                return row;
            }
            let controls = [
                (
                    "up",
                    IconName::ArrowUp,
                    tr("Move tab up", "Сдвинуть вкладку вверх"),
                    position == 0,
                    position.checked_sub(1),
                ),
                (
                    "down",
                    IconName::ArrowDown,
                    tr("Move tab down", "Сдвинуть вкладку вниз"),
                    number == order.len(),
                    Some(number),
                ),
                (
                    "remove",
                    IconName::Close,
                    tr("Remove tab", "Убрать вкладку"),
                    order.len() == 1,
                    None,
                ),
            ];
            row.children(
                controls
                    .into_iter()
                    .map(|(action, icon, hint, disabled, target)| {
                        let order = self.order.clone();
                        ControlButton::new(
                            SharedString::from(format!("workspace-tab-{id}-{action}")),
                            ControlKind::Ghost,
                        )
                        .icon(icon)
                        .tooltip(hint)
                        .disabled(disabled)
                        .on_click(move |_, window, _| {
                            let mut order = order.borrow_mut();
                            if order.get(position) != Some(&id) || disabled {
                                return;
                            }
                            if let Some(target) = target {
                                order.swap(position, target);
                            } else {
                                order.remove(position);
                            }
                            window.refresh();
                        })
                    }),
            )
        });
        v_flex()
            .id("workspace-tabs")
            .test_support()
            .min_h_0()
            .max_h(metrics::rpx(240.))
            .overflow_y_scroll()
            .gap(metrics::SPACE_2)
            .children(rows)
    }
}
