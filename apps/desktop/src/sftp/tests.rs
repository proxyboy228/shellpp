//! The SFTP tab in GPUI tests (stage 4): the panels on temporary local
//! folders (sorting, the filter, hidden files, "..", back and forward, the
//! selection), New Folder, Rename and Delete, copying from one panel into
//! the other through the transfer queue with a name conflict, the empty
//! panel's host selection, and the pure helpers. A remote panel is the
//! session layer's SFTP session; `tests/sessions.rs` covers it against
//! OpenSSH.

use std::path::Path;

use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, TestAppContext, WindowBounds, WindowOptions,
    px, size,
};
use gpui_kit::test::TestWindowExt as _;
use serde_json::{Map, Value, json};

use super::listing::Column;
use super::menu::parse_octal;
use super::panel::{FilePanel, Side, date_text, valid_name};
use super::queue::Transfers;
use super::screen::SftpScreen;
use crate::state::AppState;
use crate::state::selection::SelectMode;
use crate::testing::TestProfile;

struct Ui {
    state: Entity<AppState>,
    screen: Entity<SftpScreen>,
    handle: AnyWindowHandle,
    password: secrecy::SecretString,
}

impl Ui {
    fn open(cx: &mut TestAppContext, hosts: &[Value]) -> Self {
        Self::open_with_conflict_policy(cx, hosts, None)
    }

    fn open_with_conflict_policy(
        cx: &mut TestAppContext,
        hosts: &[Value],
        policy: Option<&str>,
    ) -> Self {
        cx.update(crate::testing::init_ui);
        // Local listings and copies run on real threads.
        cx.executor().allow_parking();
        let profile = TestProfile::new();
        let password = profile.password().clone();
        let state = cx.new(|cx| AppState::new(profile.into_unlocked(), cx));
        state.update(cx, |state, cx| {
            if let Some(policy) = policy {
                state
                    .core()
                    .unwrap()
                    .settings_set(shellpp_core::service::dto::SettingsSetInput {
                        values: [("sftp.name_conflict".to_owned(), json!(policy))]
                            .into_iter()
                            .collect(),
                        reset: Vec::new(),
                    })
                    .unwrap();
            }
            for host in hosts {
                let data: Map<String, Value> = host.as_object().cloned().unwrap();
                state.save_host(None, data, cx).unwrap();
            }
        });
        cx.run_until_parked();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                Default::default(),
                size(px(1280.), px(800.)),
            ))),
            ..Default::default()
        };
        let mut screen = None;
        let (handle, _) = cx
            .update(|cx| {
                gpui_kit::open_window(options, cx, |window, cx| {
                    let made = cx.new(|cx| SftpScreen::new(state.clone(), window, cx));
                    screen = Some(made.clone());
                    made
                })
            })
            .unwrap();
        let ui = Self {
            state,
            screen: screen.unwrap(),
            handle,
            password,
        };
        ui.settle(cx);
        ui
    }

    fn settle(&self, cx: &mut TestAppContext) {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(self.handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
            // Local listings and copies finish on real threads.
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        cx.run_until_parked();
    }

    fn panel(&self, cx: &mut TestAppContext, side: Side) -> Entity<FilePanel> {
        self.screen
            .read_with(cx, |screen, _| screen.panel(side).clone())
    }

    fn transfers(&self, cx: &mut TestAppContext) -> Entity<Transfers> {
        self.screen
            .read_with(cx, |screen, _| screen.transfers().clone())
    }

    fn names(&self, cx: &mut TestAppContext, side: Side) -> Vec<String> {
        let panel = self.panel(cx, side);
        panel.read_with(cx, |panel, _| {
            panel.rows().iter().map(|row| row.name.clone()).collect()
        })
    }

    fn update_panel<R>(
        &self,
        cx: &mut TestAppContext,
        side: Side,
        f: impl FnOnce(&mut FilePanel, &mut gpui::Window, &mut gpui::Context<FilePanel>) -> R,
    ) -> R {
        let panel = self.panel(cx, side);
        let result = cx
            .update_window(self.handle, |_, window, cx| {
                panel.update(cx, |panel, cx| f(panel, window, cx))
            })
            .unwrap();
        self.settle(cx);
        result
    }

    fn open_local(&self, cx: &mut TestAppContext, side: Side, dir: &Path) {
        let dir = dir.to_path_buf();
        self.update_panel(cx, side, |panel, _, cx| panel.open_local(dir, cx));
        // The listing ends on a background thread.
        for _ in 0..50 {
            let panel = self.panel(cx, side);
            if panel.read_with(cx, |panel, _| *panel.load() == super::panel::Load::Idle) {
                break;
            }
            self.settle(cx);
        }
    }

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        let id = gpui::SharedString::from(id.to_owned());
        cx.update_window(self.handle, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
        self.settle(cx);
    }

    fn visible(&self, cx: &mut TestAppContext, id: &str) -> bool {
        let id = gpui::SharedString::from(id.to_owned());
        cx.update_window(self.handle, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some_and(|found| found.visible())
        })
        .unwrap()
    }

    /// Waits until `condition` holds (real threads copy).
    fn until(
        &self,
        cx: &mut TestAppContext,
        what: &str,
        mut condition: impl FnMut(&mut TestAppContext) -> bool,
    ) {
        for _ in 0..200 {
            if condition(cx) {
                return;
            }
            self.settle(cx);
        }
        panic!("timed out waiting for {what}");
    }
}

fn folder() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("b.txt"), b"0123456789").unwrap();
    std::fs::write(root.join("a10.log"), b"x").unwrap();
    std::fs::write(root.join("a2.log"), b"xyz").unwrap();
    std::fs::write(root.join(".hidden"), b"").unwrap();
    std::fs::create_dir(root.join("docs")).unwrap();
    std::fs::write(root.join("docs").join("inside.md"), b"# doc").unwrap();
    // On Windows a dot-file is not hidden: mark it so with the attribute.
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("attrib")
            .arg("+h")
            .arg(root.join(".hidden"))
            .status();
    }
    dir
}

#[gpui_kit::test]
fn the_tab_starts_with_local_files_and_an_empty_panel(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, &[json!({"address": "web.example.com", "label": "web"})]);
    let left = ui.panel(cx, Side::Left);
    assert!(left.read_with(cx, |panel, _| panel.is_local()));
    assert!(ui.visible(cx, "sftp-right-empty"));
    assert!(ui.visible(cx, "sftp-right-choose-host"));
    assert!(
        !ui.visible(cx, "sftp-queue"),
        "the queue appears with a transfer"
    );

    // The host selection lists the saved hosts and searches them.
    ui.click(cx, "sftp-right-choose-host");
    assert!(ui.visible(cx, "sftp-right-picker"));
    let right = ui.panel(cx, Side::Right);
    let hosts = cx.update(|cx| right.read(cx).picker_hosts(cx));
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].1.as_ref(), "web");
    ui.click(cx, "sftp-right-picker-cancel");
    assert!(ui.visible(cx, "sftp-right-choose-host"));
    let _ = &ui.state;
}

