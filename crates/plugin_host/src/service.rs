use crate::{
    Host, Package, Plugins, Widget, document::Submission, process, view::Intent, view_key,
};
use anyhow::{Context as _, Result, bail, ensure};
use async_channel::Sender;
use collections::HashMap;
use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, Global, PromptButton, PromptLevel,
    TaskExt as _, WeakEntity, Window, WindowId,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use task::{RevealStrategy, SpawnInTerminal, TaskId};
use terminal::{TaskStatus, Terminal};
use terminal_view::{TerminalView, terminal_panel::TerminalPanel};
use util::ResultExt as _;
use workspace::Workspace;

#[derive(Default)]
pub(super) struct Services {
    entries: HashMap<(WindowId, Arc<str>), Entity<Instance>>,
    generation: u64,
}

impl Global for Services {}

impl Services {
    // A transient Workspace may be dropped while its window is still browsing another project.
    pub(super) fn close_window(cx: &mut App, window: WindowId) {
        let instances = cx
            .global::<Self>()
            .entries
            .iter()
            .filter(|((owner, _), _)| *owner == window)
            .map(|(_, instance)| instance.clone())
            .collect::<Vec<_>>();
        for instance in instances {
            instance.update(cx, |instance, _| {
                instance.next = None;
                instance.close("close").log_err();
                instance.commands.close();
            });
        }
    }
}

pub(super) struct Launch {
    pub host: WeakEntity<Host>,
    pub package: Arc<Package>,
    pub path: PathBuf,
    pub focus: bool,
    pub document: Option<Submission>,
    pub explicit: bool,
}

struct Reply {
    widget: WeakEntity<Widget>,
    generation: u64,
    epoch: u64,
    request: u64,
}

pub(super) struct Instance {
    pub owner: WeakEntity<Host>,
    workspace: WeakEntity<Workspace>,
    roots: Vec<Arc<Path>>,
    detached: bool,
    home: AnyWindowHandle,
    package: Arc<Package>,
    generation: u64,
    commands: Sender<Value>,
    pub status: Value,
    path: PathBuf,
    directory: PathBuf,
    ticket: Option<String>,
    pub terminal: Option<WeakEntity<Terminal>>,
    opening: bool,
    focus: bool,
    sequence: u64,
    requests: BTreeMap<u64, Reply>,
    submission: Option<(u64, Submission)>,
    closing: bool,
    stopped: bool,
    fatal: Option<String>,
    pub(super) asking: bool,
    next: Option<Launch>,
}

impl Instance {
    pub fn find(home: AnyWindowHandle, id: &str, cx: &App) -> Option<Entity<Self>> {
        cx.global::<Services>()
            .entries
            .get(&(home.window_id(), Arc::from(id)))
            .cloned()
    }

