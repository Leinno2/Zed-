mod browser;
#[cfg(test)]
mod tests;

use crate::{ExportToPDF, MarkdownPreviewView};
use anyhow::{Context as _, Result, ensure};
use browser::PrintedPdf;
use editor::Editor;
use gpui::{
    App, AppContext as _, AsyncWindowContext, BackgroundExecutor, Context, Entity, EntityId,
    EventEmitter, Global, IntoElement, Render, WeakEntity, Window,
};
use language::{Buffer, DiskState, Rope};
use project::Project;
use std::{
    cell::RefCell,
    collections::HashSet,
    io::Write as _,
    path::{Path, PathBuf},
    pin::Pin,
    rc::Rc,
    sync::Arc,
};
use ui::{Tooltip, prelude::*};
use util::ResultExt as _;
use workspace::{
    Pane, SaveIntent, Toast, ToolbarItemEvent, ToolbarItemLocation, ToolbarItemView, Workspace,
    item::ItemHandle, notifications::NotificationId,
};

#[derive(Default)]
pub struct PdfExportToolbar {
    preview: Option<WeakEntity<MarkdownPreviewView>>,
}

impl EventEmitter<ToolbarItemEvent> for PdfExportToolbar {}

impl ToolbarItemView for PdfExportToolbar {
    fn set_active_pane_item(
        &mut self,
        item: Option<&dyn ItemHandle>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ToolbarItemLocation {
        self.preview = item
            .and_then(|item| item.downcast::<MarkdownPreviewView>())
            .map(|view| view.downgrade());
        cx.notify();
        if self.preview.is_some() {
            ToolbarItemLocation::PrimaryRight
        } else {
            ToolbarItemLocation::Hidden
        }
    }
}

impl Render for PdfExportToolbar {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let Some(preview) = self.preview.clone() else {
            return gpui::Empty.into_any_element();
        };
        let button = Button::new("markdown-export-pdf", "PDF")
            .start_icon(Icon::new(IconName::Download).size(IconSize::Small))
            .tooltip(|_, cx| Tooltip::for_action("Export to PDF", &ExportToPDF, cx))
            .on_click(move |_, window, cx| invoke(&preview, window, cx));
        div()
            .debug_selector(|| "markdown-export-pdf".into())
            .child(button)
            .into_any_element()
    }
}

pub(super) fn invoke(preview: &WeakEntity<MarkdownPreviewView>, window: &mut Window, cx: &mut App) {
    // Dispatching to the focused element would export the other pane after a right click.
    preview
        .update(cx, |view, cx| view.export_to_pdf(&ExportToPDF, window, cx))
        .log_err();
}

struct Exports {
    running: Rc<RefCell<Running>>,
    backend: Arc<dyn Backend>,
}

impl Default for Exports {
    fn default() -> Self {
        Self {
            running: Rc::default(),
            backend: Arc::new(System),
        }
    }
}

impl Global for Exports {}

#[derive(Default)]
struct Running {
    buffers: HashSet<EntityId>,
    targets: HashSet<String>,
}

struct Reservation {
    running: Rc<RefCell<Running>>,
    buffer: EntityId,
    target: Option<String>,
}

impl Reservation {
    fn acquire(buffer: EntityId, cx: &mut App) -> Option<Self> {
        let running = cx.default_global::<Exports>().running.clone();
        if !running.borrow_mut().buffers.insert(buffer) {
            return None;
        }
        Some(Self {
            running,
            buffer,
            target: None,
        })
    }

    fn reserve_path(&mut self, path: &Path) -> Result<()> {
        let key = path.to_string_lossy().to_lowercase();
        if let Some(reserved) = self.target.as_ref() {
            ensure!(
                *reserved == key,
                "The Markdown file moved during save. Retry the export"
            );
            return Ok(());
        }
        ensure!(
            self.running.borrow_mut().targets.insert(key.clone()),
            "Another export is writing to {}",
            path.display()
        );
        self.target = Some(key);
        Ok(())
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut running = self.running.borrow_mut();
        running.buffers.remove(&self.buffer);
        if let Some(target) = &self.target {
            running.targets.remove(target);
        }
    }
}