#[gpui_kit::test]
fn host_picker_follows_keyboard_selection_beyond_the_viewport(cx: &mut TestAppContext) {
    let hosts = (0..16)
        .map(|n| json!({"address": format!("host-{n}.example.com")}))
        .collect::<Vec<_>>();
    let ui = Ui::open(cx, &hosts);
    ui.click(cx, "sftp-right-choose-host");
    let entries = ui
        .panel(cx, Side::Right)
        .read_with(cx, |panel, cx| panel.picker_hosts(cx));
    let row = |index: usize| format!("sftp-right-pick-{}", entries[index].0.record_id);
    let press = |key: &str, cx: &mut TestAppContext| {
        cx.update_window(ui.handle, |_, window, cx| {
            window.render_frame(cx);
            window.press(key, cx);
        })
        .unwrap();
        ui.settle(cx);
    };
    assert!(ui.visible(cx, &row(0)));
    assert!(!ui.visible(cx, &row(15)));
    for _ in 0..4 {
        press("pagedown", cx);
    }
    assert!(ui.visible(cx, &row(15)));
    for _ in 0..4 {
        press("pageup", cx);
    }
    assert!(ui.visible(cx, &row(0)));
    press("escape", cx);
    assert!(ui.visible(cx, "sftp-right-choose-host"));
}

#[gpui_kit::test]
fn folder_tabs_keep_separate_history_and_reset_when_source_changes(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, &[]);
    let dir = folder();
    ui.open_local(cx, Side::Left, dir.path());
    ui.update_panel(cx, Side::Left, |panel, window, cx| {
        panel.new_folder_tab(Some("docs"), window, cx)
    });
    ui.until(cx, "second folder", |cx| {
        ui.names(cx, Side::Left) == ["inside.md"]
    });
    ui.click(cx, "sftp-left-folder-tab-0");
    ui.until(cx, "first folder", |cx| ui.names(cx, Side::Left).len() == 4);
    ui.click(cx, "sftp-left-folder-tab-1");
    ui.until(cx, "second folder again", |cx| {
        ui.names(cx, Side::Left) == ["inside.md"]
    });
    ui.update_panel(cx, Side::Left, |panel, _, cx| panel.up(cx));
    ui.click(cx, "sftp-left-folder-tab-0");
    ui.click(cx, "sftp-left-folder-tab-1");
    ui.click(cx, "sftp-left-back");
    ui.until(cx, "history restored", |cx| {
        ui.names(cx, Side::Left) == ["inside.md"]
    });
    ui.click(cx, "sftp-left-close-folder-tab");
    ui.until(cx, "first folder after close", |cx| {
        ui.names(cx, Side::Left).len() == 4
    });
    assert!(!ui.visible(cx, "sftp-left-folder-tabs"));
    ui.update_panel(cx, Side::Left, |panel, window, cx| {
        panel.new_folder_tab(None, window, cx)
    });
    ui.open_local(cx, Side::Left, dir.path());
    assert!(!ui.visible(cx, "sftp-left-folder-tabs"));
}

#[gpui_kit::test]
fn duplicate_uses_a_free_sibling_and_keeps_source_and_prior_copy(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, &[]);
    let dir = folder();
    std::fs::write(dir.path().join("b (2).txt"), b"keep").unwrap();
    ui.open_local(cx, Side::Left, dir.path());
    ui.update_panel(cx, Side::Left, |panel, _, cx| {
        let entry = panel
            .rows()
            .iter()
            .find(|row| row.name == "b.txt")
            .unwrap()
            .clone();
        cx.emit(super::panel::PanelEvent::Duplicate {
            generation: panel.generation(),
            entry,
        });
    });
    ui.until(cx, "duplicate created", |_| {
        dir.path().join("b (3).txt").is_file()
    });
    assert_eq!(
        std::fs::read(dir.path().join("b (3).txt")).unwrap(),
        b"0123456789"
    );
    assert_eq!(
        std::fs::read(dir.path().join("b.txt")).unwrap(),
        b"0123456789"
    );
    assert_eq!(
        std::fs::read(dir.path().join("b (2).txt")).unwrap(),
        b"keep"
    );
    assert!(!ui.visible(cx, "sftp-conflict"));
}

#[gpui_kit::test]
fn comparing_panels_only_selects_entries_and_invalidates_on_refresh(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, &[]);
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    std::fs::write(left.path().join("left"), b"mine").unwrap();
    std::fs::write(right.path().join("right"), b"yours").unwrap();
    std::fs::write(left.path().join("both"), b"x").unwrap();
    std::fs::write(right.path().join("both"), b"xx").unwrap();
    ui.open_local(cx, Side::Left, left.path());
    ui.open_local(cx, Side::Right, right.path());
    let compare = |cx: &mut TestAppContext| {
        ui.click(cx, "sftp-left-row-both");
        cx.update_window(ui.handle, |_, w, cx| w.press("shift-f3", cx))
            .unwrap();
        ui.settle(cx);
        assert!(ui.visible(cx, "sftp-compare-left"));
    };
    compare(cx);
    ui.click(cx, "sftp-compare-left");
    ui.panel(cx, Side::Left).read_with(cx, |p, _| {
        assert!(p.is_selected("left"));
        assert!(!p.is_selected("both"));
    });
    assert!(!right.path().join("left").exists());
    compare(cx);
    ui.click(cx, "sftp-compare-different");
    for side in [Side::Left, Side::Right] {
        ui.panel(cx, side).read_with(cx, |p, _| {
            assert!(p.is_selected("both"));
            assert_eq!(p.selection().len(), 1);
        });
    }
    assert_eq!(std::fs::read(right.path().join("both")).unwrap(), b"xx");
    compare(cx);
    ui.click(cx, "sftp-compare-copy");
    assert!(ui.visible(cx, "sftp-compare-enqueue"));
    ui.update_panel(cx, Side::Right, |p, _, cx| p.refresh(cx));
    ui.until(cx, "comparison invalidated", |cx| {
        !ui.visible(cx, "sftp-compare-enqueue")
    });
    assert!(ui.transfers(cx).read_with(cx, |q, _| q.is_empty()));
}

