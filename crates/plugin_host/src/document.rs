use crate::{Host, Package, Plugins, service::Launch, view::Intent, view_key};
use anyhow::{Context as _, Result, ensure};
use editor::Editor;
use extension::plugin::{CommandTarget, Service};
use gpui::{
    Action, App, AppContext as _, Context, Entity, SharedString, TaskExt as _, WeakEntity, Window,
};
use language::{Buffer, BufferEvent};
use project::trusted_worktrees::{TrustedWorktrees, TrustedWorktreesEvent};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use util::ResultExt as _;
use workspace::{Event, MultiWorkspace, MultiWorkspaceEvent, Pane, Workspace, pane::SaveIntent};

#[derive(PartialEq, Clone, Debug, Deserialize, JsonSchema, Action)]
#[action(namespace = plugin)]
#[serde(deny_unknown_fields)]
pub struct RunCommand {
    pub plugin: String,
    pub command: String,
}

pub(super) fn commands(
    workspace: &WeakEntity<Workspace>,
    cx: &App,
) -> Vec<(SharedString, Box<dyn Action>)> {
    let mut result = Vec::new();
    if workspace.upgrade().is_none() {
        return result;
    }
    for package in cx.global::<Plugins>().0.read(cx).packages.values() {
        for command in &package.manifest.commands {
            let action: Box<dyn Action> = Box::new(RunCommand {
                plugin: package.id.to_string(),
                command: command.id.clone(),
            });
            result.push((SharedString::from(command.label.clone()), action));
        }
    }
    result
}

fn matches(buffer: &Buffer, service: &Service, cx: &App) -> bool {
    if buffer
        .language()
        .is_none_or(|language| language.name().as_ref() != service.language)
    {
        return false;
    }
    if let Some(file) = buffer.file()
        && file.file_system_abs_path(cx).is_none_or(|path| {
            !path
                .extension()
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case(&service.suffix))
        })
    {
        return false;
    }
    if !service.exclude_line_prefixes.is_empty() {
        let first_lines: String = buffer.chars_at(0).take(8192).collect();
        if first_lines.lines().any(|line| {
            service
                .exclude_line_prefixes
                .iter()
                .any(|prefix| line.trim_start().starts_with(prefix))
        }) {
            return false;
        }
    }
    true
}

fn document(workspace: &Entity<Workspace>, cx: &App) -> Option<(Entity<Editor>, Entity<Buffer>)> {
    let workspace = workspace.read(cx);
    if !workspace.owns_window_chrome() {
        return None;
    }
    let editor = workspace.active_item_as::<Editor>(cx)?;
    let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
    Some((editor, buffer))
}

fn trusted(
    workspace: &Entity<Workspace>,
    buffer: &Entity<Buffer>,
    cx: &mut App,
) -> Result<PathBuf> {
    let file = buffer.read(cx).file().context("请先保存文件")?;
    ensure!(file.disk_state().exists(), "文件未保存或已被删除");
    let path = file.file_system_abs_path(cx).context("请打开本地文件")?;
    let worktree = file.worktree_id(cx);
    let project = workspace.read(cx).project().read(cx);
    let store = project.worktree_store();
    ensure!(
        project.is_local()
            && project
                .worktree_for_id(worktree, cx)
                .is_some_and(|tree| tree.read(cx).is_visible()),
        "文件不属于可见的本地项目"
    );
    let trusted = TrustedWorktrees::try_get_global(cx)
        .is_some_and(|trust| trust.update(cx, |trust, cx| trust.can_trust(&store, worktree, cx)));
    ensure!(trusted, "当前项目尚未受信任，未启动服务");
    Ok(path)
}

#[derive(PartialEq)]
struct Selection {
    start: usize,
    end: usize,
    cursor: usize,
    count: usize,
}

fn selection(editor: &Entity<Editor>, buffer: &Entity<Buffer>, cx: &mut App) -> Selection {
    editor.update(cx, |editor, cx| {
        let snapshot = editor.display_snapshot(cx);
        let selection = editor.selections.newest::<language::Point>(&snapshot);
        let buffer = buffer.read(cx);
        Selection {
            start: buffer.point_to_offset(selection.start),
            end: buffer.point_to_offset(selection.end),
            cursor: buffer.point_to_offset(selection.head()),
            count: editor.selections.count(),
        }
    })
}

