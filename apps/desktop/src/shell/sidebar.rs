//! The sidebar of the Vaults tab (UI 1.2, design-system 2.1, 6): six
//! sections, 196 px (`--width-sidebar`), `--bg-sidebar` with a
//! `--border-subtle` line on the right, no vault header (the vault is chosen
//! on the Vaults tab), 8 px from its edges. Items are 32 px and 2 px apart
//! (12 px inside, a 16 px icon, 10 px to the name), radius 6: `--text-secondary`, hover
//! `--bg-raised-hover`, pressed `--bg-pressed`; the active one has the
//! `--accent-subtle` background and `--text-primary`. Keyboard focus shows
//! the design-system focus ring. Below the six sections, after a
//! separator, **Recently deleted** with a trash icon (UI 1.2, 14; D93).
//!
//! Narrow windows (owner's step 0.5): when the main area next to the full
//! sidebar would be narrower than 600 px (the details panel open in a
//! narrow window), the sidebar collapses into a 56 px strip of the same
//! items as icons, each with its name as a tooltip and the same active
//! state; it expands again as soon as the window is wide enough
//! ([`is_collapsed`]).

use gpui::prelude::*;
use gpui::{App, ClickEvent, FocusHandle, IntoElement, Pixels, SharedString, Window, div, px};
use gpui_kit::TestSupportExt as _;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};

use crate::i18n;
use crate::theme::focus::FocusRingExt as _;
use crate::theme::{self, metrics};

/// Width of the collapsed sidebar: the strip of icons (owner's step 0.5).
pub const WIDTH_COLLAPSED: Pixels = px(56.);
/// The narrowest main area next to the full sidebar; below it the sidebar
/// collapses (owner's step 0.5).
pub const MAIN_AREA_COLLAPSE: Pixels = px(600.);

/// Whether the sidebar is the strip of icons in a `window` px wide window
/// with the details panel open at its chosen width `details` (`None`:
/// closed): the main area next to the full sidebar would be narrower than
/// [`MAIN_AREA_COLLAPSE`]. Measured against the full sidebar, so the
/// collapse itself never flips the decision back, and the sidebar expands
/// as soon as the full one leaves the main area 600 px.
pub fn is_collapsed(window: Pixels, details: Option<Pixels>) -> bool {
    let panel = details.map_or(Pixels::ZERO, |width| {
        super::details::fitted_width(width, window, metrics::at_100(metrics::WIDTH_SIDEBAR))
    });
    window - metrics::at_100(metrics::WIDTH_SIDEBAR) - panel < MAIN_AREA_COLLAPSE
}

/// The sidebar's width: full or collapsed.
pub fn width(collapsed: bool) -> Pixels {
    if collapsed {
        WIDTH_COLLAPSED
    } else {
        metrics::at_100(metrics::WIDTH_SIDEBAR)
    }
}

/// A sidebar section, top to bottom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Section {
    #[default]
    Hosts,
    Keychain,
    PortForwarding,
    Snippets,
    KnownHosts,
    Logs,
    /// Below the separator (UI 1.2, 14).
    RecentlyDeleted,
}

impl Section {
    /// The six sections above the separator, in sidebar order.
    pub const ALL: [Section; 6] = [
        Section::Hosts,
        Section::Keychain,
        Section::PortForwarding,
        Section::Snippets,
        Section::KnownHosts,
        Section::Logs,
    ];

    /// Every item, Recently deleted last (the focus handles' order).
    pub const ITEMS: [Section; 7] = [
        Section::Hosts,
        Section::Keychain,
        Section::PortForwarding,
        Section::Snippets,
        Section::KnownHosts,
        Section::Logs,
        Section::RecentlyDeleted,
    ];

