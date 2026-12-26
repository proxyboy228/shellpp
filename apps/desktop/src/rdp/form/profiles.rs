//! Saved destinations only. A password, a certificate or a permission is
//! never part of a desktop profile. Preserve a missing gateway as missing.
use super::*;
use crate::panels::picker;
use crate::sessions::DirectGateway;
use serde::{Deserialize, Serialize};
use shellpp_core::service::dto::RecordRef;
use uuid::Uuid;

const KEY: &str = "rdp_profiles_v1";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Details {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub domain: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    id: Uuid,
    pub name: String,
    details: Details,
    via: Option<(RecordRef, String, u16)>,
}

impl Profile {
    fn caption(&self) -> String {
        let d = &self.details;
        let mut line = format!("{} · {}", d.username, endpoint(&d.host, d.port));
        if !d.domain.is_empty() {
            line.push_str(&format!(" · {}", d.domain));
        }
        if let Some((_, address, port)) = &self.via {
            line.push_str(&format!(" · SSH {}", endpoint(address, *port)));
        }
        line
    }

    fn matches(&self, query: &str) -> bool {
        picker::matches(query, &self.name) || picker::matches(query, &self.caption())
    }
}

pub(super) struct Page {
    pub input: Entity<InputState>,
    _subscription: Subscription,
    pub host: Option<String>,
    editing: bool,
    deleting: Option<Uuid>,
    error: Option<&'static str>,
}

fn read(state: &AppState) -> Result<Vec<Profile>, ()> {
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

fn write(state: &AppState, entries: &[Profile]) -> Result<(), ()> {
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
        profiles.retain(|p| p.details.host.eq_ignore_ascii_case(host));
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

    pub(super) fn load_profile(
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
        let input = widgets::text_input(&page.input, "rdp-profile-input", false, window, cx);
        let mut view = v_flex()
            .id("rdp-profile-page")
            .test_support()
            .gap(metrics::SPACE_3)
            .key_context(dialog::KEY_CONTEXT)
            .on_action(
                cx.listener(|tab, _: &dialog::Dismiss, window, cx| tab.close_profiles(window, cx)),
            )
            .child(
                h_flex()
                    .justify_between()
                    .child(dialog::title(
                        if page.editing {
                            tr("Save desktop", "Сохранить профиль")
                        } else if page.host.is_some() {
                            tr("Choose a desktop", "Выберите профиль")
                        } else {
                            tr("Saved desktops", "Сохранённые профили")
                        },
                        cx,
                    ))
                    .child(
                        widgets::text_button(
                            "rdp-profile-back",
                            if page.host.is_some() {
                                tr("New desktop", "Новый профиль")
                            } else {
                                tr("Back", "Назад")
                            },
                            true,
                            cx,
                        )
                        .on_click(cx.listener(
                            |tab, _: &ClickEvent, window, cx| tab.close_profiles(window, cx),
                        )),
                    ),
            )
            .when_some(page.host.clone(), |view, host| {
                view.child(widgets::caption(host, cx))
            })
            .child(widgets::field(
                if page.editing {
                    tr("Name", "Название")
                } else {
                    tr("Search", "Поиск")
                },
                input,
                page.error,
                cx,
            ));
        if page.editing {
            return view
                .child(widgets::caption(tr(
                    "Saved on this device in your encrypted vault. Passwords and clipboard permissions are not saved.",
                    "Профиль сохранится в зашифрованном хранилище на этом устройстве. Пароль и разрешение на обмен через буфер не сохраняются.",
                ),cx))
                .child(h_flex().justify_end().child(dialog::button("rdp-profile-confirm",tr("Save","Сохранить"),dialog::Kind::Accent,true,cx)
                    .on_click(cx.listener(|tab, _: &ClickEvent, window, cx| tab.save_profile(window,cx)))));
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
                .child(
                    widgets::text_button("rdp-profile-retry", tr("Retry", "Повторить"), true, cx)
                        .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.notify())),
                );
        };
        let query = page.input.read(cx).value();
        let empty = profiles.is_empty();
        let mut rows = v_flex()
            .id("rdp-profile-list")
            .w_full()
            .max_h(widgets::PICKER_MAX_HEIGHT)
            .overflow_y_scroll();
        let mut count = 0;
        for profile in profiles.into_iter().filter(|p| p.matches(&query)) {
            let select = profile.clone();
            let confirming = page.deleting == Some(profile.id);
            rows = rows.child(
                h_flex()
                    .flex_none()
                    .gap(metrics::SPACE_2)
                    .child(
                        div().min_w_0().flex_1().child(
                            widgets::dropdown_item(
                                format!("rdp-profile-{count}"),
                                None,
                                profile.name.clone(),
                                Some(profile.caption().into()),
                                self.profile.as_ref() == Some(&profile),
                                cx,
                            )
                            .on_click(cx.listener(
                                move |tab, _: &ClickEvent, window, cx| {
                                    tab.select_profile(&select, window, cx)
                                },
                            )),
                        ),
                    )
                    .child(
                        widgets::text_button(
                            format!("rdp-profile-delete-{count}"),
                            if confirming {
                                tr("Confirm", "Подтвердить")
                            } else {
                                tr("Delete", "Удалить")
                            },
                            true,
                            cx,
                        )
                        .when(confirming, |button| button.text_color(cx.theme().danger))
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
                        "Choose Save profile on the RDP form to add a desktop.",
                        "Нажмите «Сохранить профиль» в форме RDP, чтобы добавить рабочий стол.",
                    )
                } else {
                    tr("No matching desktops", "Подходящих профилей нет")
                },
                cx,
            ));
        }
        if page.host.is_some() {
            return view.child(rows);
        }
        view.child(rows).child(
            h_flex().justify_end().child(
                widgets::text_button(
                    "rdp-profile-new",
                    tr("New desktop", "Новый профиль"),
                    true,
                    cx,
                )
                .on_click(cx.listener(|tab, _: &ClickEvent, window, cx| {
                    tab.form = Form::new(tab.form.route.state.clone(), String::new(), window, cx);
                    tab.close_profiles(window, cx);
                })),
            ),
        )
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
        self.close_profiles(window, cx);
    }

    fn delete_profile(&mut self, profile: &Profile, cx: &mut Context<Self>) {
        let Some(page) = &mut self.form.page else {
            return;
        };
        if page.deleting != Some(profile.id) {
            page.deleting = Some(profile.id);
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
        if self.form.profile.as_ref() == Some(profile) {
            self.form.profile = None;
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
        self.form.profile = Some(profile);
        self.close_profiles(window, cx);
    }
}

impl Details {
    fn validate(&self) -> Result<(), Failure> {
        Config::profile(&self.host, self.port, &self.username, Some(&self.domain)).map(|_| ())
    }
}