pub(super) struct Submission {
    editor: WeakEntity<Editor>,
    buffer: WeakEntity<Buffer>,
    selection: Selection,
    pub data: Value,
}

impl Submission {
    pub(super) fn verify(
        &self,
        workspace: &Entity<Workspace>,
        service: &Service,
        cx: &mut App,
    ) -> Result<()> {
        let (editor, buffer) = document(workspace, cx).context("活动项目或文档已关闭")?;
        ensure!(
            self.editor.entity_id() == editor.entity_id()
                && self.buffer.entity_id() == buffer.entity_id(),
            "活动文档已改变"
        );
        let path = trusted(workspace, &buffer, cx)?;
        let source = buffer.read(cx);
        ensure!(
            matches(source, service, cx) && self.data["path"] == json!(path),
            "文件或语言已改变"
        );
        ensure!(
            !source.is_dirty()
                && !source.has_conflict()
                && !source.read_only()
                && !editor.read(cx).read_only(cx)
                && self.data["text"] == source.text(),
            "等待期间文档已修改"
        );
        ensure!(
            self.selection == selection(&editor, &buffer, cx),
            "等待期间选区或光标已改变"
        );
        Ok(())
    }
}

impl Host {
    pub(super) fn observe_documents(
        host: Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let workspace = cx.entity();
        host.update(cx, |_, cx| {
            cx.subscribe_in(&workspace, window, |host, _, event, window, cx| {
                if matches!(
                    event,
                    Event::ActiveItemChanged
                        | Event::ItemAdded { .. }
                        | Event::Activate
                        | Event::UserSavedItem { .. }
                ) {
                    host.schedule_activation(window, cx);
                }
            })
            .detach();
            if let Some(trust) = TrustedWorktrees::try_get_global(cx) {
                cx.subscribe_in(&trust, window, |host, _, event, window, cx| {
                    if matches!(event, TrustedWorktreesEvent::Trusted(..)) {
                        host.schedule_activation(window, cx);
                    }
                })
                .detach();
            }
            cx.defer_in(window, |_, window, cx| {
                if let Some(multi) = window.root::<MultiWorkspace>().flatten() {
                    cx.subscribe_in(&multi, window, |host, _, event, window, cx| {
                        if matches!(event, MultiWorkspaceEvent::WorkspaceRemoved(id) if *id==host.workspace.entity_id()) {
                            host.detach_services(cx);
                        }
                        if matches!(event, MultiWorkspaceEvent::ActiveWorkspaceChanged { .. }) {
                            host.active_file = None;
                            host.schedule_activation(window, cx);
                        }
                    })
                    .detach();
                }
            });
        });
    }

