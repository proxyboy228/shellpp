//! Saved destinations only. A password, a certificate or a permission is
//! never part of a desktop profile. Preserve a missing gateway as missing.
use super::*;
use crate::panels::picker;
use crate::sessions::DirectGateway;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use serde::{Deserialize, Serialize};
use shellpp_core::service::dto::RecordRef;
use uuid::Uuid;

const KEY: &str = "rdp_profiles_v1";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Details {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub domain: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Profile {
    pub(crate) id: Uuid,
    pub(crate) name: String,
    pub(crate) details: Details,
    via: Option<(RecordRef, String, u16)>,
}

impl Profile {
    pub(crate) fn gateway(&self) -> Option<(&str, u16)> {
        self.via
            .as_ref()
            .map(|(_, address, port)| (address.as_str(), *port))
    }

    pub(crate) fn caption(&self) -> String {
        let d = &self.details;
        let mut line = format!("{} · {}", d.username, endpoint(&d.host, d.port));
        if !d.domain.is_empty() {
            line.push_str(&format!(" · {}", d.domain));
        }
        if let Some((address, port)) = self.gateway() {
            line.push_str(&format!(" · SSH {}", endpoint(address, port)));
        }
        line
    }

    pub(crate) fn matches(&self, query: &str) -> bool {
        picker::matches(query, &self.name) || picker::matches(query, &self.caption())
    }

    pub(crate) fn matches_host(&self, host: &str) -> bool {
        fn ip(text: &str) -> Option<std::net::IpAddr> {
            text.strip_prefix('[')
                .and_then(|inner| inner.strip_suffix(']'))
                .unwrap_or(text)
                .parse()
                .ok()
        }
        self.details.host.eq_ignore_ascii_case(host)
            || ip(host).is_some_and(|addr| ip(&self.details.host) == Some(addr))
    }
}

pub(super) struct Page {
    pub input: Entity<InputState>,
    _subscription: Subscription,
    scroll: gpui::ScrollHandle,
    pub host: Option<String>,
    editing: bool,
    // Another window can replace the details while keeping the same UUID.
    // Confirm only the exact profile the user saw when they chose Delete.
    pub(super) deleting: Option<Profile>,
    error: Option<&'static str>,
}

pub(crate) fn read(state: &AppState) -> Result<Vec<Profile>, ()> {
    let value = state
        .core()
        .ok_or(())?
        .device_preference(KEY)
        .map_err(|_| ())?;
    match value {
        Some(value) => serde_json::from_value(value).map_err(|_| ()),
        None => Ok(Vec::new()),
    }
}

pub(in crate::rdp) fn write(state: &AppState, entries: &[Profile]) -> Result<(), ()> {
    let value = if entries.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::to_value(entries).map_err(|_| ())?
    };
    state
        .core()
        .ok_or(())?
        .save_device_preference(KEY, value)
        .map_err(|_| ())
}

fn matching(state: &AppState, host: Option<&str>) -> Result<Vec<Profile>, ()> {
    let mut profiles = read(state)?;
    if let Some(host) = host {
        profiles.retain(|p| p.matches_host(host));
    }
    Ok(profiles)
}

impl Form {
    pub(super) fn prefill(&mut self, window: &mut Window, cx: &mut Context<RdpTab>) {
        let host = self.host.text(cx);
        if host.is_empty() {
            return;
        }
        match matching(self.route.state.read(cx), Some(&host)) {
            Ok(list) if list.is_empty() => {}
            Ok(mut list) if list.len() == 1 => self.load_profile(list.remove(0), window, cx),
            // Neither ambiguity nor a failed read authorizes a direct connection.
            _ => self.page = Some(Page::new(false, Some(host), String::new(), window, cx)),
        }
    }

