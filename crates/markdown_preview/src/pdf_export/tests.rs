use super::*;
use crate::markdown_preview_view::tests::{
    markdown_workspace, open_preview_for_active_editor, open_project_file, set_auto_preview_enabled,
};
use editor::MultiBufferOffset;
use gpui::{BackgroundExecutor, Focusable as _, TestAppContext, WindowHandle};
use serde_json::json;
use std::{sync::mpsc, time::Duration};
use util::path;
use workspace::MultiWorkspace;

#[cfg(debug_assertions)]
#[gpui::test]
async fn right_click_menu_and_unfocused_toolbar_export_the_entire_preview(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton, VisualTestContext, point, px};
    let (project, workspace, window) = markdown_workspace(
        cx,
        json!({
            "first.md":"[Click here](https://example.com)\n\nPlain text\n\nWhole document\n",
            "other.md":"Other document",
        }),
        false,
    )
    .await;
    open_project_file(cx, &project, &window, "first.md", None, true).await;
    window
        .update(cx, |_, window, cx| {
            let toolbar = workspace.read(cx).active_pane().read(cx).toolbar().clone();
            let item = cx.new(|_| PdfExportToolbar::default());
            toolbar.update(cx, |toolbar, cx| toolbar.add_item(item, window, cx));
        })
        .expect("workspace open");
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert!(visual.debug_bounds("markdown-export-pdf").is_none());
    let preview = open_preview_for_active_editor(cx, &window);
    let events = record(Outcome::Success, cx);
    cx.run_until_parked();
    let path = Path::new(path!("/project/first.md"));
    let body = visual.debug_bounds("inner").expect("Markdown content");
    let modifiers = Modifiers::default();
    let link_position = body.origin + point(px(30.), px(8.));
    let plain = point(body.origin.x + px(24.), body.center().y);
    for (position, link, selected) in [
        (plain, false, false),
        (link_position, true, false),
        (plain, false, true),
    ] {
        if selected {
            let start = position - point(px(20.), px(0.));
            let end = position + point(px(24.), px(0.));
            visual.simulate_mouse_down(start, MouseButton::Left, modifiers);
            visual.simulate_mouse_move(end, Some(MouseButton::Left), modifiers);
            visual.simulate_mouse_up(end, MouseButton::Left, modifiers);
        }
        visual.simulate_mouse_move(position, None, modifiers);
        visual.simulate_mouse_down(position, MouseButton::Right, modifiers);
        visual.simulate_mouse_up(position, MouseButton::Right, modifiers);
        visual.run_until_parked();
        assert_eq!(visual.debug_bounds("MENU_ITEM-Copy Link").is_some(), link);
        assert_eq!(visual.debug_bounds("MENU_ITEM-Copy").is_some(), selected);
        assert_eq!(
            visual.debug_bounds("MENU_ITEM-Copy as Markdown").is_some(),
            selected
        );
        let entry = visual
            .debug_bounds("MENU_ITEM-Export to PDF")
            .expect("export menu entry");
        visual.simulate_click(entry.center(), modifiers);
        visual.run_until_parked();
        assert_export(&events, path, "Whole document");
    }
    let other_pane = window
        .update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.split_pane(
                    workspace.active_pane().clone(),
                    workspace::SplitDirection::Right,
                    window,
                    cx,
                )
            })
        })
        .expect("workspace open");
    open_project_file(cx, &project, &window, "other.md", Some(&other_pane), true).await;
    visual.update(|window, cx| {
        assert!(
            !preview
                .read(cx)
                .focus_handle(cx)
                .contains_focused(window, cx)
        )
    });
    let button = visual
        .debug_bounds("markdown-export-pdf")
        .expect("PDF toolbar button");
    let pane = visual.debug_bounds("inner").expect("Markdown preview");
    assert!(button.center().x > pane.center().x);
    visual.simulate_click(button.center(), modifiers);
    visual.run_until_parked();
    assert_export(&events, path, "Whole document");
}