struct Source {
    editor: Entity<Editor>,
    buffer: Entity<Buffer>,
    pane: Entity<Pane>,
    tab_id: EntityId,
    project: Entity<Project>,
    path: Option<PathBuf>,
}

impl Source {
    fn capture(
        workspace: &Workspace,
        view_id: EntityId,
        editor: Option<Entity<Editor>>,
        cx: &App,
    ) -> Result<Self> {
        let editor = editor.context("This preview has no source editor")?;
        let buffer = editor
            .read(cx)
            .buffer()
            .read(cx)
            .as_singleton()
            .context("PDF export requires one Markdown buffer")?;
        let project = workspace.project().clone();
        ensure!(
            project.read(cx).is_local(),
            "PDF export requires a local file"
        );
        let path = if let Some(file) = buffer.read(cx).file() {
            let local = file
                .as_local()
                .context("PDF export requires a local file")?;
            let path = local.abs_path(cx);
            validate_source(&path)?;
            ensure!(
                !matches!(file.disk_state(), DiskState::Historic { .. }),
                "Cannot export a historical file"
            );
            Some(path)
        } else {
            None
        };
        let (pane, tab_id) = if let Some(pane) = workspace.pane_for(&editor) {
            (pane, editor.entity_id())
        } else {
            (
                workspace
                    .pane_for_item_id(view_id)
                    .context("The preview tab was closed")?,
                view_id,
            )
        };
        Ok(Self {
            editor,
            buffer,
            pane,
            tab_id,
            project,
            path,
        })
    }

    fn needs_save(&self, cx: &App) -> bool {
        let buffer = self.buffer.read(cx);
        buffer.is_dirty()
            || buffer.has_conflict()
            || !matches!(
                buffer.file().map(|file| file.disk_state()),
                Some(DiskState::Present { .. })
            )
    }

    fn snapshot(&self, cx: &App) -> Result<(PathBuf, Rope)> {
        let buffer = self.buffer.read(cx);
        ensure!(
            self.editor
                .read(cx)
                .buffer()
                .read(cx)
                .as_singleton()
                .as_ref()
                == Some(&self.buffer)
                && !self.needs_save(cx)
                && (buffer.version() == *buffer.saved_version() || !buffer.has_unsaved_edits()),
            "The Markdown source changed or was not saved. Retry the export"
        );
        let path = buffer
            .file()
            .and_then(|file| file.as_local())
            .context("No saved Markdown path")?
            .abs_path(cx);
        validate_source(&path)?;
        Ok((path, buffer.as_rope().clone()))
    }

    async fn save(
        &self,
        backend: Arc<dyn Backend>,
        reservation: &mut Reservation,
        cx: &mut AsyncWindowContext,
    ) -> Result<Option<(PathBuf, Rope)>> {
        let mut validate = async |source: &Path, cx: &mut AsyncWindowContext| {
            validate_source(source)?;
            reservation.reserve_path(&source.with_extension("pdf"))?;
            // Saving an existing file truncates it, including any hard link to the old PDF.
            let backend = backend.clone();
            let source = source.to_owned();
            cx.background_spawn(async move { backend.check_before_save(&source) })
                .await
        };
        if let Some(source) = &self.path {
            validate(source, cx).await?;
            cx.update(|_, cx| {
                let current = self
                    .buffer
                    .read(cx)
                    .file()
                    .and_then(|file| file.as_local())
                    .map(|file| file.abs_path(cx));
                ensure!(
                    current == self.path,
                    "The Markdown file moved before save. Retry the export"
                );
                Ok::<_, anyhow::Error>(())
            })??;
        }
        let saved = Pane::save_item_in_tab(
            self.project.clone(),
            self.pane.clone(),
            self.tab_id,
            &self.editor,
            SaveIntent::Save,
            validate,
            cx,
        )
        .await
        .context("Could not save the Markdown file")?;
        if !saved {
            return Ok(None);
        }
        Ok(Some(cx.update(|_, cx| self.snapshot(cx))??))
    }
}

