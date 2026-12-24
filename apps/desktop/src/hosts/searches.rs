//! Smart folders, named queries and tile preferences. The core encrypts
//! these device-only settings. Live sessions never come from the log.
use std::collections::HashMap;

use gpui::{
    AppContext as _, Context, IntoElement, ParentElement as _, Styled as _, WeakEntity, Window, div,
};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    WindowExt as _,
    input::{Input, Textarea, TextareaState},
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    v_flex,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{
    AppState, HostsEvent, HostsFilter, HostsScreen, InputState,
    controls::{ControlButton, ControlKind},
    hosts_view,
};
use crate::{language::tr, theme::metrics};

const SAVED: &str = "host_searches";
const HISTORY: &str = "host_history";
const CARDS: &str = "host_cards";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Filter {
    name: String,
    text: String,
    tags: Vec<String>,
}

impl Filter {
    fn new(name: String, filter: &HostsFilter) -> Self {
        Self {
            name,
            text: filter.text().trim().to_owned(),
            tags: filter.tags().to_vec(),
        }
    }

    fn bounded(&self) -> bool {
        self.name.chars().count() <= 48
            && !self.name.chars().any(char::is_control)
            && self.text.len() <= 1024
            && !self.text.chars().any(char::is_control)
            && self.tags.len() <= 32
            && self.tags.iter().map(String::len).sum::<usize>() <= 1024
            && (!self.text.is_empty() || !self.tags.is_empty())
    }
}