#[derive(Debug, PartialEq)]
enum Step {
    Print(String),
    Write(PathBuf, PathBuf),
    Open(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Outcome {
    #[default]
    Success,
    Missing(usize),
    AliasedFiles,
    PrintError,
    WriteError,
    OpenError,
    Pending,
}

struct Recorder {
    steps: mpsc::Sender<Step>,
    outcome: Outcome,
}

impl Backend for Recorder {
    fn check_before_save(&self, _source: &Path) -> Result<()> {
        ensure!(self.outcome != Outcome::AliasedFiles, "Same file");
        Ok(())
    }

    fn print(
        &self,
        html: String,
        executor: BackgroundExecutor,
    ) -> Pin<Box<dyn Future<Output = Result<PrintedPdf>> + Send + '_>> {
        Box::pin(async move {
            self.steps.send(Step::Print(html))?;
            if self.outcome == Outcome::Pending {
                executor.timer(Duration::from_secs(2)).await;
            }
            ensure!(self.outcome != Outcome::PrintError, "No browser");
            Ok(PrintedPdf {
                bytes: b"%PDF-test\n%%EOF".to_vec(),
                missing_images: match self.outcome {
                    Outcome::Missing(count) => count,
                    _ => 0,
                },
            })
        })
    }

    fn replace(&self, source: &Path, target: &Path, bytes: &[u8]) -> Result<()> {
        assert_eq!(bytes, b"%PDF-test\n%%EOF");
        self.steps.send(Step::Write(source.into(), target.into()))?;
        ensure!(self.outcome != Outcome::WriteError, "Locked");
        Ok(())
    }

    fn open(&self, target: &Path) -> Result<()> {
        self.steps.send(Step::Open(target.into()))?;
        ensure!(self.outcome != Outcome::OpenError, "No reader");
        Ok(())
    }
}

fn record(outcome: Outcome, cx: &mut TestAppContext) -> mpsc::Receiver<Step> {
    let (steps, events) = mpsc::channel();
    cx.update(|cx| {
        cx.default_global::<Exports>().backend = Arc::new(Recorder { steps, outcome });
    });
    events
}

fn export(
    window: WindowHandle<MultiWorkspace>,
    preview: &Entity<MarkdownPreviewView>,
    cx: &mut TestAppContext,
) {
    window
        .update(cx, |_, window, cx| {
            invoke(&preview.downgrade(), window, cx);
        })
        .expect("workspace open");
}

fn assert_export(events: &mpsc::Receiver<Step>, source: &Path, text: &str) {
    let event = events.try_recv().expect("expected a print request");
    assert!(matches!(event, Step::Print(html) if html.contains(text)));
    let target = source.with_extension("pdf");
    assert_eq!(
        events.try_iter().collect::<Vec<_>>(),
        [
            Step::Write(source.into(), target.clone()),
            Step::Open(target),
        ]
    );
}

#[gpui::test]
async fn command_exports_clean_source_without_resaving(cx: &mut TestAppContext) {
    let (project, workspace, window) =
        markdown_workspace(cx, json!({"note.md":"# Original"}), false).await;
    open_project_file(cx, &project, &window, "note.md", None, true).await;
    let preview = open_preview_for_active_editor(cx, &window);
    let events = record(Outcome::Success, cx);
    let path = Path::new(path!("/project/note.md"));
    let fs = project.read_with(cx, |project, _| project.fs().as_fake());
    let writes = fs.write_count_for_path(path);
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            assert!(
                preview
                    .read(cx)
                    .focus_handle(cx)
                    .contains_focused(window, cx)
            );
            window.dispatch_action(Box::new(ExportToPDF), cx);
        })
        .expect("workspace open");
    cx.run_until_parked();
    assert_export(&events, path, "Original");
    assert_eq!(fs.write_count_for_path(path), writes);
    assert!(!workspace.read_with(cx, |workspace, _| {
        workspace.has_notification(&NotificationId::unique::<ExportToPDF>())
    }));
}