    fn start(
        launch: Launch,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<()> {
        let home = window.window_handle();
        let key = (home.window_id(), launch.package.id.clone());
        let roots = workspace
            .upgrade()
            .context("项目已关闭")?
            .read(cx)
            .root_paths(cx);
        ensure!(!roots.is_empty(), "缺少可见项目目录");
        let services = cx.global_mut::<Services>();
        ensure!(!services.entries.contains_key(&key), "此窗口已有服务");
        services.generation += 1;
        let generation = services.generation;
        let (commands, input) = async_channel::bounded(64);
        let (events, output) = async_channel::bounded(64);
        let directory = paths::data_dir()
            .join("plugin-services")
            .join(launch.package.id.as_ref())
            .join(uuid::Uuid::new_v4().to_string());
        let package = launch.package.clone();
        let worker = cx.background_spawn(process::run(
            package,
            directory.clone(),
            generation,
            input,
            events,
        ));
        let instance = cx.new(|cx: &mut Context<Self>| {
            cx.spawn(async move |instance, cx| {
                while let Ok(event) = output.recv().await {
                    instance.update(cx, |instance, cx| {
                        if let Err(error) = instance.event(event, cx) {
                            instance.error(error.to_string(), cx);
                        }
                    })?;
                }
                let result = worker.await;
                instance.update(cx, |instance, cx| instance.exited(result, cx))?;
                anyhow::Ok(())
            })
            .detach_and_log_err(cx);
            cx.on_app_quit(|instance, _| {
                instance.close("close").log_err();
                async {}
            })
            .detach();
            Self {
                owner: launch.host,
                workspace,
                roots,
                detached: false,
                home,
                package: launch.package,
                generation,
                commands,
                status: json!({"phase":"STARTING","idle":false,"busy":false}),
                path: launch.path,
                directory,
                ticket: None,
                terminal: None,
                opening: false,
                focus: launch.focus,
                sequence: 0,
                requests: BTreeMap::new(),
                submission: None,
                closing: false,
                stopped: false,
                fatal: None,
                asking: false,
                next: None,
            }
        });
        cx.global_mut::<Services>()
            .entries
            .insert(key, instance.clone());
        instance.update(cx, |instance, _| {
            instance.send(json!({"type":"start","path":instance.path}))?;
            if let Some(submission) = launch.document {
                instance.submit(submission)?;
            }
            Ok(())
        })
    }

    fn submit(&mut self, submission: Submission) -> Result<()> {
        ensure!(self.submission.is_none(), "已有代码在等待执行，未重复提交");
        self.sequence += 1;
        let request = self.sequence;
        self.send(json!({"type":"document","request":request,"data":submission.data}))?;
        self.submission = Some((request, submission));
        Ok(())
    }

    pub fn send(&self, message: Value) -> Result<()> {
        self.commands
            .try_send(message)
            .map_err(|_| anyhow::anyhow!("后台消息队列已满或服务已退出"))
    }

    fn error(&self, message: String, cx: &mut App) {
        let owner = self.owner.clone();
        cx.defer(move |cx| {
            if let Some(owner) = owner.upgrade() {
                owner.update(cx, |host, cx| host.report(&message, cx));
            }
        });
    }

    fn broadcast(&self, cx: &mut App) {
        let owner = self.owner.clone();
        let package = self.package.clone();
        let status = self.status.clone();
        cx.defer(move |cx| {
            if let Some(owner) = owner.upgrade() {
                owner.update(cx, |host, cx| {
                    for view in &package.manifest.views {
                        let key = view_key(&package.id, &view.id);
                        if let Some(slot) = host.slots.get(&key)
                            && slot.widget.read(cx).ready
                        {
                            slot.widget
                                .read(cx)
                                .post(json!({"api":1,"type":"status","payload":status}))
                                .log_err();
                        }
                    }
                });
            }
        });
    }

    fn event(&mut self, event: Value, cx: &mut Context<Self>) -> Result<()> {
        match event["type"].as_str() {
            Some("verify") => {
                let request = event["request"].as_u64().context("缺少文档请求编号")?;
                let result = (|| -> Result<()> {
                    ensure!(!self.closing, "会话正在结束");
                    let (_, submission) = self
                        .submission
                        .as_ref()
                        .filter(|(id, _)| *id == request)
                        .context("文档请求已失效")?;
                    let workspace = self.workspace.upgrade().context("项目已关闭")?;
                    let service = self
                        .package
                        .manifest
                        .service
                        .as_ref()
                        .context("未声明后台")?;
                    submission.verify(&workspace, service, cx)
                })();
                self.send(
                    json!({"type":"verified","request":request,"valid":result.is_ok(),
                    "message":result.err().map(|error|error.to_string())}),
                )?;
            }
            Some("document-end") => {
                if self
                    .submission
                    .as_ref()
                    .is_some_and(|(id, _)| event["request"] == *id)
                {
                    self.submission = None;
                }
            }
            Some("terminal") => {
                let ticket = event["ticket"].as_str().context("终端握手无效")?;
                ensure!(
                    ticket.len() <= 4096 && !ticket.contains('\0'),
                    "终端凭据无效"
                );
                self.ticket = Some(ticket.to_owned());
                self.schedule_terminal(cx);
            }
            Some("status") => {
                ensure!(event["data"]["phase"].is_string(), "无效后台状态");
                let status = &event["data"];
                if self.status["phase"] != status["phase"]
                    || self.status["version"] != status["version"]
                {
                    log::info!(
                        "插件 {} 代次 {} 状态 {} 快照 {} 目录版本 {} 进程 {}",
                        self.package.id,
                        self.generation,
                        status["phase"],
                        status["version"],
                        status["directoryRevision"],
                        status["pid"]
                    );
                }
                if self.status["phase"] != "OFFLINE" {
                    self.status = status.clone();
                    self.broadcast(cx);
                }
            }
            Some("response") => {
                let sequence = event["request"].as_u64().context("缺少响应编号")?;
                if let Some(reply) = self.requests.remove(&sequence) {
                    reply.deliver(&event["data"], &event["error"], cx)?;
                }
            }
            Some("open") if !self.closing => {
                let name = event["view"].as_str().context("缺少视图名")?;
                self.package.view(name)?;
                let key = view_key(&self.package.id, name);
                let owner = self.owner.clone();
                let home = self.home;
                cx.defer(move |cx| {
                    home.update(cx, |_, window, cx| {
                        owner
                            .update(cx, |host, cx| {
                                host.intent(&key, Intent::Open { focus: false }, window, cx)
                            })
                            .log_err();
                    })
                    .log_err();
                });
            }
            Some("failure") => {
                let message = event["message"].as_str().unwrap_or("后台操作失败");
                if event["fatal"] == true {
                    self.fatal = Some(message.to_owned());
                } else {
                    self.error(message.to_owned(), cx);
                }
            }
            Some("stopped") => self.stopped = true,
            Some("refused") => {
                self.closing = false;
                let message = event["message"].as_str().unwrap_or("后台拒绝切换");
                if let Some(next) = self.next.take() {
                    self.reject(next, message, cx);
                } else {
                    self.error(message.to_owned(), cx);
                }
            }
            Some("completed" | "open") => {}
            _ => bail!("未知服务消息"),
        }
        Ok(())
    }

    fn exited(&mut self, result: Result<()>, cx: &mut Context<Self>) {
        let normal = self.stopped && result.is_ok();
        self.status["phase"] = Value::from(if normal { "CLOSED" } else { "OFFLINE" });
        self.status["idle"] = Value::from(false);
        self.status["busy"] = Value::from(false);
        self.broadcast(cx);
        let failure = if let Some(cause) = self.fatal.take() {
            format!("{cause} 服务已断开，未完成的结果未知。请检查后手动重新连接。")
        } else if let Err(error) = result {
            format!("后台已退出，未完成的结果未知。{error:#}")
        } else {
            "后台意外断开，未完成的结果未知。请手动重新连接。".to_owned()
        };
        if !normal {
            self.error(failure.clone(), cx);
        }
        for (_, reply) in std::mem::take(&mut self.requests) {
            reply
                .deliver(&Value::Null, &Value::from("连接已关闭"), cx)
                .log_err();
        }
        let key = (self.home.window_id(), self.package.id.clone());
        cx.global_mut::<Services>().entries.remove(&key);
        let registry = cx.global::<Plugins>().0.clone();
        let owner = self.owner.clone();
        let home = self.home;
        let id = self.package.id.clone();
        let next = self.next.take();
        log::info!(
            "插件 {} 代次 {} 已退出，正常 {normal}",
            self.package.id,
            self.generation
        );
        cx.defer(move |cx| {
            if (!normal || next.is_none())
                && let Some(owner) = owner.upgrade()
            {
                owner.update(cx, |host, _| {
                    host.suppressed.insert(id.clone());
                });
            }
            registry.update(cx, |_, cx| cx.notify());
            if let Some(next) = next {
                if !normal {
                    next.host
                        .update(cx, |host, cx| host.report(failure, cx))
                        .log_err();
                    return;
                }
                home.update(cx, |_, window, cx| {
                    let target = next.host.clone();
                    target
                        .update(cx, |host, cx| {
                            if let Err(error) = host.resume(next, window, cx) {
                                host.report(error, cx);
                            }
                        })
                        .log_err();
                })
                .log_err();
            }
        });
    }

    fn schedule_terminal(&mut self, cx: &mut Context<Self>) {
        if self.closing || self.opening || self.ticket.is_none() {
            return;
        }
        self.opening = true;
        let package = self.package.clone();
        let directory = self.directory.clone();
        let home = self.home;
        cx.spawn(async move |instance, cx| {
            let result = async {
                cx.background_spawn(async move { package.confirm_service(&directory) })
                    .await?;
                for attempt in 0..120 {
                    let created = home.update(cx, |_, window, cx| {
                        instance.update(cx, |instance, cx| instance.create_terminal(window, cx))
                    })???;
                    match created {
                        TerminalAction::Attached => return anyhow::Ok(()),
                        TerminalAction::Create(task) => {
                            let terminal = task.await?;
                            instance
                                .update(cx, |instance, _| instance.terminal = Some(terminal))?;
                            return Ok(());
                        }
                        TerminalAction::Retry if attempt < 119 => {
                            cx.background_executor()
                                .timer(Duration::from_millis(100))
                                .await;
                        }
                        _ => bail!("内置终端面板尚未就绪，请重试"),
                    }
                }
                Ok(())
            }
            .await;
            instance.update(cx, |instance, cx| {
                instance.opening = false;
                instance.focus = false;
                if let Err(error) = result
                    && !instance.closing
                {
                    instance.error(error.to_string(), cx);
                }
            })?;
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
    }

    fn create_terminal(&mut self, window: &mut Window, cx: &mut App) -> Result<TerminalAction> {
        let workspace = self.workspace.upgrade().context("项目已关闭")?;
        if self.closing || !workspace.read(cx).owns_window_chrome() {
            return Ok(TerminalAction::Attached);
        }
        let Some(panel) = workspace.read(cx).panel::<TerminalPanel>(cx) else {
            return Ok(TerminalAction::Retry);
        };
        let focus = self.focus
            && !workspace.update(cx, |workspace, cx| workspace.has_active_modal(window, cx));
        if let Some(terminal) = self.terminal.as_ref().and_then(WeakEntity::upgrade)
            && terminal
                .read(cx)
                .task()
                .is_some_and(|task| task.status == TaskStatus::Running)
        {
            let found = panel.read(cx).panes().into_iter().find_map(|pane| {
                let index = pane.read(cx).items().position(|item| {
                    item.downcast::<TerminalView>()
                        .is_some_and(|view| view.read(cx).terminal() == &terminal)
                })?;
                Some((pane.clone(), index))
            });
            if let Some((pane, index)) = found {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_panel::<TerminalPanel>(window, cx);
                });
                pane.update(cx, |pane, cx| {
                    pane.activate_item(index, focus, focus, window, cx)
                });
                return Ok(TerminalAction::Attached);
            }
        }

        let config = self.package.manifest.service.as_ref().context("没有后台")?;
        let client = config.terminal.as_ref().context("没有授权终端")?;
        let ticket = self.ticket.as_ref().context("后台尚未提供终端凭据")?;
        let reveal = if focus {
            RevealStrategy::Always
        } else {
            RevealStrategy::NoFocus
        };
        let task = SpawnInTerminal {
            id: TaskId(format!("plugin/{}/{}", self.package.id, self.generation)),
            label: config.language.clone(),
            full_label: self.package.name.clone(),
            cwd: Some(self.directory.clone()),
            command: Some(config.program.clone()),
            args: vec!["--".to_owned(), format!("package/{client}")],
            env: [
                ("ZED_PLUGIN_TERMINAL".to_owned(), ticket.clone()),
                ("NODE_OPTIONS".to_owned(), String::new()),
                ("NODE_PATH".to_owned(), String::new()),
            ]
            .into_iter()
            .collect(),
            use_new_terminal: true,
            allow_concurrent_runs: true,
            reveal,
            show_command: false,
            show_summary: false,
            show_rerun: false,
            ..Default::default()
        };
        Ok(TerminalAction::Create(panel.update(cx, |panel, cx| {
            panel.add_terminal_client(task, reveal, window, cx)
        })))
    }

    pub fn close(&mut self, mode: &str) -> Result<()> {
        if !self.closing {
            self.send(json!({"type":"stop","mode":mode}))?;
            self.closing = true;
        }
        Ok(())
    }

    fn reject(&self, next: Launch, message: &str, cx: &mut App) {
        let id = next.package.id.clone();
        let message = message.to_owned();
        cx.defer(move |cx| {
            next.host
                .update(cx, |host, cx| {
                    host.suppressed.insert(id);
                    if !message.is_empty() {
                        host.report(message, cx);
                    }
                })
                .log_err();
        });
    }

    fn transfer(
        &mut self,
        next: Launch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if self
            .next
            .as_ref()
            .is_some_and(|pending| pending.host != next.host || pending.document.is_some())
        {
            bail!("已有项目在等待切换，请稍后重试");
        }
        self.next = Some(next);
        if self.closing || self.asking {
            return Ok(());
        }
        if self.status["busy"] != true {
            return self.close("idle");
        }
        let previous = self
            .roots
            .first()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "原项目".to_owned());
        let prompt = format!(
            "{} 的 {} 会话仍在计算，是否切换项目？",
            previous, self.package.name
        );
        let choice = window.prompt(
            PromptLevel::Warning,
            &prompt,
            Some("中断并切换会结束原会话，未另存的变量将丢失。"),
            &[
                PromptButton::cancel("保留原会话"),
                PromptButton::new("中断并切换"),
            ],
            cx,
        );
        self.asking = true;
        cx.spawn(async move |instance, cx| {
            let interrupt = matches!(choice.await, Ok(1));
            instance.update(cx, |instance, cx| {
                instance.asking = false;
                if let Some(next) = instance.next.take() {
                    let still_active = next
                        .host
                        .upgrade()
                        .and_then(|host| host.read(cx).workspace.upgrade())
                        .is_some_and(|workspace| workspace.read(cx).owns_window_chrome());
                    if interrupt && still_active {
                        instance.next = Some(next);
                        instance.close("interrupt")?;
                    } else {
                        instance.reject(next, "", cx);
                    }
                }
                anyhow::Ok(())
            })??;
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
        Ok(())
    }

    pub fn request(
        &mut self,
        widget: Entity<Widget>,
        payload: &Value,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            !self.closing && self.requests.len() < 32,
            "请求队列已满或服务正在关闭"
        );
        let request = payload["request"].as_u64().context("无效请求编号")?;
        let method = payload["method"].as_str().context("没有业务请求类型")?;
        let view = widget.read(cx);
        ensure!(
            view.definition
                .requests
                .iter()
                .any(|allowed| allowed == method),
            "视图没有此请求权限"
        );
        ensure!(
            view.package.digest == self.package.digest,
            "服务仍在使用旧版本"
        );
        self.sequence += 1;
        let sequence = self.sequence;
        self.send(json!({"type":"request","request":sequence,"method":method,"view":view.definition.id,"payload":payload["data"]}))?;
        self.requests.insert(
            sequence,
            Reply {
                widget: widget.downgrade(),
                generation: view.generation,
                epoch: view.epoch,
                request,
            },
        );
        cx.spawn(async move |instance, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(35))
                .await;
            if let Some(instance) = instance.upgrade() {
                instance.update(cx, |instance, cx| {
                    if let Some(reply) = instance.requests.remove(&sequence) {
                        reply
                            .deliver(&Value::Null, &Value::from("读取超时"), cx)
                            .log_err();
                    }
                });
            }
        })
        .detach();
        Ok(())
    }
}