    pub(in crate::rdp) fn load_profile(
        &mut self,
        profile: Profile,
        window: &mut Window,
        cx: &mut Context<RdpTab>,
    ) {
        let d = &profile.details;
        self.host = Entry::new(Field::Host, d.host.clone(), window, cx);
        self.port = Entry::new(Field::Port, d.port.to_string(), window, cx);
        self.username = Entry::new(Field::Username, d.username.clone(), window, cx);
        self.domain = Entry::new(Field::Domain, d.domain.clone(), window, cx);
        self.password = Some(Entry::new(Field::Password, String::new(), window, cx));
        self.route.selected = profile
            .via
            .clone()
            .map(|(id, address, port)| DirectGateway { id, address, port });
        self.invalid = None;
        self.reset_options();
        self.profile = Some(profile);
    }

    pub(super) fn render_profiles(
        &self,
        page: &Page,
        window: &Window,
        cx: &mut Context<RdpTab>,
    ) -> impl IntoElement + use<> {
        let title = if page.editing {
            tr("Save profile", "Сохранить профиль")
        } else if page.host.is_some() {
            tr("Choose a desktop", "Выберите профиль")
        } else {
            tr("Saved desktops", "Сохранённые профили")
        };
        let label = if page.editing {
            tr("Name", "Название")
        } else {
            tr("Search", "Поиск")
        };
        let input = widgets::text_input_with(
            Input::new(&page.input)
                .aria_label(label)
                .when(!page.editing, |input| {
                    input
                        .prefix(
                            Icon::new(IconName::Search)
                                .small()
                                .text_color(cx.theme().muted_foreground),
                        )
                        .cleanable(true)
                }),
            &page.input,
            "rdp-profile-input",
            page.error.is_some(),
            window,
            cx,
        );
        let mut view = v_flex()
            .id("rdp-profile-page")
            .test_support()
            .gap(metrics::SPACE_3)
            .key_context(dialog::KEY_CONTEXT)
            .on_action(
                cx.listener(|tab, _: &dialog::Dismiss, window, cx| tab.close_profiles(window, cx)),
            )
            .child(heading(title, cx).when(!page.editing, |header| {
                let back = ControlButton::new("rdp-profile-back", ControlKind::Ghost)
                    .height(metrics::HEIGHT_TAB)
                    .on_click(cx.listener(|tab, _: &ClickEvent, window, cx| {
                        tab.close_profiles(window, cx)
                    }));
                header.child(if page.host.is_some() {
                    back.icon(Lucide::Plus)
                        .label(tr("New desktop", "Новый профиль"))
                } else {
                    back.icon(Lucide::ArrowLeft).label(tr("Back", "Назад"))
                })
            }))
            .when_some(page.host.clone(), |view, host| {
                view.child(dialog::body(host, cx))
            })
            .child(widgets::field(label, input, page.error, cx));
        if page.editing {
            let cancel = neutral_button("rdp-profile-back", tr("Cancel", "Отмена"), cx).on_click(
                cx.listener(|tab, _: &ClickEvent, window, cx| tab.close_profiles(window, cx)),
            );
            let save = dialog::button(
                "rdp-profile-confirm",
                tr("Save", "Сохранить"),
                dialog::Kind::Accent,
                true,
                cx,
            )
            .on_click(cx.listener(|tab, _: &ClickEvent, window, cx| tab.save_profile(window, cx)));
            return view
                .child(widgets::caption(
                    tr(
                        "This encrypted profile appears in Hosts on this device only. It excludes your password, clipboard permissions and certificate trust.",
                        "Зашифрованный профиль появится в разделе «Хосты» только на этом устройстве. Пароль, разрешение на обмен через буфер и доверие к сертификату в профиль не входят.",
                    ),
                    cx,
                ))
                .child(footer([cancel.into_any_element(), save.into_any_element()], cx));
        }
        let Ok(profiles) = matching(self.route.state.read(cx), page.host.as_deref()) else {
            return view
                .child(
                    widgets::caption(
                        tr(
                            "Could not read saved desktops.",
                            "Не удалось прочитать сохранённые профили.",
                        ),
                        cx,
                    )
                    .id("rdp-profile-read-error")
                    .test_support()
                    .text_color(cx.theme().danger),
                )
                .child(footer(
                    [
                        neutral_button("rdp-profile-retry", tr("Retry", "Повторить"), cx)
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.notify()))
                            .into_any_element(),
                    ],
                    cx,
                ));
        };
        let query = page.input.read(cx).value();
        let empty = profiles.is_empty();
        let mut rows = v_flex()
            .id("rdp-profile-list")
            .w_full()
            .max_h(widgets::PICKER_MAX_HEIGHT)
            .track_scroll(&page.scroll)
            .p(metrics::SPACE_1)
            .pr(metrics::SPACE_3)
            .gap(metrics::SPACE_1)
            .overflow_y_scroll();
        let mut count = 0;
        for profile in profiles.into_iter().filter(|p| p.matches(&query)) {
            let select = profile.clone();
            let confirming = page.deleting.as_ref() == Some(&profile);
            let selected = self.profile.as_ref() == Some(&profile);
            let caption: SharedString = profile.caption().into();
            let description: SharedString = format!("{} · {caption}", profile.name).into();
            let monitor = Icon::new(Lucide::Monitor)
                .small()
                .text_color(cx.theme().muted_foreground);
            rows = rows.child(
                h_flex()
                    .id(SharedString::from(format!(
                        "rdp-profile-row-{}",
                        profile.id
                    )))
                    .flex_none()
                    .gap(metrics::SPACE_2)
                    .child(
                        div().min_w_0().flex_1().child(
                            widgets::dropdown_item(
                                format!("rdp-profile-{count}"),
                                Some(monitor.into_any_element()),
                                profile.name.clone(),
                                Some(caption),
                                selected,
                                cx,
                            )
                            .when(selected, |row| {
                                row.bg(crate::theme::tokens(cx).accent_subtle.hsla())
                            })
                            .tooltip(move |window, cx| {
                                Tooltip::new(description.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(
                                move |tab, _: &ClickEvent, window, cx| {
                                    tab.select_profile(&select, window, cx)
                                },
                            )),
                        ),
                    )
                    .child(
                        ControlButton::new(
                            SharedString::from(format!("rdp-profile-delete-{count}")),
                            if confirming {
                                ControlKind::Danger
                            } else {
                                ControlKind::Ghost
                            },
                        )
                        .height(metrics::HEIGHT_TAB)
                        .label(if confirming {
                            tr("Confirm", "Подтвердить")
                        } else {
                            tr("Delete", "Удалить")
                        })
                        .on_click(cx.listener(
                            move |tab, _: &ClickEvent, _, cx| tab.delete_profile(&profile, cx),
                        )),
                    ),
            );
            count += 1;
        }
        if count == 0 {
            view = view.child(widgets::caption(
                if empty && page.host.is_none() {
                    tr(
                        "Choose Save to Hosts… on the RDP form to add a desktop.",
                        "Чтобы добавить рабочий стол, нажмите «Сохранить в „Хосты“…» в форме RDP.",
                    )
                } else {
                    tr("No matching desktops", "Подходящих профилей нет")
                },
                cx,
            ));
        } else {
            view = view.child(
                div()
                    .relative()
                    .w_full()
                    .child(rows)
                    .child(Scrollbar::vertical(&page.scroll).mode(ScrollbarMode::Always)),
            );
        }
        if page.host.is_some() {
            return view;
        }
        let new = neutral_button("rdp-profile-new", tr("New desktop", "Новый профиль"), cx)
            .on_click(cx.listener(|tab, _: &ClickEvent, window, cx| {
                let had_profile = tab.form.profile.is_some();
                tab.form = Form::new(tab.form.route.state.clone(), String::new(), window, cx);
                if had_profile {
                    cx.emit(TitleChanged(tab.form.tab_title()));
                }
                tab.close_profiles(window, cx);
            }));
        view.child(footer([new.into_any_element()], cx))
    }
}