fn filter_tags(value: &str) -> Vec<String> {
    value
        .lines()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
#[test]
fn filter_tags_keep_commas_spaces_and_order() {
    assert_eq!(
        filter_tags("db, eu\r\n\n internal net \n  \nМосква"),
        ["db, eu", " internal net ", "Москва"]
    );
}

fn read_filters(state: &AppState, key: &str) -> Option<Vec<Filter>> {
    match state.core()?.device_preference(key).ok()? {
        Some(value) => serde_json::from_value(value).ok(),
        None => Some(Vec::new()),
    }
}

#[derive(Clone, Copy)]
pub(super) struct CardFields(u16);
pub(super) const ADDRESS: u16 = 1;
pub(super) const USER: u16 = 2;
pub(super) const PORT: u16 = 4;
pub(super) const OS: u16 = 8;
pub(super) const FAVORITE: u16 = 16;
pub(super) const TAGS: u16 = 32;
pub(super) const LAST: u16 = 64;
pub(super) const ACTIVE: u16 = 128;
pub(super) const COLOR: u16 = 256;
pub(super) const STATUS: u16 = 512;

impl Default for CardFields {
    fn default() -> Self {
        Self(USER | OS | FAVORITE | TAGS | ACTIVE | COLOR)
    }
}

impl CardFields {
    pub(super) fn subtitle(
        self,
        host: &super::HostItem,
        group: Option<&str>,
        live: usize,
        last: Option<std::time::SystemTime>,
    ) -> String {
        let telnet = host.primary_telnet();
        let mut parts = Vec::new();
        if self.has(STATUS) {
            parts.push(
                if live == 0 {
                    tr("Idle", "Нет сессий")
                } else {
                    tr("Connected", "Подключено")
                }
                .to_owned(),
            );
        }
        if self.has(LAST) {
            parts.push(
                last.map(crate::dates::date_time)
                    .unwrap_or_else(|| "—".to_owned()),
            );
        }
        let mut endpoint = String::new();
        if self.has(USER)
            && let Some(user) = host.primary_username()
        {
            endpoint.push_str(user);
        }
        let show_address = self.has(ADDRESS) && (host.title() != host.address || self.has(PORT));
        if show_address {
            if !endpoint.is_empty() {
                endpoint.push('@');
            }
            if self.has(PORT) && host.address.contains(':') && !host.address.starts_with('[') {
                endpoint.push_str(&format!("[{}]", host.address));
            } else {
                endpoint.push_str(&host.address);
            }
        }
        if self.has(PORT) {
            let port = host.primary_port();
            if show_address {
                endpoint.push(':');
            } else if !endpoint.is_empty() {
                parts.push(std::mem::take(&mut endpoint));
            }
            endpoint.push_str(&port.to_string());
        }
        if !endpoint.is_empty() {
            parts.push(endpoint);
        }
        parts.push(
            if telnet {
                "Telnet"
            } else if host.has_telnet() {
                "SSH / Telnet"
            } else {
                "SSH"
            }
            .to_owned(),
        );
        if let Some(group) = group {
            parts.push(group.to_owned());
        }
        if self.has(TAGS) {
            parts.extend(
                host.tags
                    .iter()
                    .filter(|t| !self.has(FAVORITE) || !t.eq_ignore_ascii_case("Favorite"))
                    .cloned(),
            );
        }
        parts.join(" · ")
    }

    pub(super) fn load(state: &AppState) -> Self {
        state
            .core()
            .and_then(|core| core.device_preference(CARDS).ok().flatten())
            .and_then(|value| serde_json::from_value(value).ok())
            .map(Self)
            .unwrap_or_default()
    }

    pub(super) fn has(self, field: u16) -> bool {
        self.0 & field != 0
    }
}

#[cfg(test)]
#[test]
fn primary_telnet_endpoint_keeps_its_port_and_username() {
    let host = super::HostItem {
        record_id: Uuid::nil(),
        vault_id: Uuid::nil(),
        revision: 1,
        label: None,
        address: "2001:db8::1".to_owned(),
        tags: Vec::new(),
        color: Default::default(),
        username: Some("root".to_owned()),
        port: Some(2222),
        os_family: None,
        group_id: None,
        path: Vec::new(),
        created_at: String::new(),
        modified_at: String::new(),
        data: json!({"primary_protocol": "telnet", "telnet": {"username": "operator"}}),
        secrets_set: Vec::new(),
    };
    assert_eq!(
        CardFields(ADDRESS | PORT | USER).subtitle(&host, None, 0, None),
        "operator@[2001:db8::1]:23 · Telnet"
    );
    assert_eq!(
        CardFields(PORT | USER).subtitle(&host, None, 0, None),
        "operator · 23 · Telnet"
    );
}

// One encrypted device preference, retaining the last 32 vaults. Read
// the single-slot Run 21 format until the first navigation upgrades it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
struct Place {
    vault: Uuid,
    folder: Uuid,
    #[serde(default)]
    parents: Vec<Uuid>,
}

fn places(value: serde_json::Value) -> Vec<Place> {
    if value.is_object() {
        serde_json::from_value(value).into_iter().collect()
    } else {
        serde_json::from_value(value).unwrap_or_default()
    }
}

fn save_place(mut previous: Vec<Place>, vault: Uuid, path: &[Uuid]) -> serde_json::Value {
    previous.retain(|entry| entry.vault != vault);
    if let Some((&folder, parents)) = path.split_last() {
        previous.insert(
            0,
            Place {
                vault,
                folder,
                parents: parents.iter().rev().take(24).copied().collect(),
            },
        );
    }
    previous.truncate(32);
    if previous.is_empty() {
        serde_json::Value::Null
    } else {
        json!(previous)
    }
}

impl HostsScreen {
    pub(super) fn restore_location(&mut self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let Some(vault) = state.vault_id() else {
            return;
        };
        self.restored_location = Some(vault);
        if state.location().is_some() {
            return;
        }
        let Some(value) = state
            .core()
            .and_then(|core| core.device_preference("host_view").ok().flatten())
        else {
            return;
        };
        let Some(place) = places(value).into_iter().find(|e| e.vault == vault) else {
            return;
        };
        if let Some(folder) = std::iter::once(place.folder)
            .chain(place.parents)
            .find(|id| state.group(*id).is_some())
        {
            self.state
                .update(cx, |state, cx| state.set_location(Some(folder), cx));
        }
    }

    pub(super) fn remember_location(&self, folder: Option<Uuid>, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        if !state.is_unlocked() || state.location() != folder {
            return;
        }
        let Some(vault) = state.vault_id() else {
            return;
        };
        let Some(Ok(previous)) = state.core().map(|core| core.device_preference("host_view"))
        else {
            return;
        };
        let path: Vec<_> = state
            .location_path()
            .iter()
            .map(|group| group.record_id)
            .collect();
        let value = save_place(places(previous.unwrap_or_default()), vault, &path);
        self.persist("host_view", value, cx);
    }

    pub(crate) fn set_live_hosts(&mut self, live: HashMap<Uuid, usize>, cx: &mut Context<Self>) {
        if self.activity.live == live {
            return;
        }
        self.activity.live = live;
        self.log_loaded = false;
        self.log_load = None;
        if self
            .filter
            .text()
            .to_ascii_lowercase()
            .contains("connected")
        {
            self.apply_query(cx);
        } else {
            self.ensure_activity(cx);
            cx.notify();
        }
    }

    pub(super) fn ensure_activity(&mut self, cx: &mut Context<Self>) {
        if self.log_loaded || self.log_load.is_some() {
            return;
        }
        let Some(vault) = self.activity_vault else {
            return;
        };
        if !self.card_fields.has(LAST) {
            let text = self.filter.text().to_ascii_lowercase();
            if !["recent", "since:", "before:"]
                .iter()
                .any(|op| text.contains(op))
            {
                return;
            }
        }
        let Some(core) = self.state.read(cx).core().cloned() else {
            return;
        };
        let load = cx.background_spawn(async move {
            let mut last = HashMap::new();
            for entry in core.connection_log_list()? {
                if let Some(host) = entry.host.filter(|h| h.vault_id == vault)
                    && let Some(time) = crate::dates::parse(&entry.started_at)
                {
                    let current = last.entry(host.record_id).or_insert(time);
                    *current = (*current).max(time);
                }
            }
            Ok::<_, shellpp_core::CoreError>(last)
        });
        self.log_load = Some(cx.spawn(async move |this, cx| {
            let result = load.await;
            let _ = this.update(cx, |screen, cx| {
                screen.log_load = None;
                if screen.activity_vault != Some(vault) || !screen.state.read(cx).is_unlocked() {
                    return;
                }
                match result {
                    Ok(last) => {
                        screen.activity.last = last;
                        screen.log_loaded = true;
                        screen.apply_query(cx);
                    }
                    Err(error) => {
                        tracing::warn!(code = error.code(), "host activity unavailable");
                        cx.emit(HostsEvent::Toast(
                            tr(
                                "Connection history unavailable",
                                "Журнал подключений недоступен",
                            )
                            .into(),
                        ));
                    }
                }
            });
        }));
    }

    fn persist(&self, key: &str, value: serde_json::Value, cx: &mut Context<Self>) -> bool {
        let saved = self
            .state
            .read(cx)
            .core()
            .is_some_and(|core| core.save_device_preference(key, value).is_ok());
        if !saved {
            cx.emit(HostsEvent::Toast(
                tr(
                    "Could not save host preferences",
                    "Не удалось сохранить настройки серверов",
                )
                .into(),
            ));
        }
        saved
    }

    pub(super) fn record_filter(&self, cx: &mut Context<Self>) {
        let item = Filter::new(String::new(), &self.filter);
        // Never automatically store Quick Connect or plain search text.
        if !self.state.read(cx).is_unlocked()
            || !hosts_view::structured(&item.text)
            || !item.bounded()
        {
            return;
        }
        let Some(mut history) = read_filters(self.state.read(cx), HISTORY) else {
            return;
        };
        if history.first() == Some(&item) {
            return;
        }
        history.retain(|entry| *entry != item);
        history.insert(0, item);
        history.truncate(8);
        self.persist(HISTORY, json!(history), cx);
    }

    fn use_filter(&mut self, item: &Filter, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.read(cx).is_unlocked() {
            return;
        }
        if item.tags.iter().any(|tag| {
            !self
                .tags
                .iter()
                .any(|t| t.to_lowercase() == tag.to_lowercase())
        }) {
            cx.emit(HostsEvent::Toast(
                tr("Some tags no longer exist", "Некоторых меток уже нет").into(),
            ));
            return;
        }
        self.state
            .update(cx, |state, cx| state.set_location(None, cx));
        self.filter.clear_tags();
        for tag in &item.tags {
            self.filter.toggle_tag(tag);
        }
        self.filter.set_text(item.text.clone());
        self.search.update(cx, |input, cx| {
            input.set_value(item.text.clone(), window, cx)
        });
        self.refilter(cx);
        self.scroll_to_top();
    }

    fn save_filter(&self, in_vault: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_dialog(in_vault, None, window, cx);
    }

    fn filter_dialog(
        &self,
        in_vault: bool,
        editing: Option<(Uuid, shellpp_core::service::snippets::HostFilter)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let initial = editing.as_ref().map(|(_, f)| f.clone()).unwrap_or_else(|| {
            shellpp_core::service::snippets::HostFilter {
                name: String::new(),
                text: self.filter.text().trim().to_owned(),
                tags: self.filter.tags().to_vec(),
            }
        });
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr("Filter name", "Название фильтра"))
                .default_value(initial.name)
        });
        let query = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr("Search query", "Поисковый запрос"))
                .default_value(initial.text)
        });
        let tags = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 4)
                .placeholder(tr("One tag per line", "Одна метка на строку"))
                .default_value(initial.tags.join("\n"))
        });
        let screen = cx.entity().downgrade();
        let vault = self.activity_vault;
        let snapshot = self.filter.clone();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (name, query, tags) = (name.clone(), query.clone(), tags.clone());
            let screen = screen.clone();
            let snapshot = snapshot.clone();
            let editing = editing.clone();
            let mut description = v_flex().gap_2().child(Input::new(&name));
            if in_vault {
                description = description.child(Input::new(&query)).child(Textarea::new(&tags))
                    .child(tr("The name, query and tags will be included in vault exports and may sync with Hosts.", "Название, запрос и метки попадут в экспорт и могут синхронизироваться вместе с серверами."));
            }
            dialog
                .title(if editing.is_some() {
                    tr("Edit vault filter", "Изменить фильтр хранилища")
                } else if in_vault {
                    tr("Save in personal vault", "Сохранить в личном хранилище")
                } else {
                    tr("Save filter on this device", "Сохранить фильтр на устройстве")
                })
                .description(description)
                .show_cancel(true)
                .ok_text(tr("Save", "Сохранить"))
                .on_ok(move |_, window, cx| {
                    let name = name.read(cx).value().to_string();
                    screen.update(cx, |this, cx| {
                        if this.activity_vault != vault || vault.is_none() {
                            return false;
                        }
                        if !in_vault {
                            return this.store_named_filter(Filter::new(name.trim().to_owned(), &snapshot), window, cx);
                        }
                        let state = this.state.read(cx);
                        if state.vault_id() != vault || !state.is_unlocked() {return false;}
                        let Some(core) = state.core() else {return false;};
                        let Some(vault_id) = vault else {return false;};
                        let item = Filter {
                            name,
                            text: query.read(cx).value().to_string(),
                            tags: filter_tags(&tags.read(cx).value()),
                        };
                        let data = json!(item).as_object().cloned().unwrap_or_default();
                        let result = match &editing {
                            Some((id, expected)) => core.host_filter_edit(vault_id,*id,expected,data),
                            None => core.host_filter_save(shellpp_core::service::snippets::RecordInput {
                                vault_id, record_id: None, data,
                            }),
                        };
                        if let Err(error) = result {
                            let message = match error {
                                shellpp_core::CoreError::NotFound => tr("Filter changed or was deleted. Reopen it to edit the latest version.", "Фильтр изменён или удалён. Откройте его заново для правки актуальной версии."),
                                _ => tr("Check the name, query and tags. Tags must be unique.", "Проверьте имя, запрос и метки. Метки не должны повторяться."),
                            };
                            crate::shell::show_toast(message,window,cx);
                            return false;
                        }
                        this.state.update(cx,|state,cx| state.reload_records(cx));
                        true
                    }).unwrap_or(true)
                })
        });
    }

    fn store_named_filter(
        &self,
        item: Filter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(mut saved) = read_filters(self.state.read(cx), SAVED) else {
            crate::shell::show_toast(
                tr("Saved filters unavailable", "Фильтры недоступны").to_owned(),
                window,
                cx,
            );
            return false;
        };
        let reason = if saved.len() >= 24 {
            Some(tr(
                "Up to 24 filters per device",
                "Лимит на устройство — 24 фильтра",
            ))
        } else if item.name.is_empty() || item.name.chars().count() > 48 {
            Some(tr(
                "Use a name of 1–48 characters",
                "Укажите имя длиной от 1 до 48 знаков",
            ))
        } else if !item.bounded() {
            Some(tr(
                "Use a shorter filter",
                "Сократите запрос или число тегов",
            ))
        } else if saved
            .iter()
            .any(|s| s.name.to_lowercase() == item.name.to_lowercase())
        {
            Some(tr("That name is taken", "Такое название уже есть"))
        } else {
            None
        };
        if let Some(reason) = reason {
            crate::shell::show_toast(reason.to_owned(), window, cx);
            return false;
        }
        saved.push(item);
        self.persist(SAVED, json!(saved), cx)
    }

    pub(super) fn filter_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let screen = cx.entity().downgrade();
        let query = self.filter.clone();
        let fields = self.card_fields;
        ControlButton::new("save-host-search", ControlKind::Ghost)
            .height(metrics::rpx(28.))
            .icon(Lucide::Bookmark)
            .tooltip(tr(
                "Filters, searches and card fields",
                "Фильтры, поиск и поля карточек",
            ))
            .dropdown_menu(move |menu, window, cx| {
                filter_popup(menu, &screen, &query, fields, window, cx)
            })
    }
}

