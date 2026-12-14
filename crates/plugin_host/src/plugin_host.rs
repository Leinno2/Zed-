mod document;
mod package;
#[cfg(feature = "probe")]
mod probe;
mod process;
mod service;
mod view;

use anyhow::{Context as _, Result, bail, ensure};
use document::RunCommand;
use extension::{
    ExtensionHostProxy, ExtensionManifest, PluginProxy,
    plugin::{Placement, Side},
};
use gpui::{
    Action, AnyWindowHandle, App, Bounds, Context, Entity, EntityId, Global, SharedString,
    WeakEntity, Window, WindowBounds, WindowHandle, WindowOptions, prelude::*, px, size,
};
use package::Package;
use plugin_ui::Message;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use service::Services;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};
use util::ResultExt as _;
use view::{Container, Intent, Layout, Link, Slot, Target, Widget};
use workspace::{Toast, Workspace, notifications::NotificationId};

#[derive(PartialEq, Clone, Debug, Deserialize, JsonSchema, Action)]
#[action(namespace = plugin)]
#[serde(deny_unknown_fields)]
pub struct OpenView {
    pub plugin: String,
    pub view: String,
}

struct Plugins(Entity<Registry>);

impl Global for Plugins {}

#[derive(Default)]
struct Registry {
    packages: BTreeMap<Arc<str>, Arc<Package>>,
    revisions: BTreeMap<Arc<str>, u64>,
    errors: BTreeMap<Arc<str>, String>,
}

pub fn init(proxy: &ExtensionHostProxy, cx: &mut App) {
    let registry = cx.new(|_| Registry::default());
    cx.set_global(Plugins(registry));
    cx.set_global(Services::default());
    cx.on_window_closed(Services::close_window).detach();
    cx.set_global(command_palette_hooks::WorkspaceCommands(document::commands));
    proxy.register_plugin_proxy(Loader);
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        if let Some(window) = window
            && workspace.project().read(cx).is_local()
        {
            Host::register(workspace, window, cx);
        }
    })
    .detach();
}
struct Loader;

impl PluginProxy for Loader {
    fn update(
        &self,
        id: Arc<str>,
        directory: PathBuf,
        manifest: Option<Arc<ExtensionManifest>>,
        cx: &mut App,
    ) {
        let registry = cx.global::<Plugins>().0.clone();
        registry.update(cx, |registry, cx| {
            registry.reload(id, directory, manifest, cx)
        });
    }
}