#[gpui_kit::test]
fn comparison_copy_needs_confirmation_and_never_replaces_files(cx: &mut TestAppContext) {
    use shellpp_ssh::transfer_queue::State;
    let ui = Ui::open_with_conflict_policy(cx, &[], Some("replace"));
    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    std::fs::write(left.path().join("upload"), b"upload").unwrap();
    std::fs::write(right.path().join("download"), b"download").unwrap();
    std::fs::write(left.path().join("both"), b"left").unwrap();
    std::fs::write(right.path().join("both"), b"right").unwrap();
    std::fs::create_dir(right.path().join("folder")).unwrap();
    ui.open_local(cx, Side::Left, left.path());
    ui.open_local(cx, Side::Right, right.path());
    let queue = ui.transfers(cx);
    let compare = |cx: &mut TestAppContext| {
        ui.click(cx, "sftp-left-row-both");
        cx.update_window(ui.handle, |_, w, cx| w.press("shift-f3", cx))
            .unwrap();
        ui.settle(cx);
        ui.click(cx, "sftp-compare-copy");
        assert!(ui.visible(cx, "sftp-compare-confirm"));
    };
    compare(cx);
    ui.click(cx, "sftp-compare-back");
    ui.click(cx, "sftp-compare-copy");
    ui.click(cx, "sftp-compare-to-left");
    assert!(queue.read_with(cx, |q, _| q.is_empty()));
    ui.click(cx, "sftp-compare-enqueue");
    ui.until(cx, "one file copied right to left", |cx| {
        ui.names(cx, Side::Left).contains(&"download".to_owned())
    });
    assert_eq!(
        std::fs::read(left.path().join("download")).unwrap(),
        b"download"
    );
    assert_eq!(std::fs::read(left.path().join("both")).unwrap(), b"left");
    assert!(!left.path().join("folder").exists());
    assert!(!right.path().join("upload").exists());
    assert_eq!(queue.read_with(cx, |q, _| q.transfers().len()), 1);

    compare(cx);
    // A third party creates the destination between comparison and copy.
    let late = right.path().join("upload");
    std::fs::write(&late, b"keep").unwrap();
    ui.click(cx, "sftp-compare-enqueue");
    let failed = |cx: &mut TestAppContext| {
        queue.read_with(cx, |q, _| {
            q.transfers().len() == 2 && matches!(q.transfers()[1].state, State::Failed(_))
        })
    };
    ui.until(cx, "late conflict", failed);
    assert_eq!(std::fs::read(&late).unwrap(), b"keep");
    cx.update_window(ui.handle, |_, w, cx| {
        queue.update(cx, |q, cx| q.resume(q.transfers()[1].id, w, cx))
    })
    .unwrap();
    ui.until(cx, "retry still refuses to replace", failed);
    assert_eq!(std::fs::read(&late).unwrap(), b"keep");
    assert_eq!(std::fs::read(right.path().join("both")).unwrap(), b"right");
    assert!(!ui.visible(cx, "sftp-conflict"));
}

#[gpui_kit::test]
fn preview_image_uses_an_internal_dialog_and_rejects_bad_data(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, &[]);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("logo.PNG"),
        include_bytes!("../../assets/icons/32x32.png"),
    )
    .unwrap();
    std::fs::write(dir.path().join("broken.jpg"), b"not an image").unwrap();
    ui.open_local(cx, Side::Left, dir.path());
    for (name, id) in [
        ("logo.PNG", "sftp-preview-picture"),
        ("broken.jpg", "sftp-preview-error"),
    ] {
        ui.click(cx, &format!("sftp-left-row-{name}"));
        cx.update_window(ui.handle, |_, w, cx| w.press("f3", cx))
            .unwrap();
        ui.until(cx, "preview result", |cx| ui.visible(cx, id));
        cx.update_window(ui.handle, |_, w, cx| w.press("escape", cx))
            .unwrap();
        ui.until(cx, "preview closed", |cx| !ui.visible(cx, "sftp-preview"));
    }
}

#[gpui_kit::test]
fn recursive_search_reveals_a_file_without_launching_it(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, &[]);
    let dir = folder();
    ui.open_local(cx, Side::Left, dir.path());
    ui.click(cx, "sftp-left-find-files");
    assert!(ui.visible(cx, "sftp-search"));
    ui.click(cx, "sftp-search-start");
    let result = format!(
        "sftp-search-result-{}",
        dir.path().join("docs").join("inside.md").display()
    );
    ui.until(cx, "nested file in search results", |cx| {
        ui.visible(cx, &result)
    });
    ui.click(cx, &result);
    ui.until(cx, "result selected in its parent folder", |cx| {
        ui.panel(cx, Side::Left).read_with(cx, |panel, _| {
            panel.is_selected("inside.md") && panel.path().ends_with("docs")
        })
    });
    assert!(!ui.visible(cx, "sftp-search"));
}

#[gpui_kit::test]
fn hidden_only_folder_offers_to_reveal_its_files(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, &[]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(".hidden");
    std::fs::write(&path, "data").unwrap();
    #[cfg(windows)]
    assert!(
        std::process::Command::new("attrib")
            .arg("+h")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    ui.open_local(cx, Side::Left, dir.path());
    assert!(ui.names(cx, Side::Left).is_empty());
    assert!(ui.visible(cx, "sftp-left-reveal-hidden"));
    ui.click(cx, "sftp-left-reveal-hidden");
    assert_eq!(ui.names(cx, Side::Left), [".hidden"]);
    assert!(!ui.visible(cx, "sftp-left-note"));
}

#[gpui_kit::test]
fn a_local_panel_sorts_filters_and_navigates(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, &[]);
    let dir = folder();
    ui.open_local(cx, Side::Left, dir.path());
    // Folders first, natural order, hidden files left out.
    assert_eq!(
        ui.names(cx, Side::Left),
        ["docs", "a2.log", "a10.log", "b.txt"]
    );
    assert!(ui.visible(cx, "sftp-left-parent"), "the .. row");

    ui.update_panel(cx, Side::Left, |panel, _, cx| {
        panel.set_show_hidden(true, cx)
    });
    assert!(ui.names(cx, Side::Left).contains(&".hidden".to_owned()));
    ui.update_panel(cx, Side::Left, |panel, _, cx| {
        panel.set_show_hidden(false, cx)
    });

    // Size, descending after a second click; folders stay first.
    ui.click(cx, "sftp-left-column-size");
    assert_eq!(
        ui.names(cx, Side::Left),
        ["docs", "a10.log", "a2.log", "b.txt"]
    );
    ui.click(cx, "sftp-left-column-size");
    assert_eq!(
        ui.names(cx, Side::Left),
        ["docs", "b.txt", "a2.log", "a10.log"]
    );
    ui.update_panel(cx, Side::Left, |panel, _, cx| {
        panel.set_sort(Column::Name, cx)
    });

    // A double click on a folder opens it; Back returns.
    let docs = ui.panel(cx, Side::Left).read_with(cx, |panel, _| {
        panel
            .rows()
            .iter()
            .find(|row| row.name == "docs")
            .cloned()
            .unwrap()
    });
    ui.update_panel(cx, Side::Left, |panel, _, cx| panel.open_entry(&docs, cx));
    ui.until(cx, "docs listed", |cx| {
        ui.names(cx, Side::Left) == ["inside.md"]
    });
    let path = ui
        .panel(cx, Side::Left)
        .read_with(cx, |panel, _| panel.path().to_owned());
    assert!(path.ends_with("docs"), "{path}");
    ui.click(cx, "sftp-left-bookmark");
    ui.click(cx, "sftp-left-back");
    ui.until(cx, "back", |cx| ui.names(cx, Side::Left).len() == 4);
    ui.click(cx, "sftp-left-forward");
    ui.until(cx, "forward", |cx| {
        ui.names(cx, Side::Left) == ["inside.md"]
    });
    ui.update_panel(cx, Side::Left, |panel, _, cx| panel.up(cx));
    ui.until(cx, "up", |cx| ui.names(cx, Side::Left).len() == 4);
    ui.click(cx, "sftp-left-bookmark");
    ui.until(cx, "bookmark", |cx| {
        ui.names(cx, Side::Left) == ["inside.md"]
    });
    ui.click(cx, "sftp-left-bookmark");
    ui.click(cx, "sftp-left-back");
    ui.until(cx, "back after bookmark", |cx| {
        ui.names(cx, Side::Left).len() == 4
    });
}