enum TerminalAction {
    Retry,
    Attached,
    Create(gpui::Task<Result<WeakEntity<Terminal>>>),
}

impl Reply {
    fn deliver(&self, data: &Value, error: &Value, cx: &App) -> Result<()> {
        if let Some(widget) = self.widget.upgrade() {
            let widget = widget.read(cx);
            if widget.ready
                && widget.open
                && widget.epoch == self.epoch
                && widget.generation == self.generation
            {
                widget.post(json!({"api":1,"type":"response","request":self.request,"payload":data,"error":error}))?;
            }
        }
        Ok(())
    }
}

impl Host {
    pub(super) fn owned(&self, id: &str, cx: &Context<Self>) -> Option<Entity<Instance>> {
        Instance::find(self.home, id, cx)
            .filter(|service| service.read(cx).owner.entity_id() == cx.entity_id())
    }

    pub(super) fn detach_services(&self, cx: &mut Context<Self>) {
        for package in self.packages.values() {
            if let Some(instance) = self.owned(&package.id, cx) {
                instance.update(cx, |instance, _| {
                    instance.detached = true;
                    instance.submission = None;
                    instance.requests.clear();
                });
            }
        }
    }

    pub(super) fn ensure(
        &mut self,
        launch: Launch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let id = launch.package.id.clone();
        if !launch.explicit && self.suppressed.contains(&id) {
            return Ok(());
        }
        self.suppressed.remove(&id);
        if let Some(instance) = Instance::find(self.home, &id, cx) {
            let owner = cx.entity_id();
            instance.update(cx, |instance, cx| {
                if instance.owner.entity_id() != owner {
                    let roots = self
                        .workspace
                        .upgrade()
                        .context("项目已关闭")?
                        .read(cx)
                        .root_paths(cx);
                    if (instance.detached || instance.workspace.upgrade().is_none())
                        && instance.roots == roots
                        && instance.package.digest == launch.package.digest
                        && !instance.closing
                    {
                        instance.workspace = self.workspace.clone();
                        instance.owner = launch.host.clone();
                        instance.terminal = None;
                        instance.broadcast(cx);
                    } else {
                        return instance.transfer(launch, window, cx);
                    }
                }
                instance.detached = false;
                ensure!(!instance.closing, "旧会话正在结束，请稍后重试");
                if instance.path != launch.path || instance.status["problem"].is_string() {
                    instance.path = launch.path;
                    instance.send(json!({"type":"activate","path":instance.path}))?;
                }
                instance.focus |= launch.focus;
                instance.schedule_terminal(cx);
                if let Some(submission) = launch.document {
                    instance.submit(submission)?;
                }
                Ok(())
            })
        } else {
            Instance::start(launch, self.workspace.clone(), window, cx)
        }
    }

    pub(super) fn reconnect(&self, id: &str, cx: &mut Context<Self>) -> bool {
        if let Some(instance) = self.owned(id, cx) {
            instance.update(cx, |instance, cx| {
                instance.focus = true;
                instance.schedule_terminal(cx);
            });
            true
        } else {
            false
        }
    }
}
