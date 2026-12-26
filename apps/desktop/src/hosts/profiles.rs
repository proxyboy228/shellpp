//! Device-only desktops share the Hosts viewport and selection. Keep the two
//! kinds of index distinct so a desktop can never be used as an SSH record.
use super::*;
use crate::{language::tr, rdp::Profile};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HostCard {
    Vault(usize),
    Rdp(usize),
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct HostsListing {
    pub(super) groups: Vec<usize>,
    pub(super) hosts: Vec<HostCard>,
}

fn matches(profile: &Profile, query: &str) -> bool {
    let d = &profile.details;
    query.split_whitespace().all(|term| {
        let raw = term.strip_prefix('-').unwrap_or(term);
        let matched = match raw.split_once(':') {
            Some((key, values)) if hosts_view::structured(raw) => values
                .split(',')
                .filter(|value| !value.is_empty())
                .any(|value| match key {
                    "protocol" => value == "rdp",
                    "port" => value.parse() == Ok(d.port),
                    "user" => d.username.to_lowercase().contains(value),
                    "address" => d.host.to_lowercase().contains(value),
                    "is" => matches!(value, "all" | "ungrouped"),
                    _ => false,
                }),
            _ => raw == "rdp" || profile.matches(raw),
        };
        matched == (term == raw)
    })
}

fn same_endpoint(profile: &Profile, target: &QuickTarget) -> bool {
    target.port.is_none_or(|port| port == profile.details.port)
        && profile.matches_host(&target.host)
}

fn matches_address(profile: &Profile, target: &QuickTarget) -> bool {
    let d = &profile.details;
    same_endpoint(profile, target)
        && target.username.as_deref().is_none_or(|user| {
            d.username.eq_ignore_ascii_case(user)
                || user.split_once('\\').is_some_and(|(domain, login)| {
                    !domain.is_empty()
                        && d.domain.eq_ignore_ascii_case(domain)
                        && d.username.eq_ignore_ascii_case(login)
                })
        })
}

fn desktop_address(text: &str) -> Option<QuickTarget> {
    // An explicit `ssh …` command always keeps its protocol.
    if text.contains(char::is_whitespace) {
        None
    } else {
        parse_address(text)
    }
}

impl HostsScreen {
    /// Opening details can move the grid or put the panel itself under
    /// the pointer before the second press. Consume this pair only once.
    pub(crate) fn profile_mouse_down(
        &mut self,
        id: Uuid,
        event: &gpui::MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        if self.last_click.take() == Some(id)
            && event.button == gpui::MouseButton::Left
            && event.click_count == 2
            && !event.modifiers.secondary()
            && !event.modifiers.shift
            && self.profile(id).is_some()
            && self.state.read(cx).selection().single() == Some(id)
        {
            cx.stop_propagation();
            self.connect_primary(&[id], event.modifiers.alt, cx);
        }
    }

    pub(super) fn card_id(&self, card: HostCard) -> Uuid {
        match card {
            HostCard::Vault(ix) => self.hosts[ix].record_id,
            HostCard::Rdp(ix) => self.profiles[ix].id,
        }
    }

    pub(crate) fn profile(&self, id: Uuid) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub(crate) fn includes_profile(&self, ids: &[Uuid]) -> bool {
        !self.profiles.is_empty() && ids.iter().any(|id| self.profile(*id).is_some())
    }

    pub(super) fn only_profiles(&self, ids: &[Uuid]) -> bool {
        !ids.is_empty() && ids.iter().all(|id| self.profile(*id).is_some())
    }

    pub(super) fn build_listing(&self, location: Option<Uuid>) -> HostsListing {
        let vault = hosts_view::listing_with_activity(
            &self.hosts,
            &self.groups,
            location,
            &self.filter,
            self.sort,
            &self.activity,
        );
        let mut hosts: Vec<_> = vault.hosts.into_iter().map(HostCard::Vault).collect();
        if location.is_none() && self.filter.tags().is_empty() && !self.profiles.is_empty() {
            let query = self.filter.text().to_lowercase();
            let address = desktop_address(query.trim());
            hosts.extend(
                self.profiles
                    .iter()
                    .enumerate()
                    .filter(|(_, profile)| {
                        matches(profile, &query)
                            || address
                                .as_ref()
                                .is_some_and(|target| matches_address(profile, target))
                    })
                    .map(|(ix, _)| HostCard::Rdp(ix)),
            );
            // Profiles have no creation/modification timestamps. Preserve
            // their saved order after the vault records for those modes.
            if self.sort == HostsSort::Name {
                hosts.sort_by_cached_key(|&card| {
                    let name = match card {
                        HostCard::Vault(ix) => self.hosts[ix].title(),
                        HostCard::Rdp(ix) => &self.profiles[ix].name,
                    };
                    (name.to_lowercase(), self.card_id(card))
                });
            }
        }
        HostsListing {
            groups: vault.groups,
            hosts,
        }
    }

    /// Never fall through to SSH quick connect on an ambiguous desktop
    /// address. Require an explicit card choice or an explicit ssh command.
    pub(super) fn search_destination(&self, text: &str, cx: &App) -> SearchTarget {
        // The only multi-word destination syntax is an explicit ssh command.
        // Parse it before matching display names or interpreting filter keys.
        if text.contains(char::is_whitespace)
            && let Some(target) = parse_address(text)
        {
            return SearchTarget::Quick(target);
        }
        if text.is_empty()
            || hosts_view::structured(text)
            || !self.state.read(cx).rdp_profiles_available()
        {
            return SearchTarget::None;
        }
        let host = exact_match(&self.hosts, text);
        if !self.profiles.is_empty() {
            let address = desktop_address(text);
            let folded = text.to_lowercase();
            let mut profiles = self.profiles.iter().filter(|p| {
                p.name.to_lowercase() == folded
                    || p.matches_host(text)
                    || address
                        .as_ref()
                        .is_some_and(|target| matches_address(p, target))
            });
            if let Some(first) = profiles.next() {
                if host.is_some()
                    || profiles.next().is_some()
                    || !self
                        .listing
                        .hosts
                        .iter()
                        .any(|&card| self.card_id(card) == first.id)
                {
                    return SearchTarget::None;
                }
                return SearchTarget::Saved(first.id);
            }
            // A typo in the account must not change the transport.
            if address
                .as_ref()
                .is_some_and(|target| self.profiles.iter().any(|p| same_endpoint(p, target)))
            {
                return SearchTarget::None;
            }
        }
        if let Some(id) = host {
            SearchTarget::Saved(id)
        } else {
            parse_address(text).map_or(SearchTarget::None, SearchTarget::Quick)
        }
    }

    pub(super) fn confirm_remove_profiles(
        &mut self,
        records: Vec<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A vault write and a device preference cannot be removed atomically.
        if !self.only_profiles(&records) {
            cx.emit(HostsEvent::Toast(
                tr(
                    "Remove RDP profiles separately from vault records.",
                    "Удаляйте профили RDP отдельно от записей хранилища.",
                )
                .into(),
            ));
            return;
        }
        let title = if let [id] = records.as_slice() {
            let name = self.title_of(*id).unwrap_or_default();
            if crate::language::russian_ui() {
                format!("Удалить профиль RDP «{name}»?")
            } else {
                format!("Remove RDP profile “{name}”?")
            }
        } else {
            format!(
                "{} ({})",
                tr("Remove RDP profiles?", "Удалить профили RDP?"),
                records.len()
            )
        };
        let body = tr(
            "This removes the saved connection details from this device. Trusted certificates are kept.",
            "Данные подключения будут удалены с этого устройства. Доверенные сертификаты сохранятся.",
        );
        let snapshot = Rc::downgrade(&self.profiles);
        // A hover menu targets its own card, even outside the selection.
        let selection = self.selected_on_screen(cx);
        let screen = cx.weak_entity();
        dialogs::open_remove_confirmation(title, body.into(), window, cx, move |window, cx| {
            let _ = screen.update(cx, |screen, cx| {
                if !screen.state.read(cx).is_unlocked()
                    || !snapshot.ptr_eq(&Rc::downgrade(&screen.profiles))
                    || screen.selected_on_screen(cx) != selection
                {
                    cx.emit(HostsEvent::Toast(strings::selection_changed().into()));
                    return;
                }
                let ids = records.iter().copied().collect();
                if screen
                    .state
                    .update(cx, |state, cx| {
                        crate::rdp::remove_profiles(state, &screen.profiles, &ids, cx)
                    })
                    .is_err()
                {
                    cx.emit(HostsEvent::Toast(
                        tr(
                            "Couldn’t remove the RDP profiles.",
                            "Не удалось удалить профили RDP.",
                        )
                        .into(),
                    ));
                }
                screen.focus.focus(window, cx);
            });
        });
    }
}
