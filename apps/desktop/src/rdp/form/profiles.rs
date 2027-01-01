//! Saved destinations only. A password, a certificate or a permission is
//! never part of a desktop profile. Preserve a missing gateway as missing.
use super::*;
use crate::panels::picker;
use crate::sessions::DirectGateway;
use crate::state::records_edit::{has_tag, normalize_tag};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use serde::{Deserialize, Serialize};
use shellpp_core::service::dto::RecordRef;
use uuid::Uuid;

mod offer;
pub(in crate::rdp) use offer::PasswordOffer;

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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) group_id: Option<Uuid>,
    // Not part of the profile format, the host list never receives the secret.
    #[serde(skip)]
    revision: Option<Uuid>,
}

impl Profile {
    pub(crate) fn favorite(&self) -> bool {
        has_tag(&self.tags, "Favorite")
    }

    pub(in crate::rdp) fn set_favorite(&mut self, enabled: bool) {
        if enabled && !self.favorite() {
            self.tags.push("Favorite".into());
        } else if !enabled {
            self.tags
                .retain(|tag| !tag.eq_ignore_ascii_case("Favorite"));
        }
    }

    pub(crate) fn saved_password(&self) -> bool {
        self.revision.is_some()
    }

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
        picker::matches(query, &self.name)
            || picker::matches(query, &self.caption())
            || self.tags.iter().any(|tag| picker::matches(query, tag))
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
    remember: bool,
    had_password: bool,
    tags: Option<Entry>,
    tag_error: Option<&'static str>,
    group_id: Option<Uuid>,
    favorite: bool,
    // Another window can replace the details while keeping the same UUID.
    // Confirm only the exact profile the user saw when they chose Delete.
    pub(super) deleting: Option<Profile>,
    error: Option<&'static str>,
}

pub(crate) fn read(state: &AppState) -> Result<Vec<Profile>, ()> {
    let (value, versions) = state.core().ok_or(())?.rdp_profiles().map_err(|_| ())?;
    let mut profiles: Vec<Profile> = serde_json::from_value(value).map_err(|_| ())?;
    for profile in &mut profiles {
        profile.revision = versions.get(&profile.id).copied();
    }
    Ok(profiles)
}

