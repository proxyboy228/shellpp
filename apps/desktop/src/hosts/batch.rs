//! One guarded write per host for all changes approved in the preview.
use super::{
    App, AppState, Entity, HostItem, InputState, Map, Uuid, Value, Window, json, menu::HostField,
};
use crate::state::records_edit::{has_tag, normalize_tag};
use crate::theme::metrics;
use crate::{language::tr, shell::toasts::Toast};
use gpui::SharedString;
use gpui::{
    AppContext as _, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, div,
};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{WindowExt as _, input::Input, v_flex};
use shellpp_core::service::dto::{RecordBase, TagColor};
use shellpp_core::service::dto::{RecordSaveInput, RecordType, RecordView};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

pub(super) fn edit(
    host: &HostItem,
    field: HostField,
    value: &str,
    key: Option<Uuid>,
) -> Option<Map<String, Value>> {
    use HostField::*;
    let mut data = host.data_map();
    match field {
        Favorite | AddTag | RemoveTag => {
            let mut tags = host.tags.clone();
            let tag = normalize_tag(value).ok()?;
            if field == RemoveTag || (field == Favorite && has_tag(&tags, &tag)) {
                tags.retain(|t| t.to_lowercase() != tag.to_lowercase());
            } else if !has_tag(&tags, &tag) {
                tags.push(tag);
            }
            if tags == host.tags {
                return Some(data);
            }
            data.insert("tags".into(), json!(tags));
        }
        Color => {
            let color: TagColor = serde_json::from_value(json!(value.to_lowercase())).ok()?;
            data.insert("color".into(), json!(color));
        }
        User | Port | Key => {
            let ssh = data
                .entry("ssh")
                .or_insert_with(|| json!({}))
                .as_object_mut()?;
            match field {
                Port => {
                    let n = value.parse::<u16>().ok().filter(|n| *n > 0)?;
                    ssh.insert("port".into(), json!(n));
                }
                User if !value.is_empty() && !value.chars().any(char::is_control) => {
                    ssh.insert("username".into(), json!(value));
                }
                Key if !["identity_id", "certificate_key_id", "fido2_key_id"]
                    .iter()
                    .any(|k| ssh.contains_key(*k)) =>
                {
                    ssh.insert("key_id".into(), json!(key?));
                }
                _ => return None,
            }
        }
    }
    Some(data)
}

#[derive(Clone)]
struct Operation {
    field: HostField,
    value: String,
    key: Option<Uuid>,
}

fn label(field: HostField) -> &'static str {
    use HostField::*;
    match field {
        Favorite => tr("Favorite", "Избранное"),
        AddTag => tr("Add tag", "Добавить метку"),
        RemoveTag => tr("Remove tag", "Удалить метку"),
        Color => tr("Color", "Цвет"),
        User => tr("SSH username", "Пользователь SSH"),
        Port => tr("SSH port", "Порт SSH"),
        Key => tr("SSH key label", "Название ключа SSH"),
    }
}

fn prepare(host: &HostItem, ops: &[Operation]) -> Option<Map<String, Value>> {
    let mut next = host.clone();
    for op in ops {
        let data = edit(&next, op.field, &op.value, op.key)?;
        // An add and a remove in the same form compose in order.
        if let Some(tags) = data.get("tags") {
            next.tags = serde_json::from_value(tags.clone()).ok()?;
        }
        next.data = Value::Object(data);
    }
    Some(next.data_map())
}

#[derive(Clone)]
struct Change {
    old: HostItem,
    new: Map<String, Value>,
}

