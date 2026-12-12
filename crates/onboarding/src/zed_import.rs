use anyhow::{Context as _, Result};
use db::kvp::KeyValueStore;
use gpui::{App, AppContext as _, Context, TaskExt as _, WeakEntity};
use settings::zed_import::{FileStatus, ZedImport};
use std::cell::Cell;
use workspace::{
    Toast, Workspace,
    notifications::{NotificationId, simple_message_notification::MessageNotification},
};

const DECISION: &str = "zed-math-settings-import";

pub(super) fn init(cx: &mut App) {
    // A file opened on the first launch can bypass the onboarding page entirely.
    let started = Cell::new(false);
    cx.observe_new(move |workspace: &mut Workspace, window, cx| {
        if window.is_some() && !workspace.app_state().fs.is_fake() && !started.replace(true) {
            Step::Detect.start(cx.weak_entity(), cx);
        }
    })
    .detach();
}

#[derive(Clone, Copy)]
enum Step {
    Detect,
    Import,
    Skip,
}

enum Notice {
    None,
    Offer(String),
    Imported(String),
}

impl Step {
    fn start(self, workspace: WeakEntity<Workspace>, cx: &mut App) {
        let store = KeyValueStore::global(cx);
        let task = cx.background_spawn(self.run(store));
        cx.spawn(async move |cx| {
            let result = task.await;
            workspace.update(cx, |workspace, cx| match result {
                Ok(Notice::None) => {}
                Ok(Notice::Imported(message)) => workspace.show_toast(
                    Toast::new(NotificationId::unique::<Notice>(), message).autohide(),
                    cx,
                ),
                Ok(Notice::Offer(message)) => Step::Import.prompt(workspace, message, "Import", cx),
                Err(error) => self.prompt(workspace, format!("{error:#}"), "Retry", cx),
            })
        })
        .detach_and_log_err(cx);
    }

    async fn run(self, store: KeyValueStore) -> Result<Notice> {
        let (decision, notice) = match self {
            Step::Detect => {
                if store.read_kvp(DECISION)?.is_some() {
                    return Ok(Notice::None);
                }
                let import = ZedImport::current();
                if import.available().context("Unable to check Zed settings")? {
                    return Ok(Notice::Offer(format!(
                        "Copy settings.json and keymap.json from {} into Zed Math? Existing files will be kept. Later changes won’t sync between editors.",
                        import.source().display()
                    )));
                }
                ("unavailable", Notice::None)
            }
            Step::Import => {
                let mut failed = false;
                let messages = ZedImport::current()
                    .import()
                    .map(|(name, result)| match result {
                        Ok(FileStatus::Imported) => format!("Imported {name}"),
                        Ok(FileStatus::AlreadyExists) => format!("Kept existing {name}"),
                        Ok(FileStatus::Missing) => format!("Zed has no {name}"),
                        Err(error) => {
                            failed = true;
                            format!("Couldn’t copy {name}. {error}")
                        }
                    });
                let message = messages.join("\n");
                if failed {
                    anyhow::bail!(message);
                }
                ("imported", Notice::Imported(message))
            }
            Step::Skip => ("skipped", Notice::None),
        };
        store
            .write_kvp(DECISION.into(), decision.into())
            .await
            .context("Unable to save the import choice")?;
        Ok(notice)
    }

    fn prompt(
        self,
        workspace: &mut Workspace,
        message: String,
        action: &'static str,
        cx: &mut Context<Workspace>,
    ) {
        workspace.show_notification(NotificationId::unique::<Step>(), cx, |cx| {
            let workspace = cx.weak_entity();
            cx.new(|cx| {
                let notification = MessageNotification::new(message, cx)
                    .with_title("Import from Zed")
                    .show_suppress_button(false)
                    .primary_message(action)
                    .primary_on_click({
                        let workspace = workspace.clone();
                        move |_, cx| self.start(workspace.clone(), cx)
                    });
                if matches!(self, Step::Skip) {
                    notification
                } else {
                    notification
                        .show_close_button(false)
                        .secondary_message("Skip")
                        .secondary_on_click(move |_, cx| Step::Skip.start(workspace.clone(), cx))
                }
            })
        });
    }
}