fn filter_popup(
    mut menu: PopupMenu,
    screen: &WeakEntity<HostsScreen>,
    query: &HostsFilter,
    fields: CardFields,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(owner) = screen.upgrade() else {
        return menu;
    };
    let state = owner.read(cx).state.read(cx);
    let saved = read_filters(state, SAVED).unwrap_or_default();
    let recent = read_filters(state, HISTORY).unwrap_or_default();
    menu = menu.min_w(metrics::scaled(225., cx));
    for (title, text) in [
        (tr("Browse folders", "Обзор папок"), ""),
        (tr("All hosts", "Все серверы"), "is:all"),
        (tr("Favorites", "Избранное"), "is:favorite"),
        (
            tr("Recently connected", "Недавние подключения"),
            "is:recent",
        ),
        (tr("Active", "Активные"), "is:connected"),
        (tr("Recently added", "Недавно добавленные"), "is:new"),
        (tr("Ungrouped", "Без группы"), "is:ungrouped"),
        (tr("Groups", "Группы"), "is:group"),
        (
            tr("No saved SSH credentials", "Без сохранённых данных SSH"),
            "is:unconfigured",
        ),
        (
            tr("Possible duplicates", "Возможные дубликаты"),
            "is:duplicate",
        ),
    ] {
        let filter = Filter {
            name: String::new(),
            text: text.to_owned(),
            tags: Vec::new(),
        };
        menu = menu.item(
            action(screen, title, move |this, w, cx| {
                this.use_filter(&filter, w, cx)
            })
            .checked(query.text() == text && query.tags().is_empty()),
        );
    }
    menu = menu
        .item(action(
            screen,
            tr("Compare duplicates…", "Сравнить дубликаты…"),
            |this, w, cx| {
                super::duplicates::open(this.state.clone(), w, cx);
            },
        ))
        .separator();
    if query.is_active() {
        menu = menu
            .item(action(
                screen,
                tr("Save filter…", "Сохранить фильтр…"),
                |this, w, cx| this.save_filter(false, w, cx),
            ))
            .item(action(
                screen,
                tr("Save in personal vault…", "Сохранить в личном хранилище…"),
                |this, w, cx| this.save_filter(true, w, cx),
            ));
    }
    if let Some(vault) = state.vault_id()
        && let Some(entries) = state.core().and_then(|core| core.host_filters(vault).ok())
        && !entries.is_empty()
    {
        #[derive(Clone, Copy)]
        enum Choice {
            Apply,
            Edit,
            Remove,
        }
        for (title, choice) in [
            (tr("Vault filters", "Фильтры хранилища"), Choice::Apply),
            (
                tr("Edit vault filter…", "Изменить фильтр хранилища…"),
                Choice::Edit,
            ),
            (
                tr("Delete vault filter…", "Удалить фильтр из хранилища…"),
                Choice::Remove,
            ),
        ] {
            let entries = entries.clone();
            let screen = screen.clone();
            menu = menu.submenu(title, window, cx, move |mut sub, _, _| {
                for (id, filter) in entries.iter().cloned() {
                    let label = format!("{} · {}", filter.name, &id.to_string()[24..]);
                    sub = sub.item(action(&screen, label, move |this, w, cx| {
                        let state = this.state.read(cx);
                        if !state.is_unlocked() || state.vault_id() != Some(vault) {
                            return;
                        }
                        if matches!(choice, Choice::Edit) {
                            this.filter_dialog(true, Some((id, filter.clone())), w, cx);
                        } else if matches!(choice, Choice::Remove) {
                            let state = this.state.clone();
                            let filter = filter.clone();
                            w.open_alert_dialog(cx, move |dialog, _, _| {
                                let state = state.clone();
                                let filter = filter.clone();
                                dialog
                                    .title(tr(
                                        "Delete from personal vault?",
                                        "Удалить из личного хранилища?",
                                    ))
                                    .description(format!(
                                        "{} · {}\n{}\n{}",
                                        filter.name,
                                        &id.to_string()[24..],
                                        filter.text,
                                        filter.tags.join(", ")
                                    ))
                                    .show_cancel(true)
                                    .ok_text(tr("Delete", "Удалить"))
                                    .on_ok(move |_, w, cx| {
                                        let deleted = state.update(cx, |s, cx| {
                                            let deleted = s.is_unlocked()
                                                && s.vault_id() == Some(vault)
                                                && s.core().is_some_and(|core| {
                                                    core.host_filter_delete_if_unchanged(
                                                        vault, id, &filter,
                                                    )
                                                    .is_ok()
                                                });
                                            if deleted {
                                                s.reload_records(cx);
                                            }
                                            deleted
                                        });
                                        if !deleted {
                                            crate::shell::show_toast(
                                                tr(
                                                    "Filter changed or unavailable",
                                                    "Фильтр изменён или недоступен",
                                                )
                                                .to_owned(),
                                                w,
                                                cx,
                                            );
                                        }
                                        true
                                    })
                            });
                        } else {
                            this.use_filter(
                                &Filter {
                                    name: filter.name.clone(),
                                    text: filter.text.clone(),
                                    tags: filter.tags.clone(),
                                },
                                w,
                                cx,
                            );
                        }
                    }));
                }
                sub
            });
        }
    }
    for (title, items, remove) in [
        (tr("Saved filters", "Мои фильтры"), saved.clone(), false),
        (tr("Delete filter", "Удалить фильтр"), saved, true),
        (tr("Recent filters", "История фильтров"), recent, false),
    ] {
        if items.is_empty() {
            continue;
        }
        let screen = screen.clone();
        let history = items[0].name.is_empty();
        menu = menu.submenu(title, window, cx, move |mut sub, _, _| {
            for item in items.iter().cloned() {
                let label = if history {
                    item.text.clone()
                } else {
                    item.name.clone()
                };
                sub = sub.item(action(&screen, label, move |this, w, cx| {
                    if remove {
                        if let Some(mut saved) = read_filters(this.state.read(cx), SAVED) {
                            saved.retain(|entry| entry != &item);
                            this.persist(SAVED, json!(saved), cx);
                        }
                    } else {
                        this.use_filter(&item, w, cx);
                    }
                }));
            }
            if history {
                sub = sub.separator().item(action(
                    &screen,
                    tr("Clear history", "Очистить историю"),
                    |this, _, cx| {
                        this.persist(HISTORY, serde_json::Value::Null, cx);
                    },
                ));
            }
            sub
        });
    }
    let target = screen.clone();
    menu.submenu(
        tr("Tile fields", "Поля карточки"),
        window,
        cx,
        move |sub, _, _| field_choices(sub, &target, fields),
    )
    .item(action(
        screen,
        tr("Search syntax…", "Подсказки поиска…"),
        help,
    ))
}