#[gpui_kit::test]
fn the_selection_follows_ctrl_and_shift(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, &[]);
    let dir = folder();
    ui.open_local(cx, Side::Left, dir.path());
    let selected = |ui: &Ui, cx: &mut TestAppContext| -> Vec<String> {
        ui.panel(cx, Side::Left).read_with(cx, |panel, _| {
            panel
                .selection()
                .into_iter()
                .map(|entry| entry.name)
                .collect()
        })
    };
    // A plain click on a row selects it.
    ui.click(cx, "sftp-left-row-a2.log");
    assert_eq!(selected(&ui, cx), ["a2.log"]);
    ui.update_panel(cx, Side::Left, |panel, _, cx| {
        panel.click("b.txt", SelectMode::Range, cx)
    });
    assert_eq!(selected(&ui, cx), ["a2.log", "a10.log", "b.txt"]);
    ui.update_panel(cx, Side::Left, |panel, _, cx| {
        panel.click("a10.log", SelectMode::Toggle, cx)
    });
    assert_eq!(selected(&ui, cx), ["a2.log", "b.txt"]);
    ui.update_panel(cx, Side::Left, |panel, _, cx| panel.select_all(cx));
    assert_eq!(selected(&ui, cx).len(), 4);
}

/// Plan of run 4, item 7.4: the file list works from the keyboard; the
/// arrows move the selection (Shift extends it), Enter opens a folder,
/// Backspace goes up, Ctrl+A selects all.
#[gpui_kit::test]
fn the_file_list_works_from_the_keyboard(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, &[]);
    let dir = folder();
    ui.open_local(cx, Side::Left, dir.path());
    let selected = |ui: &Ui, cx: &mut TestAppContext| -> Vec<String> {
        ui.panel(cx, Side::Left).read_with(cx, |panel, _| {
            panel
                .selection()
                .into_iter()
                .map(|entry| entry.name)
                .collect()
        })
    };
    let press = |ui: &Ui, key: &str, cx: &mut TestAppContext| {
        cx.update_window(ui.handle, |_, window, cx| {
            window.render_frame(cx);
            window.press(key, cx);
        })
        .unwrap();
        ui.settle(cx);
    };
    // A click focuses the list.
    ui.click(cx, "sftp-left-row-a2.log");
    press(&ui, "down", cx);
    assert_eq!(selected(&ui, cx), ["a10.log"]);
    press(&ui, "shift-down", cx);
    assert_eq!(selected(&ui, cx), ["a10.log", "b.txt"]);
    press(&ui, "down", cx);
    assert_eq!(selected(&ui, cx), ["b.txt"], "the last row stays");
    press(&ui, "secondary-a", cx);
    assert_eq!(selected(&ui, cx).len(), 4);
    for _ in 0..3 {
        press(&ui, "up", cx);
    }
    assert_eq!(selected(&ui, cx), ["docs"]);
    press(&ui, "enter", cx);
    ui.until(cx, "docs listed", |cx| {
        ui.names(cx, Side::Left) == ["inside.md"]
    });
    press(&ui, "backspace", cx);
    ui.until(cx, "up", |cx| ui.names(cx, Side::Left).len() == 4);
}

#[gpui_kit::test]
fn places_persist_locally_and_history_requires_opt_in(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, &[]);
    let dir = folder();
    let root = dir.path().to_string_lossy().to_string();
    let docs = dir.path().join("docs").to_string_lossy().to_string();
    ui.open_local(cx, Side::Left, dir.path());
    ui.update_panel(cx, Side::Left, |p, w, cx| {
        let places = p.places(cx);
        assert!(places.recent.is_empty() && !places.remember && !places.restore);
        p.toggle_pin(&root, Some("Project"), w, cx);
        p.toggle_pin(&docs, Some("Docs"), w, cx);
        p.set_sort(Column::Size, cx);
        p.history_setting(true, true, false, w, cx);
        p.go(&docs, cx);
    });
    ui.until(cx, "first recent folder", |cx| {
        ui.names(cx, Side::Left) == ["inside.md"]
    });
    ui.open_local(cx, Side::Right, dir.path());
    ui.update_panel(cx, Side::Right, |p, w, cx| {
        let places = p.places(cx);
        assert_eq!(places.pins, [docs.clone(), root.clone()]);
        assert_eq!(places.labels[&docs], "Docs");
        assert!(places.recent.contains(&docs));
        assert_eq!(p.sort().column, Column::Size);
        assert!(places.restore);
        p.history_setting(false, false, false, w, cx);
        p.toggle_pin(&root, None, w, cx);
    });
    ui.update_panel(cx, Side::Left, |p, _, cx| {
        let places = p.places(cx);
        assert!(!places.remember && !places.restore && places.recent.is_empty());
        assert_eq!(places.pins, [docs]);
    });
}