fn store_error() -> &'static str {
    tr(
        "Could not read or update saved desktops. Reopen the list and try again.",
        "Не удалось прочитать или изменить профили. Откройте список заново.",
    )
}

impl RdpTab {
    pub(super) fn profiles(&mut self, editing: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.form.route.close();
        self.failure = None;
        let mut value = String::new();
        if editing {
            let details = match self.form.details(cx) {
                Ok(d) => d,
                Err(field) => {
                    self.form.invalid = Some(field);
                    window.focus(&self.form.input(field).focus_handle(cx), cx);
                    cx.notify();
                    return;
                }
            };
            if let Err(error) = details.validate().and_then(|_| self.form.route.resolve(cx)) {
                self.failure = Some(error);
                cx.notify();
                return;
            }
            value = self
                .form
                .profile
                .as_ref()
                .map(|p| p.name.clone())
                .unwrap_or(details.host);
        }
        let page = Page::new(editing, None, value, window, cx);
        window.focus(&page.input.focus_handle(cx), cx);
        self.form.page = Some(page);
        cx.notify();
    }
}

impl Page {
    fn new(
        editing: bool,
        host: Option<String>,
        value: String,
        window: &mut Window,
        cx: &mut Context<RdpTab>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |tab, input, event: &InputEvent, window, cx| {
                let Some(page) = &mut tab.form.page else {
                    return;
                };
                match event {
                    InputEvent::Change => {
                        page.error = None;
                        page.deleting = None;
                        page.scroll.set_offset(Default::default());
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } if page.editing => tab.save_profile(window, cx),
                    InputEvent::PressEnter { .. } => {
                        let query = input.read(cx).value();
                        let Ok(profiles) =
                            matching(tab.form.route.state.read(cx), page.host.as_deref())
                        else {
                            return tab.profile_error(cx);
                        };
                        let mut matches = profiles.iter().filter(|p| p.matches(&query));
                        if let Some(profile) = matches.next()
                            && (page.host.is_none() || matches.next().is_none())
                        {
                            tab.select_profile(profile, window, cx);
                        }
                    }
                    _ => {}
                }
            },
        );
        Self {
            input,
            _subscription: subscription,
            scroll: gpui::ScrollHandle::new(),
            host,
            editing,
            deleting: None,
            error: None,
        }
    }
}