fn field_choices(
    mut sub: PopupMenu,
    target: &WeakEntity<HostsScreen>,
    fields: CardFields,
) -> PopupMenu {
    for (field, title) in [
        (ADDRESS, tr("Address", "Адрес")),
        (PORT, tr("Port", "Порт")),
        (USER, tr("Username", "Пользователь")),
        (OS, tr("OS icon", "Значок ОС")),
        (COLOR, tr("Color", "Цвет")),
        (FAVORITE, tr("Favorite", "Избранное")),
        (TAGS, tr("Tags", "Метки")),
        (ACTIVE, tr("Session count", "Число сессий")),
        (STATUS, tr("Session status", "Статус сессии")),
        (LAST, tr("Last connection", "Последнее подключение")),
    ] {
        sub = sub.item(
            action(target, title, move |this, _, cx| {
                set_card_fields(this, CardFields(this.card_fields.0 ^ field), cx);
            })
            .checked(fields.has(field)),
        );
    }
    sub.separator().item(action(
        target,
        tr("Restore default fields", "Восстановить поля по умолчанию"),
        |this, _, cx| set_card_fields(this, CardFields::default(), cx),
    ))
}

fn set_card_fields(this: &mut HostsScreen, fields: CardFields, cx: &mut Context<HostsScreen>) {
    if this.persist(CARDS, json!(fields.0), cx) {
        this.card_fields = fields;
        this.ensure_activity(cx);
        cx.notify();
    }
}