#[gpui::test]
async fn save_captures_only_its_source_even_after_an_immediate_switch(cx: &mut TestAppContext) {
    use fs::Fs as _;
    let (project, workspace, window) = markdown_workspace(
        cx,
        json!({
            "a.v2.md":"Before\n", "b.md":"Other\n",
        }),
        false,
    )
    .await;
    let editor = open_project_file(cx, &project, &window, "a.v2.md", None, true)
        .await
        .downcast::<Editor>()
        .expect("source");
    let preview = open_preview_for_active_editor(cx, &window);
    let other_pane = window
        .update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.split_pane(
                    workspace.active_pane().clone(),
                    workspace::SplitDirection::Right,
                    window,
                    cx,
                )
            })
        })
        .expect("workspace open");
    let other = open_project_file(cx, &project, &window, "b.md", Some(&other_pane), true)
        .await
        .downcast::<Editor>()
        .expect("second editor");
    let events = record(Outcome::Pending, cx);
    window
        .update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                editor.edit([(MultiBufferOffset(0)..MultiBufferOffset(6), "After")], cx)
            });
            other.update(cx, |editor, cx| {
                editor.edit(
                    [(MultiBufferOffset(0)..MultiBufferOffset(5), "Unsaved")],
                    cx,
                )
            });
            invoke(&preview.downgrade(), window, cx);
            invoke(&preview.downgrade(), window, cx);
            window.focus(&other.read(cx).focus_handle(cx), cx);
        })
        .expect("workspace open");
    cx.run_until_parked();
    let path = Path::new(path!("/project/a.v2.md"));
    let fs = project.read_with(cx, |project, _| project.fs().as_fake());
    assert_eq!(fs.load(path).await.expect("saved source"), "After\n");
    assert_eq!(
        fs.load(Path::new(path!("/project/b.md")))
            .await
            .expect("other source"),
        "Other\n"
    );
    assert!(cx.update(|cx| other.is_dirty(cx)));
    editor.update(cx, |editor, cx| {
        editor.edit([(MultiBufferOffset(0)..MultiBufferOffset(5), "Later")], cx)
    });
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert_export(&events, path, "After");
    assert_eq!(fs.load(path).await.expect("saved source"), "After\n");
}

#[gpui::test]
async fn untitled_cancel_reject_pdf_then_save_and_continue(cx: &mut TestAppContext) {
    let (project, workspace, window) = markdown_workspace(cx, json!({}), false).await;
    let editor = window
        .update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                Editor::new_in_workspace(workspace, window, cx)
            })
        })
        .expect("workspace open")
        .await
        .expect("untitled editor");
    let languages = project.read_with(cx, |project, _| project.languages().clone());
    let language = languages
        .language_for_name("Markdown")
        .await
        .expect("Markdown registered");
    editor.update(cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton().expect("buffer");
        buffer.update(cx, |buffer, cx| buffer.set_language(Some(language), cx));
        editor.edit(
            [(MultiBufferOffset(0)..MultiBufferOffset(0), "# Untitled\n")],
            cx,
        );
    });
    let preview = open_preview_for_active_editor(cx, &window);
    let destination = Path::new(path!("/project/saved.md"));
    let events = record(Outcome::AliasedFiles, cx);
    export(window, &preview, cx);
    cx.run_until_parked();
    cx.simulate_new_path_selection(|_| Some(destination.to_owned()));
    cx.run_until_parked();
    assert!(events.try_recv().is_err());
    assert!(editor.read_with(cx, |editor, cx| {
        editor
            .buffer()
            .read(cx)
            .as_singleton()
            .expect("new document")
            .read(cx)
            .file()
            .is_none()
    }));
    let events = record(Outcome::Success, cx);
    for choice in [
        None,
        Some(destination.with_extension("PDF")),
        Some(destination.to_owned()),
    ] {
        export(window, &preview, cx);
        cx.run_until_parked();
        assert!(cx.did_prompt_for_new_path());
        assert!(events.try_recv().is_err());
        cx.simulate_new_path_selection(|_| choice.clone());
        cx.run_until_parked();
        assert!(!cx.did_prompt_for_new_path());
        if choice.as_deref() != Some(destination) {
            assert!(events.try_recv().is_err());
        }
    }
    assert_export(&events, destination, "Untitled");
    export(window, &preview, cx);
    cx.run_until_parked();
    assert!(!cx.did_prompt_for_new_path());
    assert_export(&events, destination, "Untitled");
}