impl Registry {
    fn reload(
        &mut self,
        id: Arc<str>,
        directory: PathBuf,
        manifest: Option<Arc<ExtensionManifest>>,
        cx: &mut Context<Self>,
    ) {
        let revision = self.revisions.entry(id.clone()).or_default();
        *revision += 1;
        let revision = *revision;
        cx.spawn(async move |registry, cx| {
            let result = cx
                .background_spawn(async move {
                    match manifest {
                        Some(manifest) if manifest.zed_math.is_some() => {
                            Package::load(directory, &manifest, &package::grants())
                                .map(Arc::new)
                                .map(Some)
                        }
                        None if directory.try_exists()? => {
                            anyhow::bail!("插件清单有误，保留上次加载的版本")
                        }
                        _ => Ok(None),
                    }
                })
                .await;
            registry.update(cx, |registry, cx| {
                if registry.revisions.get(&id) != Some(&revision) {
                    return;
                }
                registry.errors.remove(&id);
                match result {
                    Ok(Some(package)) => {
                        if registry
                            .packages
                            .get(&id)
                            .is_some_and(|previous| previous.digest == package.digest)
                        {
                            return;
                        }
                        log::info!("已加载插件 {} {}", package.id, package.version);
                        registry.packages.insert(id, package);
                    }
                    Ok(None) => {
                        registry.packages.remove(&id);
                        log::info!("已卸载插件 {id}");
                    }
                    Err(error) => {
                        log::error!("无法加载插件 {id}: {error:#}");
                        registry
                            .errors
                            .insert(id.clone(), format!("{id} 加载失败，{error:#}"));
                    }
                }
                cx.notify();
            })?;
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
    }
}

struct MoveTarget {
    layout: Layout,
    popup: Option<WindowHandle<Container>>,
    generation: Option<u64>,
    focus: bool,
}

struct Host {
    workspace: WeakEntity<Workspace>,
    home: AnyWindowHandle,
    packages: BTreeMap<Arc<str>, Arc<Package>>,
    slots: BTreeMap<SharedString, Slot>,
    sequence: u64,
    activation: u64,
    active_file: Option<(EntityId, PathBuf)>,
    buffer_watch: Option<gpui::Subscription>,
    suppressed: std::collections::BTreeSet<Arc<str>>,
    saving: bool,
}

fn view_key(plugin: &str, view: &str) -> SharedString {
    format!("plugin/{plugin}/{view}").into()
}

impl Host {
    fn register(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        let registry = cx.global::<Plugins>().0.clone();
        let owner = cx.weak_entity();
        let host = cx.new(|cx: &mut Context<Self>| {
            cx.observe_in(&registry, window, |host, registry, window, cx| {
                host.reconcile(registry, window, cx);
            })
            .detach();
            cx.defer_in(window, move |host, window, cx| {
                host.reconcile(registry, window, cx)
            });
            Self {
                workspace: owner,
                home: window.window_handle(),
                packages: BTreeMap::new(),
                slots: BTreeMap::new(),
                sequence: 0,
                activation: 0,
                active_file: None,
                buffer_watch: None,
                suppressed: Default::default(),
                saving: false,
            }
        });
        Self::observe_documents(host.clone(), window, cx);
        let weak = host.downgrade();
        workspace.register_action(move |_, request: &RunCommand, window, cx| {
            let weak = weak.clone();
            let request = request.clone();
            window.defer(cx, move |window, cx| {
                weak.update(cx, |host, cx| host.command(&request, window, cx))
                    .log_err();
            });
        });
        #[cfg(feature = "probe")]
        probe::start(host.downgrade(), cx);
        let weak = host.downgrade();
        workspace.register_action(move |_, request: &OpenView, window, cx| {
            let weak = weak.clone();
            let key = view_key(&request.plugin, &request.view);
            window.defer(cx, move |window, cx| {
                weak.update(cx, |host, cx| {
                    host.intent(&key, Intent::Open { focus: true }, window, cx)
                })
                .log_err();
            });
        });
        cx.on_release(move |_, cx| {
            host.update(cx, |host, cx| {
                for slot in host.slots.values_mut() {
                    slot.widget.update(cx, |widget, cx| widget.reset(cx));
                    if let Some(Target::Window(target)) = slot.target.take() {
                        cx.defer(move |cx| {
                            target
                                .update(cx, |_, window, _| window.remove_window())
                                .log_err();
                        });
                    }
                }
            });
        })
        .detach();
    }

    fn report(&self, error: impl std::fmt::Display, cx: &mut Context<Self>) {
        let text = format!("插件 · {error:#}");
        log::error!("{text}");
        let workspace = self.workspace.clone();
        cx.defer(move |cx| {
            workspace
                .update(cx, |workspace, cx| {
                    workspace.show_toast(
                        Toast::new(NotificationId::unique::<Host>(), text).autohide(),
                        cx,
                    );
                })
                .log_err();
        });
    }

    fn reconcile(
        &mut self,
        registry: Entity<Registry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let packages = registry.read(cx).packages.clone();
        for message in registry
            .read(cx)
            .errors
            .values()
            .cloned()
            .collect::<Vec<_>>()
        {
            self.report(message, cx);
        }
        let changes = self
            .packages
            .keys()
            .chain(packages.keys())
            .filter(|id| {
                self.packages.get(*id).map(|p| &p.digest) != packages.get(*id).map(|p| &p.digest)
            })
            .cloned()
            .collect::<std::collections::BTreeSet<_>>();
        for id in changes {
            if self.owned(&id, cx).is_some() {
                self.report(format!("{id} 正在使用，结束后台后才会应用更新或卸载。"), cx);
                continue;
            }
            self.active_file = None;
            self.suppressed.remove(&id);
            if let Err(error) = self.replace(&id, packages.get(&id).cloned(), window, cx) {
                self.report(error, cx);
            }
        }
        self.schedule_activation(window, cx);
    }

    fn replace(
        &mut self,
        id: &str,
        next: Option<Arc<Package>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let owner = self.workspace.upgrade().context("所属项目已关闭")?;
        let workspace = owner.read(cx);
        let mut roots = workspace.root_paths(cx);
        roots.sort();
        let workspace_key = if !roots.is_empty() {
            hex::encode(Sha256::digest(serde_json::to_vec(&roots)?))
        } else {
            workspace
                .database_id()
                .map(|id| i64::from(id).to_string())
                .unwrap_or_else(|| "empty".into())
        };
        let mut prepared = Vec::new();
        if let Some(package) = next.as_ref() {
            for view in &package.manifest.views {
                let key = view_key(id, &view.id);
                let link = Link {
                    host: cx.weak_entity(),
                    home: self.home,
                    key: key.clone(),
                };
                let icon = SharedString::from(package.icon(view)?.to_owned());
                let layout_key = format!("{workspace_key}:{key}");
                let widget = cx.new(|cx| {
                    Widget::new(link, package.clone(), view.clone(), icon, layout_key, cx)
                });
                prepared.push((key, widget, view.placements.contains(&Placement::Sidebar)));
            }
        }
        let mut reopen = Vec::new();
        if let Some(previous) = self.packages.remove(id) {
            for view in &previous.manifest.views {
                let key = view_key(id, &view.id);
                if let Some(mut slot) = self.slots.remove(&key) {
                    if slot.target.is_some() {
                        reopen.push(key);
                    }
                    owner.update(cx, |workspace, cx| {
                        slot.hide(workspace, window, cx);
                        workspace.remove_panel(&slot.widget, window, cx);
                    });
                    slot.widget.update(cx, |widget, cx| widget.reset(cx));
                }
            }
        }
        if let Some(package) = next {
            self.packages.insert(package.id.clone(), package);
            for (key, widget, sidebar) in prepared {
                if sidebar {
                    owner.update(cx, |workspace, cx| {
                        workspace.add_panel(widget.clone(), window, cx)
                    });
                }
                self.slots.insert(
                    key,
                    Slot {
                        widget,
                        target: None,
                    },
                );
            }
            for key in reopen {
                if self.slots.contains_key(&key) {
                    self.intent(&key, Intent::Open { focus: false }, window, cx);
                }
            }
        }
        Ok(())
    }

    fn window(&self, key: &str) -> Option<AnyWindowHandle> {
        Some(match self.slots.get(key)?.target.as_ref()? {
            Target::Window(window) => (*window).into(),
            _ => self.home,
        })
    }

    fn message(
        &mut self,
        key: &str,
        sender: EntityId,
        message: Message,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.route(key, sender, message, window, cx) {
            self.report(error, cx);
        }
    }

    fn route(
        &mut self,
        key: &str,
        sender: EntityId,
        message: Message,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let slot = self.slots.get(key).context("视图已关闭")?;
        ensure!(
            slot.widget.entity_id() == sender && slot.target.is_some(),
            "视图已更新"
        );
        let widget = slot.widget.read(cx);
        let package = widget.package.clone();
        match message.kind.as_str() {
            "ready" => {
                if package.manifest.service.is_some() {
                    let status = self
                        .owned(&package.id, cx)
                        .map(|service| service.read(cx).status.clone())
                        .unwrap_or_else(|| json!({"phase":"CLOSED","idle":false}));
                    widget.post(json!({"api":1,"type":"status","payload":status}))?;
                }
            }
            "request" => {
                let widget = slot.widget.clone();
                let request = &message.payload["request"];
                let result = self
                    .owned(&package.id, cx)
                    .context("此项目没有活动服务")
                    .and_then(|service| {
                        service.update(cx, |service, cx| {
                            service.request(widget.clone(), &message.payload, cx)
                        })
                    });
                if let Err(error) = result {
                    widget.read(cx).post(json!({"api":1,"type":"response","request":request,"error":error.to_string()}))?;
                }
            }
            "broadcast" => {
                for view in &package.manifest.views {
                    let target = view_key(&package.id, &view.id);
                    if target.as_ref() != key
                        && let Some(slot) = self.slots.get(&target)
                    {
                        slot.widget.update(cx, |widget, _| {
                            widget.deliver(
                                json!({"api":1,"type":"broadcast","payload":message.payload}),
                            )
                        })?;
                    }
                }
            }
            "close" => self.intent(key, Intent::Close, window, cx),
            "move" => {
                let placement =
                    serde_json::from_value::<Placement>(message.payload["placement"].clone())?;
                let side = serde_json::from_value::<Option<Side>>(message.payload["side"].clone())?;
                self.intent(key, Intent::Move(placement, side), window, cx);
            }
            "open" => {
                let view = message.payload["view"].as_str().context("缺少视图标识")?;
                package.view(view)?;
                let target = view_key(&package.id, view);
                self.open_data(&target, message.payload["data"].clone(), true, window, cx)?;
            }
            _ => bail!("未授权的插件请求"),
        }
        Ok(())
    }

    fn open_data(
        &mut self,
        key: &str,
        data: Value,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let slot = self.slots.get(key).context("视图未注册")?;
        slot.widget.update(cx, |widget, _| {
            widget.data = data;
            if widget.ready {
                widget.post(json!({"api":1,"type":"open","payload":widget.data}))?;
            }
            anyhow::Ok(())
        })?;
        self.handle(key, Intent::Open { focus }, window, cx)
    }

    fn intent(&mut self, key: &str, intent: Intent, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.handle(key, intent, window, cx) {
            self.report(error, cx);
        }
    }

    fn handle(
        &mut self,
        key: &str,
        intent: Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(slot) = self.slots.get_mut(key) else {
            if matches!(intent, Intent::Removed(_) | Intent::PopupClosed(_)) {
                return Ok(());
            }
            bail!("视图未注册 {key}");
        };
        let workspace = self.workspace.upgrade().context("项目已关闭")?;
        let widget = slot.widget.clone();
        match intent {
            Intent::Removed(id) => {
                if matches!(slot.target.as_ref(), Some(Target::Tab(tab)) if tab.entity_id() == id)
                    && !workspace
                        .read(cx)
                        .panes()
                        .iter()
                        .any(|pane| pane.read(cx).items().any(|item| item.item_id() == id))
                {
                    slot.target.take();
                    widget.update(cx, |widget, cx| widget.reset(cx));
                }
                return Ok(());
            }
            Intent::PopupClosed(id) => {
                if matches!(slot.target, Some(Target::Window(handle)) if AnyWindowHandle::from(handle).window_id() == id)
                {
                    slot.target.take();
                    widget.update(cx, |widget, cx| widget.reset(cx));
                }
                return Ok(());
            }
            Intent::Close => {
                workspace.update(cx, |workspace, cx| slot.hide(workspace, window, cx));
                widget.update(cx, |widget, cx| widget.reset(cx));
                return Ok(());
            }
            _ => {}
        }
        let view = widget.read(cx);
        let (layout, focus) = match intent {
            Intent::Open { focus } => (view.layout, focus),
            Intent::Move(placement, side) => (view.destination(placement, side)?, true),
            _ => bail!("未知的视图操作"),
        };
        if view.moving {
            return Ok(());
        }
        if slot.target.is_some() && layout == view.layout {
            return workspace.update(cx, |workspace, cx| slot.show(focus, workspace, window, cx));
        }
        ensure!(
            !view.open || view.ready || view.browser.is_none() && view.has_error(),
            "请等待页面完成初始化"
        );
        let source = self.window(key);
        let title = view.definition.title.clone();
        let key = view.link.key.clone();
        let link = view.link.clone();
        let home = self.home;
        let source_generation = view.generation;
        let epoch = view.epoch;
        let has_browser = view.browser.is_some();
        let id = widget.entity_id();
        self.sequence += 1;
        let sequence = self.sequence;
        widget.update(cx, |widget, cx| {
            widget.moving = true;
            cx.notify();
        });
        cx.spawn(async move |host, cx| {
            let mut popup = None;
            let mut changed = false;
            let result: Result<()> = async {
                let state = if has_browser {
                    let receiver = widget.update(cx, |widget, _| {
                        widget.handshake(
                            sequence,
                            "state",
                            json!({"api":1,"type":"capture","request":sequence}),
                        )
                    })?;
                    let response = wait_for_page(receiver, cx).await?;
                    Some(response.get("state").cloned().context("页面没有返回状态")?)
                } else {
                    None
                };
                if layout.placement == Placement::Window {
                    let bounds =
                        cx.update(|cx| Bounds::centered(None, size(px(870.), px(600.)), cx));
                    let content = widget.clone();
                    let handle = cx
                        .open_window(
                            WindowOptions {
                                window_bounds: Some(WindowBounds::Windowed(bounds)),
                                focus: false,
                                #[cfg(feature = "probe")]
                                show: !probe::hidden(),
                                ..Default::default()
                            },
                            move |window, cx| {
                                window.set_window_title(&title);
                                let id = window.window_handle().window_id();
                                window.on_window_should_close(cx, move |_, cx| {
                                    link.dispatch(Intent::PopupClosed(id), cx);
                                    true
                                });
                                cx.new(|_| Container {
                                    widget: content,
                                    floating: true,
                                })
                            },
                        )
                        .await
                        .context("无法创建插件窗口")?;
                    popup = Some(handle);
                }
                let target = popup.map(AnyWindowHandle::from).unwrap_or(home);
                let generation = target.update(cx, |_, window, cx| {
                    let view = widget.read(cx);
                    ensure!(
                        view.moving && view.generation == source_generation && view.epoch == epoch,
                        "原视图已失效"
                    );
                    view.browser
                        .as_ref()
                        .map(|browser| browser.mount(window))
                        .transpose()
                })??;
                changed = generation.is_some();
                if let Some(state) = state {
                    let receiver = widget.update(cx, |widget, _| {
                        widget.handshake(
                            sequence,
                            "restored",
                            json!({"api":1,"type":"restore","request":sequence,"payload":state}),
                        )
                    })?;
                    wait_for_page(receiver, cx).await?;
                }
                home.update(cx, |_, window, cx| {
                    host.update(cx, |host, cx| {
                        host.commit_move(
                            &key,
                            (id, epoch),
                            MoveTarget {
                                layout,
                                popup,
                                generation,
                                focus,
                            },
                            window,
                            cx,
                        )
                    })
                })???;
                Ok(())
            }
            .await;
            if let Err(error) = result {
                if changed
                    && widget.read_with(cx, |widget, _| widget.epoch == epoch)
                    && let Some(source) = source
                {
                    source
                        .update(cx, |_, window, cx| {
                            widget.update(cx, |widget, cx| {
                                if let Some(browser) = widget.browser.as_ref() {
                                    match browser.mount(window) {
                                        Ok(generation) => widget.generation = generation,
                                        Err(error) => widget.fail(error, cx),
                                    }
                                }
                            })
                        })
                        .log_err();
                }
                if let Some(target) = popup {
                    target
                        .update(cx, |_, window, _| window.remove_window())
                        .log_err();
                }
                if widget.read_with(cx, |widget, _| widget.epoch != epoch) {
                    return;
                }
                widget.update(cx, |widget, cx| widget.cancel_move(cx));
                if let Some(host) = host.upgrade() {
                    host.update(cx, |host, cx| host.report(error, cx));
                }
            }
        })
        .detach();
        Ok(())
    }

    fn commit_move(
        &mut self,
        key: &str,
        (id, epoch): (EntityId, u64),
        target: MoveTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let MoveTarget {
            layout,
            popup,
            generation,
            focus,
        } = target;
        let slot = self.slots.get_mut(key).context("目标视图已卸载")?;
        ensure!(
            slot.widget.entity_id() == id
                && slot.widget.read(cx).epoch == epoch
                && slot.widget.read(cx).moving,
            "原视图已关闭"
        );
        if let Some(target) = popup {
            target.read(cx)?;
        }
        let widget = slot.widget.clone();
        let changed_side = widget.read(cx).layout.side != layout.side;
        let tab = (layout.placement == Placement::Tab).then(|| {
            cx.new(|_| Container {
                widget: widget.clone(),
                floating: false,
            })
        });
        let target = match (layout.placement, popup, tab.as_ref()) {
            (Placement::Window, Some(window), _) => Target::Window(window),
            (Placement::Tab, _, Some(tab)) => Target::Tab(tab.downgrade()),
            (Placement::Sidebar, _, _) => Target::Sidebar,
            _ => bail!("无法准备目标容器"),
        };
        self.workspace.update(cx, |workspace, cx| {
            slot.hide(workspace, window, cx);
            if changed_side {
                workspace.remove_panel(&widget, window, cx);
            }
            widget.update(cx, |widget, cx| {
                if let Some(generation) = generation {
                    widget.generation = generation;
                }
                widget.apply_layout(layout, cx);
            });
            if changed_side {
                workspace.add_panel(widget.clone(), window, cx);
            }
            slot.target = Some(target);
            slot.show(focus, workspace, window, cx)?;
            cx.notify();
            anyhow::Ok(())
        })??;
        Ok(())
    }
}

async fn wait_for_page(
    receiver: async_channel::Receiver<Value>,
    cx: &gpui::AsyncApp,
) -> Result<Value> {
    let timeout = cx.background_executor().timer(Duration::from_secs(3));
    futures::pin_mut!(timeout);
    let message = receiver.recv();
    futures::pin_mut!(message);
    match futures::future::select(message, timeout).await {
        futures::future::Either::Left((message, _)) => message.context("移动时插件页面已关闭"),
        futures::future::Either::Right(_) => bail!("等待页面应答超时，保留原位置"),
    }
}