// A pull may finish between the UI's read and the actual write. Check the
// entire snapshot under the core's lock, including local password revisions.
pub(in crate::rdp) fn write(
    state: &AppState,
    previous: &[Profile],
    entries: &[Profile],
    password: Option<(Uuid, Option<secrecy::SecretString>)>,
) -> Result<(), ()> {
    let revisions = previous
        .iter()
        .filter_map(|profile| Some((profile.id, profile.revision?)))
        .collect();
    state
        .core()
        .ok_or(())?
        .save_rdp_profiles_if_unchanged(
            &serde_json::to_value(previous).map_err(|_| ())?,
            &revisions,
            serde_json::to_value(entries).map_err(|_| ())?,
            password,
        )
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
    pub(super) fn matching_account(&self, cx: &App) -> Option<&Profile> {
        let profile = self.profile.as_ref()?;
        let via = self
            .route
            .selected
            .as_ref()
            .map(|g| (g.id, g.address.clone(), g.port));
        (profile.details == self.details(cx).ok()? && profile.via == via).then_some(profile)
    }

    pub(in crate::rdp) fn offers_password(&self, cx: &App) -> bool {
        !self.allow_tls_only
            && self.matching_account(cx).is_some_and(|p| {
                p.saved_password() && self.route.state.read(cx).rdp_profiles().contains(p)
            })
    }

    // The SSH and certificate prompts can stay open while another window
    // changes the route, deletes the desktop or replaces its password.
    // Check before accepting the certificate or writing a new pin.
    pub(in crate::rdp) fn recheck_login(&self, saved: bool, cx: &App) -> Result<(), Failure> {
        self.route.resolve(cx)?;
        if saved
            && (!self.offers_password(cx)
                || !read(self.route.state.read(cx))
                    .is_ok_and(|list| self.profile.as_ref().is_some_and(|p| list.contains(p))))
        {
            return Err(Failure::Closed);
        }
        Ok(())
    }

    pub(super) fn saved_password(&self, cx: &App) -> Option<secrecy::SecretString> {
        if !self.offers_password(cx) {
            return None;
        }
        let profile = self.matching_account(cx)?;
        let revision = profile.revision?;
        self.route.resolve(cx).ok()?;
        self.route
            .state
            .read(cx)
            .core()?
            .rdp_password(&serde_json::to_value(profile).ok()?, revision)
            .ok()
    }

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
        let page_panel = |panel: gpui::Div, cx: &Context<RdpTab>| {
            panel.key_context(dialog::KEY_CONTEXT).on_action(
                cx.listener(|tab, _: &dialog::Dismiss, window, cx| tab.close_profiles(window, cx)),
            )
        };
        // The search icon and accessible name still identify the input
        // without a separate caption when only two rows fit below it.
        let compact_search = !page.editing
            && page.host.is_none()
            && window.viewport_size().height <= metrics::scaled(350., cx);
        let mut view = v_flex()
            .id("rdp-profile-page")
            .test_support()
            .gap(if compact_search {
                metrics::SPACE_1
            } else {
                metrics::SPACE_3
            })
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
            .child(if compact_search {
                input
            } else {
                widgets::field(label, input, page.error, cx).into_any_element()
            });
        if page.editing {
            let Some(tags) = &page.tags else {
                return page_panel(form_panel("rdp-profile-scroll", view, [], window, cx), cx);
            };
            let tags_label = tr("Tags", "Теги");
            let tags = widgets::text_input_with(
                Input::new(&tags.input).aria_label(tags_label),
                &tags.input,
                "rdp-profile-tags",
                page.tag_error.is_some(),
                window,
                cx,
            );
            let favorite = Checkbox::new("rdp-profile-favorite")
                .label(tr("Favorite", "В избранном"))
                .text_size(metrics::FONT_SIZE_BODY)
                .checked(page.favorite)
                .on_change(cx.listener(|tab, checked: &bool, _, cx| {
                    if let Some(page) = tab.form.page.as_mut() {
                        page.favorite = *checked;
                        cx.notify();
                    }
                }));
            let state = self.route.state.read(cx);
            view = view
                .when(!state.groups().is_empty(), |view| {
                    view.child(widgets::field(
                        tr("Group", "Группа"),
                        page.group_picker(&self.route.state, cx),
                        None,
                        cx,
                    ))
                })
                .child(widgets::field(tags_label, tags, page.tag_error, cx))
                .child(favorite);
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
            let has_input =
                !self.allow_tls_only && self.input(Field::Password).read(cx).text().len() != 0;
            let check = Checkbox::new("rdp-profile-remember")
                .label(if page.had_password && has_input {
                    tr("Replace the saved password", "Заменить сохранённый пароль")
                } else {
                    tr(
                        "Remember password on this device",
                        "Запомнить пароль на этом устройстве",
                    )
                })
                .text_size(metrics::FONT_SIZE_BODY)
                .checked(page.remember)
                .on_change(cx.listener(|tab, checked: &bool, _, cx| {
                    if let Some(page) = tab.form.page.as_mut() {
                        page.remember = *checked;
                        page.error = None;
                        cx.notify();
                    }
                }));
            let body = view
                .when(has_input || page.had_password, |view| view.child(check))
                .child(widgets::caption(if page.had_password && !page.remember {
                    tr("Saving will remove the stored password.", "При сохранении пароль будет удалён.")
                } else if self.allow_tls_only {
                    tr("With TLS without NLA enabled, enter the password manually each time.", "Если разрешён TLS без NLA, вводите пароль вручную при каждом подключении.")
                } else if page.remember {
                    tr("Double-click to connect. If host sync is enabled, this profile syncs too. The encrypted password stays on this device.", "Для подключения дважды нажмите на хост. Если включена синхронизация хостов, профиль появится на других устройствах. Зашифрованный пароль останется на этом устройстве.")
                } else {
                    tr(
                        "If host sync is enabled, this profile syncs too. To save a password on this device, enter it on the connection form.",
                        "Если включена синхронизация хостов, профиль появится на других устройствах. Чтобы запомнить пароль здесь, введите его в форме подключения.",
                    )
                },
                    cx,
                ));
            return page_panel(
                form_panel(
                    "rdp-profile-scroll",
                    body,
                    [cancel.into_any_element(), save.into_any_element()],
                    window,
                    cx,
                ),
                cx,
            );
        }
        let Ok(profiles) = matching(self.route.state.read(cx), page.host.as_deref()) else {
            let body = view.child(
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
            );
            return page_panel(
                form_panel(
                    "rdp-picker-scroll",
                    body,
                    [
                        neutral_button("rdp-profile-retry", tr("Retry", "Повторить"), cx)
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.notify()))
                            .into_any_element(),
                    ],
                    window,
                    cx,
                ),
                cx,
            );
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
            .overflow_y_scroll()
            .on_scroll_wheel(widgets::contain_scroll);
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
                            tr("Delete profile", "Удалить профиль")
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
        if page.deleting.is_some() {
            view = view.child(widgets::caption(tr(
                "Sync will also remove this profile from your other devices. Trusted certificates are kept.",
                "При синхронизации профиль удалится и с других устройств. Доверенные сертификаты сохранятся.",
            ), cx));
        }
        if page.host.is_some() {
            return page_panel(form_panel("rdp-picker-scroll", view, [], window, cx), cx);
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
        page_panel(
            form_panel(
                "rdp-picker-scroll",
                view,
                [new.into_any_element()],
                window,
                cx,
            ),
            cx,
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
        let mut page = Page::new(editing, None, value, window, cx);
        if editing {
            let profile = self.form.profile.as_ref();
            let state = self.form.route.state.read(cx);
            page.group_id = match profile {
                Some(p) => p.group_id.filter(|id| state.group(*id).is_some()),
                None => state.location(),
            };
            page.favorite = profile.is_some_and(Profile::favorite);
            let tags = profile
                .map(|p| {
                    p.tags
                        .iter()
                        .filter(|t| !t.eq_ignore_ascii_case("Favorite"))
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(tr("Separated by commas", "Через запятую"))
                    .default_value(tags)
            });
            let subscription = cx.subscribe_in(
                &input,
                window,
                |tab, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => tab.save_profile(window, cx),
                    InputEvent::Change => {
                        if let Some(page) = tab.form.page.as_mut() {
                            page.tag_error = None;
                            cx.notify();
                        }
                    }
                    _ => {}
                },
            );
            page.tags = Some(Entry {
                input,
                _subscription: subscription,
            });
        }
        page.had_password = editing
            && self
                .form
                .matching_account(cx)
                .is_some_and(Profile::saved_password);
        page.remember = page.had_password;
        window.focus(&page.input.focus_handle(cx), cx);
        self.form.page = Some(page);
        cx.notify();
    }
}