    pub(super) fn schedule_activation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self
            .packages
            .values()
            .any(|package| package.manifest.service.is_some())
        {
            return;
        }
        self.activation += 1;
        let revision = self.activation;
        cx.spawn_in(window, async move |host, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(135))
                .await;
            host.update_in(cx, |host, window, cx| {
                if host.activation == revision && !host.saving {
                    host.activate(window, cx);
                }
            })
            .log_err();
        })
        .detach();
    }

    fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        self.buffer_watch = None;
        let Some((editor, buffer)) = document(&workspace, cx) else {
            self.active_file = None;
            return;
        };
        self.buffer_watch = Some(
            cx.subscribe_in(&buffer, window, |host, _, event, window, cx| {
                if matches!(
                    event,
                    BufferEvent::LanguageChanged(_) | BufferEvent::FileHandleChanged
                ) {
                    host.schedule_activation(window, cx);
                }
            }),
        );
        let packages = self
            .packages
            .values()
            .filter(|package| {
                package
                    .manifest
                    .service
                    .as_ref()
                    .is_some_and(|service| matches(buffer.read(cx), service, cx))
            })
            .cloned()
            .collect::<Vec<_>>();
        if packages.is_empty() {
            self.active_file = None;
            return;
        }
        let Ok(path) = trusted(&workspace, &buffer, cx) else {
            self.active_file = None;
            return;
        };
        let identity = (editor.entity_id(), path.clone());
        if self.active_file.as_ref() == Some(&identity) {
            return;
        }
        self.active_file = Some(identity);
        for package in packages {
            let launch = Launch {
                host: cx.weak_entity(),
                package,
                path: path.clone(),
                focus: false,
                document: None,
                explicit: false,
            };
            if let Err(error) = self.ensure(launch, window, cx) {
                self.report(error, cx);
            }
        }
    }

    pub(super) fn resume(
        &mut self,
        launch: Launch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let workspace = self.workspace.upgrade().context("目标项目已关闭")?;
        let (_, buffer) = document(&workspace, cx).context("活动项目或文件已改变，请重试")?;
        let path = trusted(&workspace, &buffer, cx)?;
        ensure!(
            self.packages
                .get(&launch.package.id)
                .is_some_and(|package| package.digest == launch.package.digest),
            "等待切换期间插件包已改变"
        );
        let service = launch
            .package
            .manifest
            .service
            .as_ref()
            .context("未声明服务")?;
        ensure!(
            path == launch.path && matches(buffer.read(cx), service, cx),
            "文件已改变，已取消执行"
        );
        if let Some(submission) = launch.document.as_ref() {
            submission.verify(&workspace, service, cx)?;
        }
        self.ensure(launch, window, cx)
    }

    pub(super) fn command(
        &mut self,
        request: &RunCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.dispatch(request, window, cx) {
            self.command_error(&request.plugin, error, cx);
        }
    }

    fn command_error(&self, id: &str, error: anyhow::Error, cx: &mut Context<Self>) {
        if let Some(instance) = self.owned(id, cx) {
            instance
                .read(cx)
                .send(json!({"type":"note","message":format!("{error:#}")}))
                .log_err();
        }
        self.report(error, cx);
    }

    fn dispatch(
        &mut self,
        request: &RunCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let package = self
            .packages
            .get(request.plugin.as_str())
            .context("插件未加载")?
            .clone();
        let command = package
            .manifest
            .commands
            .iter()
            .find(|command| command.id == request.command)
            .context("命令未注册")?;
        match command.target {
            CommandTarget::View => {
                let key = view_key(
                    &package.id,
                    command.view.as_deref().context("缺少视图编号")?,
                );
                self.handle(&key, Intent::Open { focus: true }, window, cx)?;
            }
            CommandTarget::Terminal => {
                if self.reconnect(&package.id, cx) {
                    return Ok(());
                }
                let workspace = self.workspace.upgrade().context("项目已关闭")?;
                let (_, buffer) = document(&workspace, cx).context("请先打开对应文件")?;
                let path = trusted(&workspace, &buffer, cx)?;
                self.resume(
                    Launch {
                        host: cx.weak_entity(),
                        package,
                        path,
                        focus: true,
                        document: None,
                        explicit: true,
                    },
                    window,
                    cx,
                )?;
            }
            CommandTarget::Stop | CommandTarget::Interrupt => {
                let instance = self
                    .owned(&package.id, cx)
                    .context("此项目没有已启动的会话")?;
                if command.target == CommandTarget::Stop {
                    instance.update(cx, |instance, _| instance.close("interrupt"))?;
                } else {
                    instance.read(cx).send(json!({"type":"interrupt"}))?;
                }
            }
            CommandTarget::Document => {
                self.run_document(package, request.command.clone(), window, cx)?
            }
        }
        Ok(())
    }

    fn run_document(
        &mut self,
        package: Arc<Package>,
        command: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(!self.saving, "正在等待上一次保存");
        let workspace = self.workspace.upgrade().context("项目已关闭")?;
        let (editor, buffer) = document(&workspace, cx).context("请先激活源文件")?;
        let service = package.manifest.service.as_ref().context("未声明服务")?;
        ensure!(
            matches(buffer.read(cx), service, cx),
            "请激活对应语言的本地文件"
        );
        ensure!(
            !editor.read(cx).read_only(cx)
                && !buffer.read(cx).read_only()
                && !buffer.read(cx).has_conflict(),
            "只读或磁盘冲突，已取消运行"
        );
        ensure!(buffer.read(cx).len() <= 4 * 1024 * 1024, "源文件超过 4 MiB");
        let before = buffer.read(cx).text();
        let original = buffer
            .read(cx)
            .file()
            .and_then(|file| file.file_system_abs_path(cx));
        let on_disk = buffer
            .read(cx)
            .file()
            .is_some_and(|file| file.disk_state().exists());
        if on_disk {
            trusted(&workspace, &buffer, cx)?;
        }
        let selection_before = selection(&editor, &buffer, cx);
        let version = buffer.read(cx).version();
        let pane = workspace.read(cx).active_pane().clone();
        let project = workspace.read(cx).project().clone();
        let item = pane.read(cx).active_item().context("没有活动文件")?;
        ensure!(item.item_id() == editor.entity_id(), "无法确认活动编辑器");
        self.saving = true;
        let id = package.id.clone();
        cx.spawn_in(window, async move |host, cx| {
            let saved = async {
                if on_disk && let Some(path) = original.clone() {
                    let metadata = cx
                        .background_spawn(async move { std::fs::metadata(path) })
                        .await?;
                    ensure!(
                        metadata.is_file() && !metadata.permissions().readonly(),
                        "磁盘文件只读或无效"
                    );
                }
                let unchanged = cx.update(|_, cx| {
                    document(&workspace, cx).is_some_and(|(active, current)| {
                        active == editor
                            && current == buffer
                            && buffer.read(cx).version() == version
                            && !buffer.read(cx).has_conflict()
                            && !buffer.read(cx).read_only()
                            && !editor.read(cx).read_only(cx)
                    })
                })?;
                ensure!(unchanged, "活动文件或内容已改变");
                Pane::save_item(project, pane, item.as_ref(), SaveIntent::Save, cx).await
            }
            .await;
            host.update_in(cx, |host, window, cx| {
                host.saving = false;
                let submit = || -> Result<()> {
                    ensure!(saved.context("保存失败，未执行")?, "已取消保存，未执行");
                    let (active, current) =
                        document(&workspace, cx).context("保存期间活动文件已关闭")?;
                    ensure!(
                        editor == active && buffer == current,
                        "保存期间已切换文件，未执行"
                    );
                    let path = trusted(&workspace, &buffer, cx)?;
                    ensure!(
                        original.as_ref().is_none_or(|original| original == &path),
                        "文件已改名，未执行"
                    );
                    let source = buffer.read(cx);
                    ensure!(
                        !source.is_dirty()
                            && !source.has_conflict()
                            && !source.read_only()
                            && !editor.read(cx).read_only(cx),
                        "保存尚未确认，未执行"
                    );
                    let text = source.text();
                    // A formatter may append a final newline without changing any selected bytes.
                    let unchanged = text == before && version == source.version();
                    let final_newline = text.strip_suffix('\n') == Some(&before);
                    let range = selection(&editor, &buffer, cx);
                    ensure!(
                        range == selection_before && (unchanged || final_newline),
                        "保存时内容或选区已改变，请核对后再次运行"
                    );
                    let data = json!({
                        "command": command, "path": path, "text": text,
                        "start": range.start, "end": range.end,
                        "cursor": range.cursor, "selections": range.count,
                    });
                    ensure!(
                        serde_json::to_vec(&data)?.len() < 8 * 1024 * 1024 - 256,
                        "保存内容编码后超过传输上限，未执行"
                    );
                    host.active_file = Some((editor.entity_id(), path.clone()));
                    let submission = Submission {
                        editor: editor.downgrade(),
                        buffer: buffer.downgrade(),
                        selection: range,
                        data,
                    };
                    host.resume(
                        Launch {
                            host: cx.weak_entity(),
                            package,
                            path,
                            focus: false,
                            document: Some(submission),
                            explicit: true,
                        },
                        window,
                        cx,
                    )
                };
                if let Err(error) = submit() {
                    host.command_error(&id, error, cx);
                }
                host.schedule_activation(window, cx);
            })?;
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
        Ok(())
    }
}