#[gpui::test]
async fn conflict_cancel_and_hidden_editor_save(cx: &mut TestAppContext) {
    let (project, workspace, window) =
        markdown_workspace(cx, json!({"source.md":"Old\n"}), false).await;
    cx.update(|cx| set_auto_preview_enabled(cx, true));
    let editor = open_project_file(cx, &project, &window, "source.md", None, true)
        .await
        .downcast::<Editor>()
        .expect("source");
    let preview = workspace.read_with(cx, |workspace, cx| {
        assert!(workspace.pane_for(&editor).is_none());
        workspace
            .active_item_as::<MarkdownPreviewView>(cx)
            .expect("preview")
    });
    let events = record(Outcome::Success, cx);
    editor.update(cx, |editor, cx| {
        editor.edit([(MultiBufferOffset(0)..MultiBufferOffset(3), "New")], cx);
        let buffer = editor.buffer().read(cx).as_singleton().expect("buffer");
        buffer.update(cx, |buffer, _| buffer.set_conflict());
    });
    export(window, &preview, cx);
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(events.try_recv().is_err());
    export(window, &preview, cx);
    cx.run_until_parked();
    cx.simulate_prompt_answer("Overwrite");
    cx.run_until_parked();
    assert_export(&events, Path::new(path!("/project/source.md")), "New");
}

#[gpui::test]
async fn error_stages_do_not_launch_a_stale_reader_or_write_after_close(cx: &mut TestAppContext) {
    let (project, workspace, window) =
        markdown_workspace(cx, json!({"note.md":"Content"}), false).await;
    open_project_file(cx, &project, &window, "note.md", None, true).await;
    let preview = open_preview_for_active_editor(cx, &window);
    for (outcome, count) in [
        (Outcome::PrintError, 1),
        (Outcome::WriteError, 2),
        (Outcome::OpenError, 3),
        (Outcome::Missing(9), 3),
    ] {
        let events = record(outcome, cx);
        export(window, &preview, cx);
        cx.run_until_parked();
        let recorded = events.try_iter().collect::<Vec<_>>();
        assert_eq!(recorded.len(), count);
        assert_eq!(matches!(recorded.last(), Some(Step::Open(_))), count == 3);
        workspace.update(cx, |workspace, cx| {
            let id = NotificationId::unique::<ExportToPDF>();
            assert!(workspace.has_notification(&id));
            workspace.dismiss_toast(&id, cx);
        });
    }
    let events = record(Outcome::Pending, cx);
    export(window, &preview, cx);
    cx.run_until_parked();
    assert!(matches!(events.try_recv(), Ok(Step::Print(_))));
    window
        .update(cx, |_, window, cx| {
            let pane = workspace.read(cx).pane_for(&preview).expect("preview pane");
            pane.update(cx, |pane, cx| {
                pane.remove_item(preview.entity_id(), false, false, window, cx)
            });
        })
        .expect("workspace open");
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(events.try_recv().is_err());
}

#[test]
fn replace_is_atomic_with_an_exclusive_reader() -> Result<()> {
    use std::fs;
    use std::os::windows::fs::OpenOptionsExt as _;
    let folder = tempfile::tempdir()?;
    let source = folder.path().join("实验.第二版.md");
    let target = folder.path().join("实验.第二版.pdf");
    fs::write(&source, b"markdown")?;
    fs::write(&target, b"previous")?;
    let reader = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&target)?;
    System.check_before_save(&source)?;
    assert!(System.replace(&source, &target, b"new").is_err());
    drop(reader);
    assert_eq!(fs::read(&target)?, b"previous");
    assert_eq!(fs::read_dir(folder.path())?.count(), 2);
    System.replace(&source, &target, b"new")?;
    assert_eq!(fs::read(&target)?, b"new");
    assert_eq!(fs::read(&source)?, b"markdown");
    assert!(validate_source(&folder.path().join("same.PDF")).is_err());
    let alias = folder.path().join("alias.pdf");
    fs::hard_link(&source, &alias)?;
    assert!(System.replace(&source, &alias, b"new").is_err());
    fs::hard_link(&source, alias.with_extension("md"))?;
    let alias_reader = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&alias)?;
    assert!(
        System
            .check_before_save(&alias.with_extension("md"))
            .expect_err("same identity despite the exclusive lock")
            .to_string()
            .contains("refer to the same file")
    );
    drop(alias_reader);
    assert_eq!(fs::read(&source)?, b"markdown");
    Ok(())
}