impl Page {
    fn group_picker(
        &self,
        state: &Entity<AppState>,
        cx: &Context<RdpTab>,
    ) -> impl IntoElement + use<> {
        let selected = self.group_id;
        let tab = cx.weak_entity();
        let state = state.clone();
        let root = tr("Top level", "Верхний уровень");
        let title = selected
            .map(|id| state.read(cx).group_path_label(id))
            .unwrap_or_else(|| root.to_owned());
        let editor = self.input.entity_id();
        ControlButton::new("rdp-profile-group", ControlKind::Neutral)
            .select_field()
            .label(title.clone())
            .tooltip(title)
            .trailing_icon(Lucide::ChevronDown)
            .dropdown_menu(move |mut menu, _, cx| {
                let state = state.read(cx);
                let groups = state.groups();
                menu = menu.scrollable(true).min_w(metrics::scaled(200., cx));
                for id in std::iter::once(None).chain(groups.iter().map(|g| Some(g.record_id))) {
                    let name = id
                        .map(|id| state.group_path_label(id))
                        .unwrap_or_else(|| root.to_owned());
                    let tab = tab.clone();
                    menu = menu.item(PopupMenuItem::new(name).checked(selected == id).on_click(
                        move |_, _, cx| {
                            let _ = tab.update(cx, |tab, cx| {
                                if let Some(page) = tab.form.page.as_mut()
                                    && page.input.entity_id() == editor
                                {
                                    page.group_id = id;
                                    cx.notify();
                                }
                            });
                        },
                    ));
                }
                menu
            })
    }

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
            remember: false,
            had_password: false,
            tags: None,
            tag_error: None,
            group_id: None,
            favorite: false,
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
        let Ok(previous) = read(state) else {
            return self.profile_error(cx);
        };
        let mut list = previous.clone();
        let Some(i) = list.iter().position(|p| p == profile) else {
            return self.profile_error(cx);
        };
        list.remove(i);
        if write(state, &previous, &list, None).is_err() {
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
        let remember = page.remember;
        let group_id = page.group_id;
        let favorite = page.favorite;
        let Some(input) = &page.tags else {
            return;
        };
        let mut tags = Vec::new();
        for raw in input
            .text(cx)
            .split(',')
            .filter(|raw| !raw.trim().is_empty())
        {
            let Ok(tag) = normalize_tag(raw) else {
                page.tag_error = Some(tr(
                    "Use up to 64 characters per tag.",
                    "В одном теге может быть до 64 символов.",
                ));
                cx.notify();
                return;
            };
            if !has_tag(&tags, &tag) {
                tags.push(tag);
            }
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
        if group_id.is_some_and(|id| state.group(id).is_none()) {
            return self.profile_error(cx);
        }
        let Ok(previous) = read(state) else {
            return self.profile_error(cx);
        };
        let mut list = previous.clone();
        let id = if let Some(current) = &self.form.profile {
            let Some(i) = list.iter().position(|p| p == current) else {
                return self.profile_error(cx);
            };
            list.remove(i).id
        } else {
            Uuid::new_v4()
        };
        let mut profile = Profile {
            id,
            name,
            details,
            tags,
            group_id,
            via: route.map(|(g, _)| (g.id, g.address, g.port)),
            revision: None,
        };
        if favorite {
            profile.set_favorite(true);
        }
        list.insert(0, profile.clone());
        let password = self.form.input(Field::Password).read(cx);
        let supplied = !self.form.allow_tls_only && password.text().len() != 0;
        if remember
            && !supplied
            && !self
                .form
                .matching_account(cx)
                .is_some_and(Profile::saved_password)
        {
            return self.profile_error(cx);
        }
        let change = if remember && !supplied {
            // Renaming alone preserves a password. The core drops it on any
            // change to the account, destination or gateway.
            None
        } else {
            Some((id, remember.then(|| crate::lock::secret_text(password))))
        };
        if write(state, &previous, &list, change).is_err() {
            return self.profile_error(cx);
        }
        self.form
            .route
            .state
            .update(cx, |state, cx| state.reload_rdp_profiles(cx));
        profile.revision = self
            .form
            .route
            .state
            .read(cx)
            .rdp_profiles()
            .iter()
            .find(|p| p.id == id)
            .and_then(|p| p.revision);
        if remember && supplied {
            self.form.password = Some(Entry::new(Field::Password, String::new(), window, cx));
        }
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
fn opt_in_password_is_never_prefilled_and_can_be_forgotten(cx: &mut gpui::TestAppContext) {
    use crate::rdp::tests::{close, open};
    use gpui_kit::test::TestWindowExt as _;
    use secrecy::ExposeSecret as _;
    let (handle, tab) = open("desktop.office", cx);
    cx.update_window(handle, |_, window, cx| {
        window.input("alex", cx);
        window.click("rdp-password", cx);
        window.input(" temporary ", cx);
        window.click("rdp-save-profile", cx);
        window.click("rdp-profile-tags", cx);
        window.input("Office, lab, LAB", cx);
        window.click("rdp-profile-favorite", cx);
        window.click("rdp-profile-remember", cx);
        window.click("rdp-profile-confirm", cx);
        window.render_frame(cx);
        assert!(tab.read(cx).password_is_empty(cx));
        let state = tab.read(cx).form.route.state.clone();
        let saved = state.read(cx).rdp_profiles()[0].clone();
        assert_eq!(saved.tags, ["Office", "lab", "Favorite"]);
        assert!(saved.favorite());
        assert!(saved.saved_password());
        assert!(!serde_json::to_string(&saved).unwrap().contains("temporary"));
        tab.update(cx, |tab, cx| {
            tab.form.load_profile(saved.clone(), window, cx);
            assert!(tab.password_is_empty(cx));
            assert!(tab.form.recheck_login(true, cx).is_ok());
            let config = tab.form.take_config(window, cx).unwrap();
            assert!(config.password.expose_secret() == " temporary ");
            assert!(!config.allow_tls_only && !config.clipboard);
            tab.form.allow_tls_only = true;
            assert!(tab.form.saved_password(cx).is_none());
            tab.form.allow_tls_only = false;
        });
        window.render_frame(cx);
        window.click("rdp-username", cx);
        window.input("x", cx);
        assert!(tab.read(cx).form.saved_password(cx).is_none());
        tab.update(cx, |tab, cx| {
            tab.form.load_profile(saved.clone(), window, cx);
            cx.notify();
        });
        window.render_frame(cx);
        window.click("rdp-save-profile", cx);
        window.click("rdp-profile-remember", cx);
        window.click("rdp-profile-confirm", cx);
        window.render_frame(cx);
        assert!(!state.read(cx).rdp_profiles()[0].saved_password());
        tab.update(cx, |tab, cx| {
            tab.form.load_profile(saved, window, cx);
            assert!(tab.form.saved_password(cx).is_none());
            assert!(matches!(
                tab.form.recheck_login(true, cx),
                Err(Failure::Closed)
            ));
        });
        close(&tab, window, cx);
    })
    .unwrap();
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
        let original = read(state.read(cx)).unwrap();
        let mut current = original.clone();
        current[0].name = "Renamed desktop".into();
        write(state.read(cx), &original, &current, None).unwrap();
        assert!(write(state.read(cx), &original, &[], None).is_err());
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