impl Change {
    /// Only members that the form can write are ever shown. In particular
    /// the ssh object itself must never be rendered, even in a debug view.
    fn summary(&self) -> String {
        let new = Value::Object(self.new.clone());
        let mut lines = Vec::new();
        for (field, path) in [
            (tr("Tags", "Метки"), "/tags"),
            (label(HostField::Color), "/color"),
            (label(HostField::User), "/ssh/username"),
            (label(HostField::Port), "/ssh/port"),
            (tr("SSH key", "Ключ SSH"), "/ssh/key_id"),
        ] {
            let before = self.old.data.pointer(path);
            let after = new.pointer(path);
            if before == after {
                continue;
            }
            let display = |value: Option<&Value>| match value {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Number(n)) => n.to_string(),
                Some(Value::Array(tags)) => tags
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", "),
                _ => "—".to_owned(),
            };
            lines.push(format!(
                "{field}   {} → {}",
                display(before),
                display(after)
            ));
        }
        lines.join("\n")
    }

    fn input(&self) -> RecordSaveInput {
        RecordSaveInput {
            vault_id: self.old.vault_id,
            record_id: Some(self.old.record_id),
            record_type: RecordType::Host,
            data: self.new.clone(),
            secrets: Default::default(),
            base: Some(RecordBase {
                revision: self.old.revision,
                data: self.old.data_map(),
            }),
        }
    }
}

#[derive(Default)]
struct Plan {
    changes: Vec<Change>,
    unchanged: usize,
    conflicts: usize,
    invalid: usize,
}

fn plan(state: &AppState, ids: &[Uuid], ops: &[Operation]) -> Plan {
    let mut result = Plan::default();
    let hosts = state.hosts();
    let indexed: HashMap<_, _> = hosts.iter().map(|h| (h.record_id, h)).collect();
    let key = ops.iter().any(|op| op.field == HostField::Key);
    for id in ids {
        let Some(host) = indexed
            .get(id)
            .copied()
            .filter(|_| !state.sync_conflicted().contains(id))
        else {
            result.conflicts += 1;
            continue;
        };
        if key
            && host.path.iter().any(|id| {
                state
                    .group(*id)
                    .is_some_and(|group| group.data.pointer("/ssh/identity_id").is_some())
            })
        {
            result.invalid += 1;
            continue;
        }
        match prepare(host, ops) {
            None => result.invalid += 1,
            Some(new) if new == host.data_map() => result.unchanged += 1,
            Some(new) => result.changes.push(Change {
                old: host.clone(),
                new,
            }),
        }
    }
    result
}

pub(super) fn open(
    state: Entity<AppState>,
    ids: Vec<Uuid>,
    field: Option<HostField>,
    window: &mut Window,
    cx: &mut App,
) {
    use HostField::*;
    if ids.is_empty() {
        return;
    }
    if field == Some(Favorite) {
        let plan = plan(
            state.read(cx),
            &ids,
            &[Operation {
                field: Favorite,
                value: "Favorite".to_owned(),
                key: None,
            }],
        );
        if plan.changes.is_empty() {
            crate::shell::show_toast(
                tr("No editable hosts", "Нет доступных серверов").to_owned(),
                window,
                cx,
            );
        } else if ids.len() == 1 {
            submit(state, plan.changes, Counts::default(), false, window, cx);
        } else {
            preview(state, plan, window, cx);
        }
        return;
    }
    let fields = field.map_or_else(
        || vec![User, Port, AddTag, RemoveTag, Color, Key],
        |f| vec![f],
    );
    let fields = fields
        .into_iter()
        .map(|f| {
            let hint = match f {
                Color => "graphite, jade, amber, coral, plum, moss, ocean, rose",
                Key => tr("Unique key label", "Уникальное название ключа"),
                _ => label(f),
            };
            (
                f,
                cx.new(|cx| InputState::new(window, cx).placeholder(hint)),
            )
        })
        .collect::<Vec<_>>();
    let vault = state.read(cx).vault_id();
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let fields = fields.clone();
        let state = state.clone();
        let ids = ids.clone();
        let body = v_flex()
            .id("batch-properties")
            .max_h(metrics::rpx(320.))
            .overflow_y_scroll()
            .gap(metrics::SPACE_2)
            .child(tr(
                "Blank fields stay unchanged.",
                "Пустые поля останутся без изменений.",
            ))
            .children(
                fields
                    .iter()
                    .map(|(f, input)| v_flex().child(label(*f)).child(Input::new(input))),
            );
        let title = field
            .map(label)
            .unwrap_or_else(|| tr("Edit properties", "Изменить свойства"));
        dialog
            .title(format!("{title} ({})", ids.len()))
            .description(body)
            .show_cancel(true)
            .ok_text(tr("Preview", "Предпросмотр"))
            .on_ok(move |_, window, cx| {
                if !state.read(cx).is_unlocked() || state.read(cx).vault_id() != vault {
                    return true;
                }
                let mut ops = Vec::new();
                for (field, input) in &fields {
                    let value = input.read(cx).value().trim().to_owned();
                    if value.is_empty() {
                        continue;
                    }
                    let key = if *field == Key {
                        let keys = state.read(cx).keys();
                        let mut matches = keys.iter().filter(|k| k.label == value);
                        let first = matches.next().map(|k| k.record_id);
                        first.filter(|_| matches.next().is_none())
                    } else {
                        None
                    };
                    ops.push(Operation {
                        field: *field,
                        value,
                        key,
                    });
                }
                let plan = plan(state.read(cx), &ids, &ops);
                if plan.changes.is_empty() {
                    crate::shell::show_toast(
                        tr(
                            "Nothing to apply. Check values, key labels and conflicts.",
                            "Нет изменений. Проверьте значения, названия ключей и конфликты.",
                        )
                        .to_owned(),
                        window,
                        cx,
                    );
                    return false;
                }
                let state = state.clone();
                window.defer(cx, move |window, cx| preview(state, plan, window, cx));
                true
            })
    });
}