fn validate_source(path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute()
            && !path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf")),
        "Choose a local Markdown path different from the output PDF"
    );
    Ok(())
}

fn check_distinct_files(source: &Path, target: &Path) -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt as _;

    // An exclusive reader can deny data access even when the file ID is
    // available. Checking the ID must not prevent saving an unrelated source.
    let identity = |path: &Path| {
        let file = std::fs::File::options().access_mode(0).open(path)?;
        same_file::Handle::from_file(file)
    };
    let output = match identity(target) {
        Ok(handle) => handle,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(error).with_context(|| format!("Could not inspect {}", target.display()));
        }
    };
    ensure!(
        identity(source)? != output,
        "The Markdown and PDF refer to the same file"
    );
    Ok(())
}

pub(super) fn start(
    workspace: WeakEntity<Workspace>,
    editor: Option<Entity<Editor>>,
    window: &mut Window,
    cx: &mut Context<MarkdownPreviewView>,
) {
    let Some(owner) = workspace.upgrade() else {
        return;
    };
    let view_id = cx.entity_id();
    let source = match Source::capture(owner.read(cx), view_id, editor, cx) {
        Ok(source) => source,
        Err(error) => {
            notify(&owner, format!("PDF export failed. {error:#}"), cx);
            return;
        }
    };
    let Some(mut reservation) = Reservation::acquire(source.buffer.entity_id(), cx) else {
        return;
    };
    owner.update(cx, |owner, cx| {
        owner.dismiss_toast(&NotificationId::unique::<ExportToPDF>(), cx)
    });
    let snapshot = (!source.needs_save(cx)).then(|| source.snapshot(cx));
    let languages = source.project.read(cx).languages().clone();
    let backend = cx.default_global::<Exports>().backend.clone();
    if let Some(path) = &source.path
        && let Err(error) = reservation.reserve_path(&path.with_extension("pdf"))
    {
        notify(&owner, format!("PDF export failed. {error:#}"), cx);
        return;
    }

    cx.spawn_in(window, async move |view, cx| {
        let result = async {
            let (path, text) = match snapshot {
                Some(snapshot) => snapshot?,
                None => match source.save(backend.clone(), &mut reservation, cx).await? {
                    Some(snapshot) => snapshot,
                    None => return Ok(None),
                },
            };
            let target = path.with_extension("pdf");
            reservation.reserve_path(&target)?;
            if !still_open(&workspace, view.entity_id(), cx)? {
                return Ok(None);
            }

            let printer = backend.clone();
            let source_path = path.clone();
            let executor = cx.background_executor().clone();
            let pdf = cx
                .background_spawn(async move {
                    let directory = source_path.parent().context("Missing Markdown directory")?;
                    let html =
                        markdown::print::render(&text.to_string(), directory, Some(&languages))
                            .await
                            .context("Could not lay out the Markdown document")?;
                    printer
                        .print(html, executor)
                        .await
                        .context("Could not print the PDF")
                })
                .await?;

            if !still_open(&workspace, view.entity_id(), cx)? {
                return Ok(None);
            }
            cx.background_spawn(
                async move { write_and_open(backend.as_ref(), &path, &target, pdf) },
            )
            .await
        }
        .await;
        drop(reservation);
        let message = match result {
            Ok(None) => return,
            Ok(Some(message)) => message,
            Err(error) => format!("PDF export failed. {error:#}"),
        };
        cx.update(|_, cx| {
            if let Some(workspace) = workspace.upgrade() {
                notify(&workspace, message, cx);
            }
        })
        .log_err();
    })
    .detach();
}