    pub fn label(self) -> &'static str {
        crate::language::label(match self {
            Section::Hosts => i18n::nav::HOSTS,
            Section::Keychain => i18n::nav::KEYCHAIN,
            Section::PortForwarding => i18n::nav::PORT_FORWARDING,
            Section::Snippets => i18n::nav::SNIPPETS,
            Section::KnownHosts => i18n::nav::KNOWN_HOSTS,
            Section::Logs => i18n::nav::LOGS,
            Section::RecentlyDeleted => i18n::nav::RECENTLY_DELETED,
        })
    }

    /// Icons by meaning (Lucide): server, key, arrow-left-right, braces,
    /// fingerprint (`fingerprint-pattern` in current Lucide), scroll-text,
    /// trash.
    pub fn icon(self) -> Lucide {
        match self {
            Section::Hosts => Lucide::Server,
            Section::Keychain => Lucide::Key,
            Section::PortForwarding => Lucide::ArrowLeftRight,
            Section::Snippets => Lucide::Braces,
            Section::KnownHosts => Lucide::FingerprintPattern,
            Section::Logs => Lucide::ScrollText,
            Section::RecentlyDeleted => Lucide::Trash,
        }
    }

    /// Stable element id of the sidebar item (tests).
    pub fn element_id(self) -> SharedString {
        let id = match self {
            Section::Hosts => "nav-hosts",
            Section::Keychain => "nav-keychain",
            Section::PortForwarding => "nav-port-forwarding",
            Section::Snippets => "nav-snippets",
            Section::KnownHosts => "nav-known-hosts",
            Section::Logs => "nav-logs",
            Section::RecentlyDeleted => "nav-recently-deleted",
        };
        id.into()
    }

    /// Stable element id of the item's tooltip in the collapsed sidebar
    /// (tests).
    pub fn tooltip_id(self) -> SharedString {
        format!("{}-tooltip", self.element_id()).into()
    }

    /// Whether the section has a screen yet (the others show the placeholder):
    /// Hosts, and Known Hosts from stage 2b (`crate::known_hosts`).
    pub fn is_built(self) -> bool {
        matches!(self, Section::Hosts | Section::KnownHosts)
    }
}