#[gpui_kit::test]
fn linked_navigation_tracks_matching_folders_and_stops_on_manual_paths(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, &[]);
    let a = folder();
    let b = folder();
    ui.open_local(cx, Side::Left, a.path());
    ui.open_local(cx, Side::Right, b.path());
    ui.update_panel(cx, Side::Left, |_, _, cx| {
        cx.emit(super::panel::PanelEvent::Link(true))
    });
    ui.update_panel(cx, Side::Left, |p, _, cx| {
        assert!(p.linked);
        let docs = p.rows().iter().find(|e| e.name == "docs").unwrap().clone();
        p.open_entry(&docs, cx);
    });
    ui.until(cx, "linked descent", |cx| {
        ui.names(cx, Side::Right) == ["inside.md"]
    });
    ui.update_panel(cx, Side::Right, |p, _, cx| p.up(cx));
    ui.until(cx, "linked up", |cx| {
        ui.names(cx, Side::Left).contains(&"docs".to_owned())
    });
    ui.update_panel(cx, Side::Left, |p, _, cx| {
        p.go(&a.path().join("docs").to_string_lossy(), cx)
    });
    ui.update_panel(cx, Side::Right, |p, _, _| {
        assert!(!p.linked);
        assert_eq!(Path::new(p.path()), b.path());
    });
}