fn still_open(
    workspace: &WeakEntity<Workspace>,
    view_id: EntityId,
    cx: &mut AsyncWindowContext,
) -> Result<bool> {
    cx.update(|_, cx| {
        workspace
            .upgrade()
            .is_some_and(|workspace| workspace.read(cx).pane_for_item_id(view_id).is_some())
    })
}

fn notify(workspace: &Entity<Workspace>, message: String, cx: &mut App) {
    workspace.update(cx, |workspace, cx| {
        workspace.show_toast(
            Toast::new(NotificationId::unique::<ExportToPDF>(), message),
            cx,
        );
    });
}

trait Backend: Send + Sync {
    fn check_before_save(&self, source: &Path) -> Result<()>;
    fn print(
        &self,
        html: String,
        executor: BackgroundExecutor,
    ) -> Pin<Box<dyn Future<Output = Result<PrintedPdf>> + Send + '_>>;
    fn replace(&self, source: &Path, target: &Path, bytes: &[u8]) -> Result<()>;
    fn open(&self, target: &Path) -> Result<()>;
}

fn write_and_open(
    backend: &dyn Backend,
    path: &Path,
    target: &Path,
    pdf: PrintedPdf,
) -> Result<Option<String>> {
    backend.replace(path, target, &pdf.bytes).with_context(|| {
        format!(
            "Could not replace {}. Close it in the reader and check write access",
            target.display()
        )
    })?;
    let missing = pdf.missing_images;
    let warning = (missing > 0).then(|| {
        format!(
            "PDF exported with {missing} missing image{}.",
            if missing == 1 { "" } else { "s" }
        )
    });
    if let Err(error) = backend.open(target) {
        let message = format!(
            "PDF saved to {} but the reader could not open it. {error:#}",
            target.display()
        );
        return Ok(Some(match warning {
            Some(warning) => format!("{warning} {message}"),
            None => message,
        }));
    }
    Ok(warning)
}

struct System;

impl Backend for System {
    fn check_before_save(&self, source: &Path) -> Result<()> {
        if source.try_exists()? {
            check_distinct_files(source, &source.with_extension("pdf"))?;
        }
        Ok(())
    }

    fn print(
        &self,
        html: String,
        executor: BackgroundExecutor,
    ) -> Pin<Box<dyn Future<Output = Result<PrintedPdf>> + Send + '_>> {
        Box::pin(browser::print(html, executor))
    }

    fn replace(&self, source: &Path, target: &Path, bytes: &[u8]) -> Result<()> {
        let directory = target.parent().context("Missing PDF directory")?;
        check_distinct_files(source, target)?;
        let mut temporary = tempfile::Builder::new()
            .prefix(".zed-pdf-")
            .tempfile_in(directory)?;
        temporary.write_all(bytes)?;
        temporary.as_file().sync_all()?;
        temporary.persist(target).map_err(|error| error.error)?;
        Ok(())
    }

    fn open(&self, target: &Path) -> Result<()> {
        // A shared worker may already belong to a multi-threaded COM apartment.
        let target = target.to_owned();
        std::thread::Builder::new()
            .name("PDF reader".into())
            .spawn(move || open_reader(&target))?
            .join()
            .map_err(|_| anyhow::anyhow!("The PDF reader launcher stopped unexpectedly"))?
    }
}

fn open_reader(target: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows::{
        Win32::UI::{
            Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
        core::{PCWSTR, w},
    };

    let path: Vec<u16> = target.as_os_str().encode_wide().chain([0]).collect();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("open"),
        lpFile: PCWSTR(path.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // The shell may invoke a COM extension. Keep the path alive through
    // synchronous activation and balance even a successful S_FALSE result.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
        let launched = ShellExecuteExW(&mut info);
        CoUninitialize();
        launched?;
    }
    Ok(())
}
