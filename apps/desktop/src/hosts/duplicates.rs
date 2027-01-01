//! Local host comparison. Candidate generation is read-only and separate
//! from sync's duplicate list. Only a confirmed, still-current pair merges.
use super::{
    AppState, HostItem,
    controls::{ControlButton, ControlKind},
    hosts_view,
};
use crate::{language::tr, shell::show_toast, theme::metrics};
use gpui::{
    App, Entity, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};
use gpui_kit::component::{WindowExt as _, checkbox::Checkbox, h_flex, v_flex};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub(super) fn open(state: Entity<AppState>, window: &mut Window, cx: &mut App) {
    let hosts = state.read(cx).hosts();
    let groups = state.read(cx).groups();
    let clusters = Rc::new(hosts_view::duplicate_groups(&hosts, &groups));
    if clusters.is_empty() {
        show_toast(
            tr("No duplicate hosts found", "Дубликатов серверов нет").to_owned(),
            window,
            cx,
        );
        return;
    }
    let page = Rc::new(Cell::new(0usize));
    let chosen = Rc::new(RefCell::new(Vec::<usize>::new()));
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let at = page.get();
        let peers = &clusters[at];
        let count = clusters.len();
        let mut nav = h_flex()
            .gap(metrics::SPACE_2)
            .child(format!("{} / {count}", at + 1));
        for (next, id, title) in [
            (
                (at + count - 1) % count,
                "duplicate-prev",
                tr("Previous", "Назад"),
            ),
            ((at + 1) % count, "duplicate-next", tr("Next", "Далее")),
        ] {
            if count == 1 {
                break;
            }
            let page = page.clone();
            let chosen = chosen.clone();
            nav = nav.child(
                ControlButton::new(id, ControlKind::Ghost)
                    .label(title)
                    .on_click(move |_, window, _| {
                        page.set(next);
                        chosen.borrow_mut().clear();
                        window.refresh();
                    }),
            );
        }
        let heading = tr(
            "Choose two records. The first stays and the second is removed only after review.",
            "Выберите две записи. Первая останется, вторую можно удалить после сравнения.",
        );
        let body = v_flex()
            .gap(metrics::SPACE_2)
            .child(nav)
            .child(heading)
            .child(
                v_flex()
                    .id("duplicate-records")
                    .max_h(metrics::rpx(250.))
                    .overflow_y_scroll()
                    .on_scroll_wheel(crate::panels::widgets::contain_scroll)
                    .gap(metrics::SPACE_2)
                    .children(peers.iter().copied().map(|ix| {
                        let chosen = chosen.clone();
                        let host = &hosts[ix];
                        let role = match chosen.borrow().iter().position(|i| *i == ix) {
                            Some(0) => tr("Keep · ", "Оставить · "),
                            Some(_) => tr("Remove · ", "Удалить · "),
                            None => "",
                        };
                        let title = format!("{role}{} · {}", host.title(), short_id(host));
                        let parent = host
                            .group_id
                            .and_then(|id| groups.iter().find(|g| g.record_id == id))
                            .map_or_else(|| tr("Top level", "Корень"), |g| g.name.as_str());
                        let details = format!("{} · {parent} · {}", host.address, host.modified_at);
                        v_flex()
                            .child(
                                Checkbox::new(SharedString::from(format!(
                                    "duplicate-{}",
                                    host.record_id
                                )))
                                .label(title)
                                .checked(!role.is_empty())
                                .on_click(
                                    move |checked: &bool, window, cx| {
                                        let mut choices = chosen.borrow_mut();
                                        if *checked && choices.len() == 2 {
                                            show_toast(
                                                tr(
                                                    "Select just two hosts",
                                                    "Выберите только два сервера",
                                                )
                                                .to_owned(),
                                                window,
                                                cx,
                                            );
                                            return;
                                        }
                                        choices.retain(|i| *i != ix);
                                        if *checked {
                                            choices.push(ix);
                                        }
                                        window.refresh();
                                    },
                                ),
                            )
                            .child(div().text_size(metrics::FONT_SIZE_CAPTION).child(details))
                    })),
            );
        let chosen = chosen.clone();
        let hosts = hosts.clone();
        let groups = groups.clone();
        let state = state.clone();
        dialog
            .title(tr("Review duplicate hosts", "Сравнить дубликаты"))
            .description(body)
            .show_cancel(true)
            .ok_text(tr("Compare", "Сравнить"))
            .on_ok(move |_, window, cx| {
                let choices = chosen.borrow();
                let [left, right] = choices.as_slice() else {
                    show_toast(
                        tr("Select two hosts", "Выберите два сервера").to_owned(),
                        window,
                        cx,
                    );
                    return false;
                };
                let (keep, remove) = (&hosts[*left], &hosts[*right]);
                let mut reviewed = vec![
                    (keep.record_id, keep.revision),
                    (remove.record_id, remove.revision),
                ];
                for id in keep.path.iter().chain(&remove.path) {
                    if let Some(group) = groups.iter().find(|g| g.record_id == *id) {
                        reviewed.push((*id, group.revision));
                    }
                }
                let Some(core) = state.read(cx).core().cloned() else {
                    return true;
                };
                let Ok(preview) = core.host_merge_preview(
                    keep.vault_id,
                    keep.record_id,
                    remove.record_id,
                    &reviewed,
                ) else {
                    stale(window, cx);
                    return true;
                };
                let state = state.clone();
                let (keep, remove) = (keep.clone(), remove.clone());
                window.defer(cx, move |window, cx| {
                    confirm(state, keep, remove, preview, window, cx)
                });
                true
            })
    });
}