#[gpui_kit::test]
fn area_selection_and_batch_preview_rename_only_selected_files(cx: &mut TestAppContext) {
    use gpui::{
        InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    };
    let ui = Ui::open(cx, &[]);
    let dir = folder();
    ui.open_local(cx, Side::Left, dir.path());
    ui.update_panel(cx, Side::Left, |p, w, cx| p.select_area(w, cx));
    assert!(ui.visible(cx, "sftp-left-area"));
    cx.update_window(ui.handle, |_, window, cx| {
        window.render_frame(cx);
        let mut start = window.find("sftp-left-row-a2.log").bounds().center();
        let mut end = window.find("sftp-left-row-a10.log").bounds().center();
        start.x -= px(50.);
        end.x += px(50.);
        let modifiers = Modifiers::default();
        window.dispatch_event(
            MouseMoveEvent {
                position: start,
                pressed_button: None,
                modifiers,
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position: start,
                modifiers,
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
        window.dispatch_event(
            MouseMoveEvent {
                position: end,
                pressed_button: Some(MouseButton::Left),
                modifiers,
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            MouseUpEvent {
                button: MouseButton::Left,
                position: end,
                modifiers,
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    })
    .unwrap();
    ui.settle(cx);
    let panel = ui.panel(cx, Side::Left);
    panel.read_with(cx, |p, _| {
        assert!(!p.selecting);
        assert!(p.is_selected("a2.log") && p.is_selected("a10.log"));
        assert_eq!(p.selection().len(), 2);
    });
    cx.update_window(ui.handle, |_, w, cx| FilePanel::batch_dialog(&panel, w, cx))
        .unwrap();
    ui.settle(cx);
    assert!(ui.visible(cx, "sftp-batch-preview"));
    assert!(dir.path().join("a2.log").exists());
    ui.click(cx, "sftp-batch-submit");
    ui.until(cx, "batch rename", |cx| {
        ui.names(cx, Side::Left).contains(&"2-a10.log".to_owned())
    });
    assert_eq!(std::fs::read(dir.path().join("1-a2.log")).unwrap(), b"xyz");
    assert_eq!(std::fs::read(dir.path().join("2-a10.log")).unwrap(), b"x");
    assert!(dir.path().join("b.txt").exists());
}

#[gpui_kit::test]
fn new_folder_rename_and_delete_in_a_local_panel(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, &[]);
    let dir = folder();
    ui.open_local(cx, Side::Left, dir.path());
    ui.update_panel(cx, Side::Left, |panel, window, cx| {
        panel.new_file("empty.txt", window, cx);
        panel.new_file("b.txt", window, cx);
        panel.new_folder("made", window, cx)
    });
    ui.until(cx, "the new folder", |cx| {
        ui.names(cx, Side::Left).contains(&"made".to_owned())
    });
    assert!(dir.path().join("made").is_dir());
    ui.until(cx, "new file", |cx| {
        ui.names(cx, Side::Left).contains(&"empty.txt".to_owned())
    });
    assert_eq!(
        std::fs::metadata(dir.path().join("empty.txt"))
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        std::fs::read(dir.path().join("b.txt")).unwrap(),
        b"0123456789"
    );
    // A name with a separator is refused before anything happens.
    ui.update_panel(cx, Side::Left, |panel, window, cx| {
        panel.new_folder("a/b", window, cx)
    });
    assert!(!dir.path().join("a").exists());

    ui.update_panel(cx, Side::Left, |panel, window, cx| {
        panel.rename("b.txt", "c.txt", window, cx)
    });
    ui.until(cx, "the rename", |cx| {
        ui.names(cx, Side::Left).contains(&"c.txt".to_owned())
    });
    assert!(dir.path().join("c.txt").is_file() && !dir.path().join("b.txt").exists());

    let doomed = ui.panel(cx, Side::Left).read_with(cx, |panel, _| {
        panel
            .rows()
            .iter()
            .filter(|row| row.name == "docs" || row.name == "c.txt")
            .cloned()
            .collect::<Vec<_>>()
    });
    ui.update_panel(cx, Side::Left, |panel, window, cx| {
        panel.delete(doomed, window, cx)
    });
    ui.until(cx, "the delete", |cx| {
        let names = ui.names(cx, Side::Left);
        !names.contains(&"docs".to_owned()) && !names.contains(&"c.txt".to_owned())
    });
    assert!(!dir.path().join("docs").exists());
}

/// Run 8, C5 (security.md 8): a name conflict of a transfer that runs while
/// the app is locked asks only after the unlock; nothing opens over the
/// lock screen.
#[gpui_kit::test]
fn a_name_conflict_waits_while_the_app_is_locked(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, &[]);
    let source = folder();
    let target = tempfile::tempdir().unwrap();
    std::fs::write(target.path().join("b.txt"), b"older").unwrap();
    ui.open_local(cx, Side::Left, source.path());
    ui.open_local(cx, Side::Right, target.path());
    let entries: Vec<_> = ui.panel(cx, Side::Left).read_with(cx, |panel, _| {
        panel
            .rows()
            .iter()
            .filter(|row| row.name == "b.txt")
            .cloned()
            .collect()
    });
    ui.state.update(cx, |state, cx| state.lock(cx)).unwrap();
    ui.settle(cx);
    cx.update_window(ui.handle, |_, window, cx| {
        ui.screen.update(cx, |screen, cx| {
            screen.copy(Side::Left, entries, window, cx)
        })
    })
    .unwrap();
    let transfers = ui.transfers(cx);
    ui.until(cx, "the conflict", |cx| {
        transfers.read_with(cx, |transfers, _| {
            transfers
                .transfers()
                .iter()
                .any(|transfer| transfer.state == shellpp_ssh::transfer_queue::State::Conflict)
        })
    });
    ui.settle(cx);
    assert!(!ui.visible(cx, "sftp-conflict"), "a dialog over the lock");

    let password = ui.password.clone();
    ui.state
        .update(cx, |state, cx| state.unlock(password, cx))
        .detach();
    ui.until(cx, "the conflict dialog after the unlock", |cx| {
        ui.visible(cx, "sftp-conflict")
    });
    ui.click(cx, "sftp-conflict-rename");
    ui.until(cx, "the copy under a new name", |_| {
        target.path().join("b (2).txt").is_file()
    });
}

#[gpui_kit::test]
fn copying_between_panels_goes_through_the_queue(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, &[]);
    let source = folder();
    let target = tempfile::tempdir().unwrap();
    ui.open_local(cx, Side::Left, source.path());
    ui.open_local(cx, Side::Right, target.path());
    let entries = ui.panel(cx, Side::Left).read_with(cx, |panel, _| {
        panel
            .rows()
            .iter()
            .filter(|row| row.name == "docs" || row.name == "b.txt")
            .cloned()
            .collect::<Vec<_>>()
    });
    cx.update_window(ui.handle, |_, window, cx| {
        ui.screen.update(cx, |screen, cx| {
            screen.copy(Side::Left, entries.clone(), window, cx)
        })
    })
    .unwrap();
    ui.until(cx, "the copy", |_| {
        target.path().join("b.txt").is_file()
            && target.path().join("docs").join("inside.md").is_file()
    });
    assert_eq!(
        std::fs::read(target.path().join("b.txt")).unwrap(),
        b"0123456789"
    );
    assert!(ui.visible(cx, "sftp-queue"));
    ui.until(cx, "the target listed again", |cx| {
        ui.names(cx, Side::Right) == ["docs", "b.txt"]
    });

    // The same file again: the name conflict is asked; Keep both.
    let again: Vec<_> = entries
        .into_iter()
        .filter(|row| row.name == "b.txt")
        .collect();
    cx.update_window(ui.handle, |_, window, cx| {
        ui.screen
            .update(cx, |screen, cx| screen.copy(Side::Left, again, window, cx))
    })
    .unwrap();
    ui.until(cx, "the conflict dialog", |cx| {
        ui.visible(cx, "sftp-conflict")
    });
    ui.click(cx, "sftp-conflict-rename");
    ui.until(cx, "the copy under a new name", |_| {
        target.path().join("b (2).txt").is_file()
    });
    let transfers = ui.transfers(cx);
    ui.until(cx, "every transfer done", |cx| {
        transfers.read_with(cx, |transfers, _| transfers.active() == 0)
    });
    ui.click(cx, "sftp-queue-clear");
    assert!(transfers.read_with(cx, |transfers, _| transfers.is_empty()));
}

#[test]
fn names_modes_and_dates() {
    assert!(valid_name("report.txt") && valid_name(" spaced "));
    for bad in ["", "  ", ".", "..", "a/b", "a\\b"] {
        assert!(!valid_name(bad), "{bad:?}");
    }
    assert_eq!(parse_octal("755"), Some(0o755));
    assert_eq!(parse_octal("0644"), Some(0o644));
    for bad in ["", "8", "1777", "77777", "rwx"] {
        assert_eq!(parse_octal(bad), None, "{bad:?}");
    }
    assert_eq!(date_text(None), "—");
    assert_eq!(date_text(Some(u64::MAX)), "—");
    crate::dates::set_fixed_display(Some(crate::dates::FixedDisplay {
        offset_minutes: 120,
    }));
    assert_eq!(date_text(Some(0)), "01.01.1970 02:00");
    crate::dates::set_fixed_display(None);
}

/// The review of stage 4: a local copy onto itself is refused and leaves
/// the file whole; a rename never replaces an existing item; names with
/// control or bidirectional characters are shown visibly; Open asks first
/// for a file the system would run.
#[gpui_kit::test]
fn copies_onto_themselves_and_renames_over_items_are_refused(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, &[]);
    let dir = folder();
    ui.open_local(cx, Side::Left, dir.path());
    ui.open_local(cx, Side::Right, dir.path());
    let file = ui.panel(cx, Side::Left).read_with(cx, |panel, _| {
        panel
            .rows()
            .iter()
            .find(|row| row.name == "b.txt")
            .cloned()
            .unwrap()
    });
    cx.update_window(ui.handle, |_, window, cx| {
        ui.screen.update(cx, |screen, cx| {
            screen.copy(Side::Left, vec![file.clone()], window, cx)
        })
    })
    .unwrap();
    // The conflict is asked first; Replace would copy the file onto itself.
    ui.until(cx, "the conflict dialog", |cx| {
        ui.visible(cx, "sftp-conflict")
    });
    ui.click(cx, "sftp-conflict-replace");
    let transfers = ui.transfers(cx);
    ui.until(cx, "the refusal", |cx| {
        transfers.read_with(cx, |transfers, _| transfers.active() == 0)
    });
    let failed = transfers.read_with(cx, |transfers, _| {
        transfers.transfers().iter().any(|transfer| {
            transfer.state
                == shellpp_ssh::transfer_queue::State::Failed(super::strings::SAME_FILE.to_owned())
        })
    });
    assert!(failed);
    assert_eq!(
        std::fs::read(dir.path().join("b.txt")).unwrap(),
        b"0123456789"
    );

    ui.update_panel(cx, Side::Left, |panel, window, cx| {
        panel.rename("a2.log", "b.txt", window, cx)
    });
    assert!(
        dir.path().join("a2.log").is_file(),
        "not renamed over b.txt"
    );
    assert_eq!(
        std::fs::read(dir.path().join("b.txt")).unwrap(),
        b"0123456789"
    );
}

#[test]
fn names_are_shown_safely_and_programs_are_named() {
    use super::{copy_needs_question, display_name, runnable_extension};
    assert_eq!(display_name("report.txt"), "report.txt");
    assert_eq!(display_name("photo\u{202e}gpj.exe"), "photo<U+202E>gpj.exe");
    assert_eq!(display_name("a\u{7}b"), "a<U+0007>b");
    assert_eq!(runnable_extension("setup.EXE").as_deref(), Some("exe"));
    assert_eq!(runnable_extension("deploy.sh").as_deref(), Some("sh"));
    assert_eq!(runnable_extension("notes.txt"), None);
    assert_eq!(runnable_extension("Makefile"), None);
    // Types Windows runs that the first list missed (run 8, C5).
    for name in [
        "console.msc",
        "app.appref-ms",
        "help.chm",
        "x.settingcontent-ms",
        "tool.py",
        "dark.themepack",
        "disk.vhdx",
    ] {
        assert!(runnable_extension(name).is_some(), "{name}");
    }
    // The copy of a link is named after its target: "notes.txt" pointing to
    // "run.cmd" asks before it runs, unless the user already agreed to run
    // a .cmd, or chose the program (Open with).
    assert_eq!(
        copy_needs_question("run.cmd", true, None).as_deref(),
        Some("cmd")
    );
    assert_eq!(copy_needs_question("run.cmd", true, Some("cmd")), None);
    assert_eq!(
        copy_needs_question("run.cmd", true, Some("exe")).as_deref(),
        Some("cmd")
    );
    assert_eq!(copy_needs_question("run.cmd", false, None), None);
    assert_eq!(copy_needs_question("notes.txt", true, None), None);
    // The messages of an opened copy show a remote name safely too.
    let tricky = "x\u{202e}gpj.exe";
    for text in [
        super::strings::uploaded_back(tricky),
        super::strings::changed_on_server(tricky),
        super::strings::kept_server_file(tricky),
    ] {
        assert!(!text.contains('\u{202e}'), "{text}");
        assert!(text.contains("<U+202E>"), "{text}");
    }
}

/// The ordinary half-width panel is narrower than one fingerprint at
/// double zoom. Both trust prompts still need complete, usable controls.
#[gpui_kit::test]
fn sftp_host_keys_at_large_zoom(cx: &mut TestAppContext) {
    use crate::session_ui::dialog::fully_within;
    use crate::sessions::{KeySources, ManagerOptions, ui as sessions};
    use gpui::Focusable as _;
    use shellpp_core::service::dto::RecordRef;
    use shellpp_test_sshd::{ServerConfig, TestServer, UserConfig};

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let password = secrecy::SecretString::from(crate::profile::random_suffix().unwrap());
    let user = UserConfig::new("ops").with_password(password.clone());
    let server = runtime
        .block_on(TestServer::start(ServerConfig::new(vec![user])))
        .unwrap();
    let ui = Ui::open(cx, &[]);
    let toolbar = cx.update(|cx| {
        crate::session_ui::bind_keys(cx);
        crate::language::apply("ru", cx);
        crate::theme::zoom::set(2., cx);
        assert!(sessions::install(
            &ui.state,
            ManagerOptions::with_keys(KeySources::none()),
            cx
        ));
        crate::theme::metrics::to_px(crate::theme::metrics::HEIGHT_TOP_BAR, cx)
    });
    cx.simulate_window_resize(ui.handle, size(px(960.), px(600.) - toolbar));
    let host = ui.state.update(cx, |state, cx| {
        let data =
            json!({"address": "127.0.0.1", "ssh": {"port": server.port(), "username": "ops"}});
        state
            .save_host_with_secrets(
                None,
                data.as_object().unwrap().clone(),
                std::collections::BTreeMap::from([("ssh.password".into(), Some(password))]),
                None,
                cx,
            )
            .unwrap()
    });
    let connect = |side, cx: &mut TestAppContext| {
        ui.update_panel(cx, side, |panel, window, cx| {
            panel.connect(
                RecordRef {
                    vault_id: host.vault_id,
                    record_id: host.record_id,
                },
                "test".into(),
                window,
                cx,
            )
        });
    };
    let old = server.host_key_fingerprint();
    ui.update_panel(cx, Side::Left, |panel, window, cx| {
        window.focus(&panel.focus_handle(cx), cx);
    });
    connect(Side::Right, cx);
    ui.until(cx, "first key", |cx| ui.visible(cx, "host-key-unknown"));
    cx.update_window(ui.handle, |_, window, _| {
        assert!(fully_within(
            window,
            "host-key-scroll",
            "host-key-fingerprint"
        ));
        assert_eq!(
            window.find("host-key-fingerprint").label(),
            Some(old.as_str())
        );
        for id in ["host-key-cancel", "host-key-once", "host-key-accept"] {
            assert!(fully_within(window, "host-key-unknown", id), "{id}");
        }
    })
    .unwrap();
    // Both connections are waiting. Escape, without clicking the dialog,
    // must dismiss the visible question, leaving the other one unanswered.
    connect(Side::Left, cx);
    let left = ui.panel(cx, Side::Left);
    ui.until(cx, "second question waiting", |cx| {
        left.read_with(cx, |panel, _| panel.checking_host_key())
    });
    assert!(ui.visible(cx, "sftp-right-host-key"));
    cx.update_window(ui.handle, |_, window, cx| window.press("escape", cx))
        .unwrap();
    ui.until(cx, "left question", |cx| {
        ui.visible(cx, "sftp-left-host-key") && !ui.visible(cx, "sftp-right-host-key")
    });
    ui.state.read_with(cx, |state, _| {
        assert!(state.core().unwrap().known_hosts_list().unwrap().is_empty());
    });
    ui.update_panel(cx, Side::Right, |panel, _, cx| panel.close(cx));
    ui.click(cx, "host-key-accept");
    ui.until(cx, "saved host key", |cx| {
        ui.state.read_with(cx, |state, _| {
            !state.core().unwrap().known_hosts_list().unwrap().is_empty()
        })
    });
    ui.update_panel(cx, Side::Left, |panel, _, cx| panel.close(cx));
    runtime.block_on(server.rotate_host_key()).unwrap();
    let new = server.host_key_fingerprint();
    assert_ne!(old, new);
    connect(Side::Left, cx);
    ui.until(cx, "new key", |cx| ui.visible(cx, "host-key-changed"));
    cx.update_window(ui.handle, |_, window, cx| {
        for (id, value) in [("host-key-old", &old), ("host-key-new", &new)] {
            assert!(fully_within(window, "host-key-scroll", id), "{id}");
            assert_eq!(window.find(id).label(), Some(value.as_str()));
        }
        for id in ["host-key-cancel", "host-key-replace"] {
            assert!(fully_within(window, "host-key-changed", id), "{id}");
        }
        assert_eq!(window.find("host-key-cancel").focused(), Some(true));
        window.press("enter", cx);
    })
    .unwrap();
    ui.until(cx, "restored panels", |cx| {
        ui.visible(cx, "sftp-right-empty") && !ui.visible(cx, "host-key-changed")
    });
    ui.state.read_with(cx, |state, _| {
        let saved = state.core().unwrap().known_hosts_list().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].fingerprint, old);
    });
    ui.update_panel(cx, Side::Left, |panel, _, cx| panel.close(cx));
    cx.update(sessions::shutdown);
    runtime.block_on(server.shutdown());
}