fn preview(state: Entity<AppState>, plan: Plan, window: &mut Window, cx: &mut App) {
    let changes = Rc::new(plan.changes);
    let include = Rc::new(RefCell::new(vec![true; changes.len()]));
    window.open_alert_dialog(cx, move |dialog, _, _| {
        let state = state.clone();
        let changes = changes.clone();
        let include = include.clone();
        let count = include.borrow().iter().filter(|v| **v).count();
        let before = Counts {
            skipped: changes.len() - count + plan.unchanged,
            conflicts: plan.conflicts,
            errors: plan.invalid,
            ..Default::default()
        };
        let list = v_flex()
            .id("batch-preview")
            .max_h(metrics::rpx(300.))
            .overflow_y_scroll()
            .gap(metrics::SPACE_2)
            .child(format!(
                "{} {}   {} {}   {} {}",
                tr("Unchanged", "Без изменений"),
                plan.unchanged,
                tr("Conflict / missing", "Конфликт / удалено"),
                plan.conflicts,
                tr("Incompatible", "Несовместимо"),
                plan.invalid
            ))
            .children(changes.iter().enumerate().map(|(index, change)| {
                let include = include.clone();
                let checked = include.borrow()[index];
                v_flex()
                    .child(
                        Checkbox::new(SharedString::from(format!(
                            "batch-{}",
                            change.old.record_id
                        )))
                        .label(change.old.title().to_owned())
                        .checked(checked)
                        .on_click(move |value: &bool, window, _| {
                            include.borrow_mut()[index] = *value;
                            window.refresh();
                        }),
                    )
                    .child(
                        div()
                            .text_size(metrics::FONT_SIZE_CAPTION)
                            .child(change.summary()),
                    )
            }));
        dialog
            .title(format!(
                "{} ({count}/{})",
                tr("Review changes", "Проверить изменения"),
                changes.len()
            ))
            .description(list)
            .show_cancel(true)
            .ok_text(tr("Apply", "Применить"))
            .on_ok(move |_, window, cx| {
                let selected = changes
                    .iter()
                    .zip(include.borrow().iter())
                    .filter(|(_, yes)| **yes)
                    .map(|(c, _)| c.clone())
                    .collect::<Vec<_>>();
                if selected.is_empty() {
                    return false;
                }
                submit(state.clone(), selected, before, false, window, cx);
                true
            })
    });
}

#[derive(Clone, Copy, Default)]
struct Counts {
    done: usize,
    skipped: usize,
    conflicts: usize,
    errors: usize,
}