impl RdpTab {
    fn close_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .form
            .page
            .take()
            .is_some_and(|page| page.host.is_some())
            && self.form.profile.is_none()
        {
            self.form = Form::new(self.form.route.state.clone(), String::new(), window, cx);
        }
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }

    fn profile_error(&mut self, cx: &mut Context<Self>) {
        if let Some(page) = &mut self.form.page {
            page.error = Some(store_error());
        }
        cx.notify();
    }

    fn select_profile(&mut self, profile: &Profile, window: &mut Window, cx: &mut Context<Self>) {
        if !read(self.form.route.state.read(cx)).is_ok_and(|list| list.contains(profile)) {
            return self.profile_error(cx);
        }
        self.form.load_profile(profile.clone(), window, cx);
        cx.emit(TitleChanged(self.form.tab_title()));
        self.close_profiles(window, cx);
    }

    fn delete_profile(&mut self, profile: &Profile, cx: &mut Context<Self>) {
        let Some(page) = &mut self.form.page else {
            return;
        };
        if page.deleting.as_ref() != Some(profile) {
            page.deleting = Some(profile.clone());
            cx.notify();
            return;
        }
        page.deleting = None;
        let state = self.form.route.state.read(cx);
        let Ok(mut list) = read(state) else {
            return self.profile_error(cx);
        };
        let Some(i) = list.iter().position(|p| p == profile) else {
            return self.profile_error(cx);
        };
        list.remove(i);
        if write(state, &list).is_err() {
            return self.profile_error(cx);
        }
        self.form
            .route
            .state
            .update(cx, |state, cx| state.reload_rdp_profiles(cx));
        if self
            .form
            .profile
            .as_ref()
            .is_some_and(|p| p.id == profile.id)
        {
            self.form.profile = None;
            cx.emit(TitleChanged(self.form.tab_title()));
        }
        cx.notify();
    }

    fn save_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = &mut self.form.page else {
            return;
        };
        if !page.editing {
            return;
        }
        let name = page.input.read(cx).value().trim().to_owned();
        if name.is_empty() || name.chars().count() > 128 || name.contains(char::is_control) {
            page.error = Some(tr("Use 1–128 characters.", "Введите от 1 до 128 символов."));
            cx.notify();
            return;
        }
        let Ok(details) = self.form.details(cx) else {
            return self.close_profiles(window, cx);
        };
        let route = match details.validate().and_then(|_| self.form.route.resolve(cx)) {
            Ok(route) => route,
            Err(error) => {
                self.failure = Some(error);
                return self.close_profiles(window, cx);
            }
        };
        let state = self.form.route.state.read(cx);
        let Ok(mut list) = read(state) else {
            return self.profile_error(cx);
        };
        let id = if let Some(current) = &self.form.profile {
            let Some(i) = list.iter().position(|p| p == current) else {
                return self.profile_error(cx);
            };
            list.remove(i).id
        } else {
            Uuid::new_v4()
        };
        let profile = Profile {
            id,
            name,
            details,
            via: route.map(|(g, _)| (g.id, g.address, g.port)),
        };
        list.insert(0, profile.clone());
        if write(state, &list).is_err() {
            return self.profile_error(cx);
        }
        self.form
            .route
            .state
            .update(cx, |state, cx| state.reload_rdp_profiles(cx));
        self.form.profile = Some(profile);
        cx.emit(TitleChanged(self.form.tab_title()));
        self.close_profiles(window, cx);
    }
}