fn short_id(host: &HostItem) -> String {
    let id = host.record_id.to_string();
    id[id.len() - 8..].to_owned()
}

fn stale(window: &mut Window, cx: &mut App) {
    show_toast(
        tr(
            "Host or group changed. Review the pair again.",
            "Сервер или группа изменились. Сравните записи заново.",
        )
        .to_owned(),
        window,
        cx,
    );
}

fn confirm(
    state: Entity<AppState>,
    keep: HostItem,
    remove: HostItem,
    preview: shellpp_core::service::HostMergePreview,
    window: &mut Window,
    cx: &mut App,
) {
    if !state.read(cx).is_unlocked() {
        return;
    }
    let preview = Rc::new(preview);
    let note = tr(
        "Links move to the first host. Only its settings and secrets remain. The second host will be deleted.",
        "Ссылки перейдут на первый сервер. Останутся только его настройки и секреты. Вторая запись будет удалена.",
    );
    let retained = format!(
        "{} · {} · {}",
        tr("Keep", "Оставить"),
        keep.title(),
        short_id(&keep)
    );
    let discarded = format!(
        "{} · {} · {}",
        tr("Delete", "Удалить"),
        remove.title(),
        short_id(&remove)
    );
    let lost = format!(
        "{} {}",
        tr(
            "Stored secrets on the second host",
            "Сохранённых секретов у второй записи"
        ),
        remove.secrets_set.len()
    );
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let state = state.clone();
        let preview = preview.clone();
        let rows = v_flex()
            .id("duplicate-differences")
            .max_h(metrics::rpx(220.))
            .overflow_y_scroll()
            .on_scroll_wheel(crate::panels::widgets::contain_scroll)
            .gap(metrics::SPACE_2)
            .children(preview.fields().iter().filter(|f| f.differs).map(|field| {
                v_flex()
                    .child(field.path.clone())
                    .child(format!("{}   {}", tr("Keep", "Оставить"), field.left))
                    .child(format!("{}   {}", tr("Delete", "Удалить"), field.right))
            }));
        let body = v_flex()
            .gap(metrics::SPACE_2)
            .child(note)
            .child(retained.clone())
            .child(discarded.clone())
            .child(lost.clone())
            .child(rows);
        dialog
            .title(tr("Merge these hosts?", "Объединить серверы?"))
            .description(body)
            .show_cancel(true)
            .ok_text(tr("Merge and delete second", "Объединить и удалить вторую"))
            .on_ok(move |_, window, cx| {
                let current = state.read(cx);
                let Some(core) = current.core().filter(|_| current.is_unlocked()).cloned() else {
                    return true;
                };
                if current.vault_id() != Some(keep.vault_id)
                    || current.sync_conflicted().contains(&keep.record_id)
                    || current.sync_conflicted().contains(&remove.record_id)
                {
                    stale(window, cx);
                    return true;
                }
                match core.merge_hosts_if_current(&preview) {
                    Ok(()) => {
                        state.update(cx, |state, cx| state.reload_records(cx));
                        show_toast(
                            tr("Hosts merged", "Серверы объединены").to_owned(),
                            window,
                            cx,
                        );
                    }
                    Err(shellpp_core::CoreError::NotFound) => stale(window, cx),
                    Err(_) => show_toast(
                        tr("Could not merge hosts", "Не удалось объединить серверы").to_owned(),
                        window,
                        cx,
                    ),
                }
                true
            })
    });
}