fn help(_: &mut HostsScreen, window: &mut Window, cx: &mut Context<HostsScreen>) {
    let intro = tr(
        "Use spaces between terms, commas for alternatives and a minus sign to exclude.",
        "Разделяйте условия пробелом, варианты — запятой. Минус исключает совпадения.",
    );
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let body = v_flex()
            .gap(metrics::rpx(8.))
            .child(intro)
            .child("tag:prod,web -group:test port:22,2222")
            .child("user:root address:10. os:linux note:db")
            .child("protocol:ssh is:connected -is:favorite")
            .child(tr("Last connection in UTC", "Последнее подключение по UTC"))
            .child("since:2026-01-01 before:2026-02-01");
        dialog
            .title(tr("Search operators", "Операторы поиска"))
            .description(body)
    });
}

fn action(
    screen: &WeakEntity<HostsScreen>,
    label: impl Into<String>,
    run: impl Fn(&mut HostsScreen, &mut Window, &mut Context<HostsScreen>) + 'static,
) -> PopupMenuItem {
    let screen = screen.clone();
    let label = label.into();
    PopupMenuItem::element(move |_, _| {
        div()
            .flex_1()
            .truncate()
            .child(label.clone())
            .into_any_element()
    })
    .on_click(move |_, window, cx| {
        let _ = screen.update(cx, |this, cx| run(this, window, cx));
    })
}

#[cfg(test)]
mod place_tests {
    use super::*;
    #[test]
    fn upgrading_single_place_keeps_each_vault_and_only_clears_its_own_root() {
        let [a, b, parent, folder] = [1, 2, 3, 4].map(Uuid::from_u128);
        let old = places(json!({"vault":a,"folder":folder}));
        let entries = places(save_place(old, b, &[parent, folder]));
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].parents, vec![parent]);
        let remaining = places(save_place(entries, b, &[]));
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].vault, a);
    }
}