#[gpui::test]
async fn read_only_noop_stops_then_format_on_save_updates_the_snapshot(cx: &mut TestAppContext) {
    use fs::Fs as _;
    use gpui::UpdateGlobal as _;
    let (project, workspace, window) =
        markdown_workspace(cx, json!({"note.md":"initial\n"}), false).await;
    cx.update(|cx| {
        settings::SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                let defaults = &mut settings.project.all_languages.defaults;
                defaults.remove_trailing_whitespace_on_save = Some(true);
                defaults.ensure_final_newline_on_save = Some(true);
            });
        })
    });
    let editor = open_project_file(cx, &project, &window, "note.md", None, true)
        .await
        .downcast::<Editor>()
        .expect("editor");
    let preview = open_preview_for_active_editor(cx, &window);
    let events = record(Outcome::Success, cx);
    let path = Path::new(path!("/project/note.md"));
    let fs = project.read_with(cx, |project, _| project.fs().as_fake());
    editor.update(cx, |editor, cx| {
        editor.edit(
            [(MultiBufferOffset(0)..MultiBufferOffset(8), "one  \ntwo")],
            cx,
        );
        editor.set_read_only(true);
    });
    export(window, &preview, cx);
    cx.run_until_parked();
    assert!(events.try_recv().is_err());
    assert!(workspace.read_with(cx, |workspace, _| {
        workspace.has_notification(&NotificationId::unique::<ExportToPDF>())
    }));
    assert_eq!(fs.load(path).await.expect("not saved"), "initial\n");
    editor.update(cx, |editor, _| editor.set_read_only(false));
    export(window, &preview, cx);
    cx.run_until_parked();
    assert_eq!(
        fs.load(path).await.expect("formatted document"),
        "one\ntwo\n"
    );
    assert_export(&events, path, "one\ntwo");
}

#[gpui::test]
async fn an_edit_at_save_completion_never_enters_the_pdf(cx: &mut TestAppContext) {
    use fs::Fs as _;
    let (project, workspace, window) =
        markdown_workspace(cx, json!({"note.md":"initial\n"}), false).await;
    let editor = open_project_file(cx, &project, &window, "note.md", None, true)
        .await
        .downcast::<Editor>()
        .expect("editor");
    let preview = open_preview_for_active_editor(cx, &window);
    let events = record(Outcome::Success, cx);
    let buffer = editor.read_with(cx, |editor, cx| {
        editor.buffer().read(cx).as_singleton().expect("source")
    });
    buffer.update(cx, |buffer, cx| buffer.edit([(0..7, "saved")], None, cx));
    let subscription = cx.update(|cx| {
        cx.subscribe(&buffer, |buffer, event: &language::BufferEvent, cx| {
            if matches!(event, language::BufferEvent::Saved) {
                buffer.update(cx, |buffer, cx| {
                    buffer.edit([(0..5, "concurrent")], None, cx)
                });
            }
        })
    });
    export(window, &preview, cx);
    cx.run_until_parked();
    drop(subscription);
    assert!(events.try_recv().is_err());
    assert!(workspace.read_with(cx, |workspace, _| {
        workspace.has_notification(&NotificationId::unique::<ExportToPDF>())
    }));
    let fs = project.read_with(cx, |project, _| project.fs().as_fake());
    let path = Path::new(path!("/project/note.md"));
    assert_eq!(
        fs.load(path).await.expect("file after concurrent edit"),
        "saved\n"
    );
    export(window, &preview, cx);
    cx.run_until_parked();
    assert_export(&events, path, "concurrent");
    assert!(!workspace.read_with(cx, |workspace, _| {
        workspace.has_notification(&NotificationId::unique::<ExportToPDF>())
    }));
}

#[gpui::test]
async fn different_sources_cannot_race_to_the_same_pdf(cx: &mut TestAppContext) {
    let (project, _, window) = markdown_workspace(
        cx,
        json!({"note.md":"First\n","note.markdown":"Second\n"}),
        false,
    )
    .await;
    open_project_file(cx, &project, &window, "note.md", None, true).await;
    let first = open_preview_for_active_editor(cx, &window);
    open_project_file(cx, &project, &window, "note.markdown", None, true).await;
    let second = open_preview_for_active_editor(cx, &window);
    let events = record(Outcome::Pending, cx);
    export(window, &first, cx);
    export(window, &second, cx);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert_export(&events, Path::new(path!("/project/note.md")), "First");
    let events = record(Outcome::Success, cx);
    export(window, &second, cx);
    cx.run_until_parked();
    assert_export(
        &events,
        Path::new(path!("/project/note.markdown")),
        "Second",
    );
}