impl Details {
    fn validate(&self) -> Result<(), Failure> {
        Config::profile(&self.host, self.port, &self.username, Some(&self.domain)).map(|_| ())
    }
}

#[cfg(test)]
#[gpui_kit::test]
fn profile_dialog_keyboard_actions_update_hosts_only_on_save(cx: &mut gpui::TestAppContext) {
    use crate::rdp::tests::{close, open};
    use gpui_kit::test::TestWindowExt as _;

    let (handle, tab) = open("desktop.office", cx);
    cx.update_window(handle, |_, window, cx| {
        window.input("alex", cx);
        window.click("rdp-save-profile", cx);
        window.render_frame(cx);
        assert_eq!(window.find("rdp-profile-input").focused(), Some(true));
        window.press("escape", cx);
        window.render_frame(cx);
        assert_eq!(window.find("rdp-password").focused(), Some(true));
        assert!(
            tab.read(cx)
                .form
                .route
                .state
                .read(cx)
                .rdp_profiles()
                .is_empty()
        );
        window.click("rdp-save-profile", cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let state = tab.read(cx).form.route.state.clone();
        let profiles = state.read(cx).rdp_profiles();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].details.host, "desktop.office");
        assert_eq!(profiles[0].details.username, "alex");
        assert_eq!(window.find("rdp-password").focused(), Some(true));
        window.click("rdp-profiles", cx);
        window.click("rdp-profile-delete-0", cx);
        assert_eq!(state.read(cx).rdp_profiles().len(), 1);
        window.click("rdp-profile-delete-0", cx);
        assert!(state.read(cx).rdp_profiles().is_empty());
        close(&tab, window, cx);
    })
    .unwrap();
}

#[cfg(test)]
#[gpui_kit::test]
fn renamed_profile_requires_a_new_delete_confirmation(cx: &mut gpui::TestAppContext) {
    use crate::rdp::tests::{close, open};
    use gpui_kit::test::TestWindowExt as _;

    let (handle, tab) = open("desktop.office", cx);
    cx.update_window(handle, |_, window, cx| {
        window.input("alex", cx);
        window.click("rdp-save-profile", cx);
        window.click("rdp-profile-confirm", cx);
        window.click("rdp-profiles", cx);
        window.click("rdp-profile-delete-0", cx);
        // Simulate an edit in a second window before the next frame.
        let state = tab.read(cx).form.route.state.clone();
        let mut current = read(state.read(cx)).unwrap();
        current[0].name = "Renamed desktop".into();
        write(state.read(cx), &current).unwrap();
        state.update(cx, |state, cx| state.reload_rdp_profiles(cx));
        window.render_frame(cx);
        window.click("rdp-profile-delete-0", cx);
        assert!(read(state.read(cx)).unwrap() == current);
        window.click("rdp-profile-delete-0", cx);
        assert!(read(state.read(cx)).unwrap().is_empty());
        assert_eq!(tab.read(cx).form.tab_title(), "RDP");
        close(&tab, window, cx);
    })
    .unwrap();
}