/// Optional end-to-end keyboard test against tests/openssh/start.sh.
/// Only the isolated loopback fixture is used, with its fingerprint checked.
#[gpui_kit::test]
#[ignore = "requires an isolated OpenSSH fixture"]
fn remote_editor_against_openssh(cx: &mut TestAppContext) {
    use crate::sessions::{KeySources, ManagerOptions, PromptKind};
    use shellpp_core::service::dto::RecordRef;
    assert_eq!(std::env::var("SHELLPP_TEST").as_deref(), Ok("1"));
    let file = std::env::var_os("SHELLPP_OPENSSH_SERVER_JSON").expect("isolated OpenSSH fixture");
    let config: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    assert_eq!(config["host"], "127.0.0.1");
    assert!(
        config["container"]
            .as_str()
            .is_some_and(|name| name.starts_with("shellpp-openssh-"))
    );
    let user = &config["users"]["password"];
    let ui = Ui::open(cx, &[]);
    let host = ui.state.update(cx, |state, cx| {
        let data =
            json!({"address":"127.0.0.1","ssh":{"port":config["port"],"username":user["name"]}});
        let secret = secrecy::SecretString::from(user["password"].as_str().unwrap().to_owned());
        state
            .save_host_with_secrets(
                None,
                data.as_object().unwrap().clone(),
                std::collections::BTreeMap::from([("ssh.password".into(), Some(secret))]),
                None,
                cx,
            )
            .unwrap()
    });
    assert!(cx.update(|cx| crate::sessions::ui::install(
        &ui.state,
        ManagerOptions::with_keys(KeySources::none()),
        cx
    )));
    ui.update_panel(cx, Side::Right, |p, w, cx| {
        p.connect(
            RecordRef {
                vault_id: host.vault_id,
                record_id: host.record_id,
            },
            "test".into(),
            w,
            cx,
        )
    });
    ui.until(cx, "host key", |cx| ui.visible(cx, "host-key-once"));
    let panel = ui.panel(cx, Side::Right);
    panel.read_with(cx, |p, _| {
        let prompt = p.handle().unwrap().view().prompt.expect("host key");
        let PromptKind::HostKeyUnknown { key } = prompt.kind else {
            panic!("expected a host key")
        };
        assert_eq!(config["host_keys"][&key.key_type], key.fingerprint);
    });
    ui.click(cx, "host-key-once");
    ui.until(cx, "remote home", |cx| {
        panel.read_with(cx, |p, _| {
            p.is_ready() && !p.path().is_empty() && *p.load() == super::panel::Load::Idle
        })
    });
    let name = format!("shellpp-{}.ini", uuid::Uuid::new_v4());
    ui.update_panel(cx, Side::Right, |p, w, cx| p.new_file(&name, w, cx));
    ui.until(cx, "empty remote file", |cx| {
        ui.names(cx, Side::Right).contains(&name)
    });
    ui.click(cx, &format!("sftp-right-row-{name}"));
    cx.update_window(ui.handle, |_, w, cx| w.press("f4", cx))
        .unwrap();
    ui.until(cx, "remote editor loaded", |cx| {
        ui.visible(cx, "sftp-editor-save")
    });
    let text = "key=42";
    cx.update_window(ui.handle, |_, w, cx| w.input("key=12345", cx))
        .unwrap();
    ui.settle(cx);
    ui.click(cx, "sftp-editor-goto");
    ui.click(cx, "sftp-line-go");
    ui.click(cx, "sftp-editor-replace");
    ui.click(cx, "sftp-find-regex");
    ui.click(cx, "sftp-find-query");
    cx.update_window(ui.handle, |_, w, cx| w.input("[0-9]+", cx))
        .unwrap();
    ui.settle(cx);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(150));
    ui.settle(cx);
    ui.click(cx, "sftp-replacement");
    cx.update_window(ui.handle, |_, w, cx| w.input("42", cx))
        .unwrap();
    ui.settle(cx);
    ui.click(cx, "sftp-replace-all");
    ui.click(cx, "sftp-find-close");
    cx.update_window(ui.handle, |_, w, cx| w.press("secondary-s", cx))
        .unwrap();
    ui.settle(cx);
    assert!(ui.visible(cx, "sftp-review"));
    assert!(panel.read_with(cx, |p, _| {
        p.rows().iter().any(|e| e.name == name && e.size == 0)
    }));
    ui.click(cx, "sftp-editor-save");
    ui.until(cx, "saved remote file", |cx| {
        panel.read_with(cx, |p, _| {
            p.rows()
                .iter()
                .any(|e| e.name == name && e.size == text.len() as u64)
        })
    });
    ui.click(cx, "sftp-editor-close");
    assert!(!ui.visible(cx, "sftp-editor"));
    // The same isolated connection exercises the real session-id match.
    // Pause before the preflight returns, then cancel and confirm disconnect.
    let dir = tempfile::tempdir().unwrap();
    ui.open_local(cx, Side::Left, dir.path());
    let entry = panel.read_with(cx, |p, _| {
        p.rows()
            .iter()
            .find(|row| row.name == name)
            .unwrap()
            .clone()
    });
    let queue = ui.transfers(cx);
    cx.update_window(ui.handle, |_, window, cx| {
        ui.screen.update(cx, |screen, cx| {
            screen.copy(Side::Right, vec![entry], window, cx)
        });
        queue.update(cx, |q, cx| q.pause(q.transfers()[0].id, window, cx));
    })
    .unwrap();
    for key in ["escape", "enter"] {
        ui.update_panel(cx, Side::Right, |_, _, cx| {
            cx.emit(super::panel::PanelEvent::ChangeSource(
                super::panel::SourceChange::Close,
            ));
        });
        ui.until(cx, "panel disconnect prompt", |cx| {
            ui.visible(cx, "sftp-disconnect-confirm")
        });
        assert_eq!(queue.read_with(cx, |q, _| q.active()), 1);
        cx.update_window(ui.handle, |_, w, cx| w.press(key, cx))
            .unwrap();
        ui.settle(cx);
    }
    assert!(panel.read_with(cx, |p, _| p.handle().is_none()));
    assert_eq!(queue.read_with(cx, |q, _| q.active()), 0);
    assert_eq!(queue.read_with(cx, |q, _| q.interrupted_count()), 1);
    cx.update(crate::sessions::ui::shutdown);
}