/// The sidebar with `active` highlighted; `focus` holds the focus handles of
/// the items in [`Section::ITEMS`] order; `on_select` runs on a click (or
/// Enter / Space on a focused item). `collapsed`: the strip of icons, the
/// names in tooltips ([`is_collapsed`]).
pub fn sidebar(
    active: Section,
    focus: &[FocusHandle; 7],
    collapsed: bool,
    on_select: impl Fn(Section, &mut Window, &mut App) + Clone + 'static,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let tokens = theme::tokens(cx);
    let surface = theme.sidebar;
    let hover = theme.secondary_hover;
    let pressed = theme.secondary_active;
    let item = |section: Section, focus: &FocusHandle| {
        let selected = section == active;
        let on_select = on_select.clone();
        h_flex()
            .id(section.element_id())
            .role(gpui::Role::Button)
            .aria_label(section.label())
            .aria_selected(selected)
            .test_support()
            .h(metrics::HEIGHT_NAV_ITEM)
            .flex_none()
            .px(metrics::SPACE_3)
            .gap(metrics::GAP_NAV_ICON)
            .items_center()
            .when(collapsed, |item| {
                let label = section.label();
                let id = section.tooltip_id();
                item.justify_center().tooltip(move |window, cx| {
                    let id = id.clone();
                    Tooltip::element(move |_, _| div().id(id.clone()).test_support().child(label))
                        .build(window, cx)
                })
            })
            .rounded(metrics::RADIUS_CONTROL)
            .cursor_pointer()
            .track_focus(focus)
            .tab_index(0)
            .focus_ring_visible(surface, cx)
            .text_size(metrics::FONT_SIZE_BODY)
            .when(selected, |item| {
                item.bg(tokens.accent_subtle.hsla())
                    .text_color(theme.sidebar_accent_foreground)
                    .font_weight(metrics::FONT_WEIGHT_MEDIUM)
            })
            .when(!selected, |item| {
                item.text_color(theme.muted_foreground)
                    .hover(move |style| style.bg(hover))
                    .active(move |style| style.bg(pressed))
            })
            .child(Icon::new(section.icon()).size(metrics::rpx(16.)))
            .when(!collapsed, |item| {
                item.child(div().flex_1().min_w_0().truncate().child(section.label()))
            })
            .on_click(move |_: &ClickEvent, window, cx| on_select(section, window, cx))
    };
    let mut items: Vec<_> = Section::ITEMS
        .into_iter()
        .zip(focus)
        .map(|(section, focus)| item(section, focus))
        .collect();
    let trash = items.pop();
    v_flex()
        .id("sidebar")
        .test_support()
        .flex_none()
        .w(metrics::rems_of(width(collapsed)))
        .h_full()
        .p(metrics::SPACE_2)
        .gap(metrics::GAP_NAV_ITEM)
        .bg(surface)
        .border_r_1()
        .border_color(theme.sidebar_border)
        .children(items)
        .child(
            div()
                .id("sidebar-separator")
                .test_support()
                .flex_none()
                .my(metrics::SPACE_2)
                .h(px(1.))
                .bg(theme.sidebar_border),
        )
        .children(trash)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn six_sections_in_spec_order_with_their_icons() {
        let labels: Vec<&str> = Section::ALL.iter().map(|section| section.label()).collect();
        assert_eq!(
            labels,
            [
                "Hosts",
                "Keychain",
                "Port Forwarding",
                "Snippets",
                "Known Hosts",
                "Logs"
            ]
        );
        let icons: Vec<Lucide> = Section::ALL.iter().map(|section| section.icon()).collect();
        assert_eq!(
            icons,
            [
                Lucide::Server,
                Lucide::Key,
                Lucide::ArrowLeftRight,
                Lucide::Braces,
                Lucide::FingerprintPattern,
                Lucide::ScrollText
            ]
        );
        let built: Vec<Section> = Section::ALL
            .into_iter()
            .filter(|section| section.is_built())
            .collect();
        assert_eq!(built, [Section::Hosts, Section::KnownHosts]);
        // Recently deleted comes last, below the separator (UI 1.2, 14).
        assert_eq!(Section::ITEMS[..6], Section::ALL);
        assert_eq!(Section::ITEMS[6], Section::RecentlyDeleted);
        assert_eq!(Section::RecentlyDeleted.label(), "Recently deleted");
        assert_eq!(Section::RecentlyDeleted.icon(), Lucide::Trash);
    }

    #[test]
    fn the_sidebar_collapses_below_a_600_px_main_area() {
        // Without the details panel the minimum window (960 px) leaves 740.
        assert!(!is_collapsed(px(960.), None));
        // The 380 px panel at 960 px leaves 360: the strip of icons.
        assert!(is_collapsed(
            px(960.),
            Some(metrics::at_100(metrics::WIDTH_DETAILS))
        ));
        // It expands once the full sidebar leaves the main area 600 px:
        // 196 + 380 + 600 = 1176.
        assert!(is_collapsed(
            px(1175.),
            Some(metrics::at_100(metrics::WIDTH_DETAILS))
        ));
        assert!(!is_collapsed(
            px(1176.),
            Some(metrics::at_100(metrics::WIDTH_DETAILS))
        ));
        // A wider panel collapses it in a wider window: 196 + 560 + 600.
        assert!(is_collapsed(
            px(1300.),
            Some(metrics::at_100(metrics::WIDTH_DETAILS_MAX))
        ));
        assert!(!is_collapsed(
            px(1356.),
            Some(metrics::at_100(metrics::WIDTH_DETAILS_MAX))
        ));
        assert_eq!(width(true), px(56.));
        assert_eq!(width(false), metrics::at_100(metrics::WIDTH_SIDEBAR));
    }
}