impl Counts {
    fn message(self, undo: bool) -> String {
        let done = if undo {
            tr("Reverted", "Отменено")
        } else {
            tr("Updated", "Обновлено")
        };
        let mut parts = vec![format!("{done} {}", self.done)];
        for (title, count) in [
            (tr("Skipped", "Пропущено"), self.skipped),
            (tr("Conflicts", "Конфликты"), self.conflicts),
            (tr("Errors", "Ошибки"), self.errors),
        ] {
            if count != 0 {
                parts.push(format!("{title} {count}"));
            }
        }
        parts.join(" · ")
    }
}

/// Each reviewed host gets a single guarded write. Batch work stays off
/// the render thread and triggers a single records refresh on completion.
fn submit(
    state: Entity<AppState>,
    changes: Vec<Change>,
    mut counts: Counts,
    undo: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(core) = state
        .read(cx)
        .core()
        .filter(|_| state.read(cx).is_unlocked())
        .cloned()
    else {
        return;
    };
    let vault = state.read(cx).vault_id();
    let conflicts = state.read(cx).sync_conflicted().clone();
    let task = cx.background_spawn(async move {
        let mut inverse = Vec::new();
        for change in changes {
            if Some(change.old.vault_id) != vault || conflicts.contains(&change.old.record_id) {
                counts.conflicts += 1;
                continue;
            }
            match core.record_save_if_current(change.input()) {
                Ok((RecordView::Host(saved), true)) => {
                    counts.done += 1;
                    if !undo {
                        inverse.push(Change {
                            old: HostItem::from_view(&saved),
                            new: change.old.data_map(),
                        });
                    }
                }
                Ok(_) => counts.skipped += 1,
                Err(shellpp_core::CoreError::NotFound) => counts.conflicts += 1,
                Err(_) => counts.errors += 1,
            }
        }
        (counts, inverse)
    });
    state.update(cx, |_, cx| {
        cx.spawn_in(window, async move |owner, cx| {
            let (counts, inverse) = task.await;
            let _ = owner.update(cx, |state, cx| state.reload_records(cx));
            let _ = cx.update(|window, cx| {
                let Some(state) = owner.upgrade() else { return };
                if !state.read(cx).is_unlocked() || state.read(cx).vault_id() != vault {
                    return;
                }
                let mut toast = Toast::new(counts.message(undo));
                if !inverse.is_empty() {
                    toast = toast.action_with_id(
                        "batch-undo",
                        tr("Undo", "Отменить"),
                        move |window, cx| {
                            submit(
                                state.clone(),
                                inverse.clone(),
                                Counts::default(),
                                true,
                                window,
                                cx,
                            );
                        },
                    );
                }
                crate::shell::show_toast(toast, window, cx);
            });
        })
        .detach()
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use shellpp_core::service::dto::HostView;

    #[test]
    fn multiple_properties_are_atomic_per_host_and_keep_unrelated_members() {
        let host = HostItem::from_view(&HostView {
            vault_id: Uuid::nil(),
            record_id: Uuid::now_v7(),
            revision: 1,
            created_at: String::new(),
            modified_at: String::new(),
            data: json!({"address":"host.example.org","tags":["old"],"notes":"untouched"}),
            secrets_set: vec!["ssh.password".to_owned()],
            inherited: Default::default(),
            path: Vec::new(),
        });
        let operation = |field, value: &str| Operation {
            field,
            value: value.to_owned(),
            key: None,
        };
        let mut ops = vec![
            operation(HostField::User, "alice"),
            operation(HostField::Port, "2200"),
            operation(HostField::AddTag, "new"),
            operation(HostField::RemoveTag, "old"),
        ];
        let result = prepare(&host, &ops).unwrap();
        assert_eq!(result["ssh"]["username"], "alice");
        assert_eq!(result["ssh"]["port"], 2200);
        assert_eq!(result["tags"], json!(["new"]));
        assert_eq!(result["notes"], "untouched");
        let preview = Change {
            old: host.clone(),
            new: result,
        }
        .summary();
        assert!(!preview.contains("untouched"));
        assert!(preview.contains("old → new"));
        ops.push(operation(HostField::Color, "unknown"));
        assert!(prepare(&host, &ops).is_none());
    }
}
