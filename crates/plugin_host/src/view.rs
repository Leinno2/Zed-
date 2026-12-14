use crate::{Host, OpenView, Package};
use anyhow::{Context as _, Result, bail, ensure};
use async_channel::{Receiver, Sender, bounded};
use db::kvp::KeyValueStore;
use extension::plugin::{Placement, Side, View};
use gpui::{
    Action, AnyElement, AnyWindowHandle, App, Context, Entity, EntityId, EventEmitter, FocusHandle,
    Focusable, Keystroke, SharedString, WeakEntity, Window, WindowHandle,
};
use plugin_ui::{Event, Message, Surface, WebView};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{rc::Rc, sync::Arc, time::Duration};
use ui::{ButtonLike, ContextMenu, Tooltip, prelude::*, right_click_menu};
use util::ResultExt as _;
use workspace::{
    Workspace,
    dock::{DockPosition, Panel, PanelEvent},
    item::Item,
};

const LAYOUT_SCOPE: &str = "plugin-view-layout";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(super) struct Layout {
    pub placement: Placement,
    pub side: Side,
}

impl Layout {
    fn load(key: &str, view: &View, cx: &App) -> Self {
        KeyValueStore::global(cx)
            .scoped(LAYOUT_SCOPE)
            .read(key)
            .log_err()
            .flatten()
            .and_then(|data| serde_json::from_str::<Self>(&data).log_err())
            .filter(|layout| layout.allowed(view))
            .unwrap_or_else(|| Self {
                placement: view.default_placement,
                side: view
                    .default_dock
                    .or_else(|| view.dock_sides.first().copied())
                    .unwrap_or(Side::Right),
            })
    }

    fn allowed(&self, view: &View) -> bool {
        view.placements.contains(&self.placement)
            && (view.dock_sides.is_empty() || view.dock_sides.contains(&self.side))
    }

    fn save(self, key: String, cx: &App) {
        let store = KeyValueStore::global(cx);
        cx.background_spawn(async move {
            store
                .scoped(LAYOUT_SCOPE)
                .write(key, serde_json::to_string(&self)?)
                .await
        })
        .detach_and_log_err(cx);
    }

    fn dock(self) -> DockPosition {
        match self.side {
            Side::Left => DockPosition::Left,
            Side::Right => DockPosition::Right,
        }
    }
}

#[derive(Clone)]
pub(super) struct Link {
    pub host: WeakEntity<Host>,
    pub home: AnyWindowHandle,
    pub key: SharedString,
}

#[derive(Clone, Copy)]
pub(super) enum Intent {
    Open { focus: bool },
    Move(Placement, Option<Side>),
    Close,
    Removed(EntityId),
    PopupClosed(gpui::WindowId),
}

impl Link {
    pub fn dispatch(&self, intent: Intent, cx: &mut App) {
        let link = self.clone();
        cx.defer(move |cx| {
            link.home
                .update(cx, |_, window, cx| {
                    link.host
                        .update(cx, |host, cx| host.intent(&link.key, intent, window, cx))
                        .log_err();
                })
                .log_err();
        });
    }
}

pub(super) struct Widget {
    pub link: Link,
    pub definition: View,
    pub package: Arc<Package>,
    pub layout: Layout,
    pub layout_key: String,
    pub focus: FocusHandle,
    pub icon: SharedString,
    pub browser: Option<Rc<dyn Surface>>,
    pub generation: u64,
    pub ready: bool,
    pub moving: bool,
    pub open: bool,
    loading: bool,
    pub(super) epoch: u64,
    error: Option<String>,
    theme: Option<bool>,
    pending: Option<(u64, &'static str, Sender<Value>)>,
    pub data: Value,
    pub queue: Vec<Value>,
}

impl EventEmitter<PanelEvent> for Widget {}

impl Focusable for Widget {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Widget {
    pub fn new(
        link: Link,
        package: Arc<Package>,
        definition: View,
        icon: SharedString,
        layout_key: String,
        cx: &mut Context<Self>,
    ) -> Self {
        let layout = Layout::load(&layout_key, &definition, cx);
        Self {
            link,
            package,
            definition,
            layout,
            layout_key,
            focus: cx.focus_handle(),
            icon,
            browser: None,
            generation: 0,
            ready: false,
            moving: false,
            open: false,
            loading: false,
            epoch: 0,
            error: None,
            theme: None,
            pending: None,
            data: Value::Null,
            queue: Vec::new(),
        }
    }

    fn discard_browser(&mut self) {
        if let Some(browser) = self.browser.take() {
            browser.unmount().log_err();
        }
    }

    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.epoch += 1;
        self.open = false;
        self.moving = false;
        self.ready = false;
        self.loading = false;
        self.discard_browser();
        self.error.take();
        self.pending.take();
        self.queue.clear();
        self.theme = None;
        self.data = Value::Null;
        cx.notify();
    }

    pub fn fail(&mut self, error: impl ToString, cx: &mut Context<Self>) {
        self.epoch += 1;
        self.error = Some(error.to_string());
        self.discard_browser();
        self.pending.take();
        self.ready = false;
        self.loading = false;
        cx.notify();
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        let profile = paths::data_dir().join("plugin-webview2");
        let create = WebView::create(window, &profile, self.package.page(&self.definition.id)?)?;
        self.loading = true;
        let current = self.epoch;
        let parent = window.window_handle();
        cx.spawn(async move |widget, cx| {
            let (browser, events) = match create.await {
                Ok(pair) => pair,
                Err(error) => {
                    widget.update(cx, |widget, cx| {
                        if widget.epoch == current {
                            widget.fail(error, cx);
                        }
                    })?;
                    return anyhow::Ok(());
                }
            };
            let active = parent.update(cx, |_, window, cx| {
                widget.update(cx, |widget, cx| {
                    if widget.epoch != current || !widget.open {
                        return false;
                    }
                    match browser.mount(window) {
                        Ok(generation) => {
                            widget.generation = generation;
                            widget.browser = Some(Rc::new(browser));
                            cx.notify();
                            true
                        }
                        Err(error) => {
                            widget.fail(error, cx);
                            false
                        }
                    }
                })
            })??;
            if !active {
                return Ok(());
            }
            while let Ok(event) = events.recv().await {
                if !widget.update(cx, |widget, cx| {
                    if widget.epoch != current || widget.browser.is_none() {
                        return false;
                    }
                    if let Err(error) = widget.receive(event, cx) {
                        widget.fail(error, cx);
                    }
                    true
                })? {
                    break;
                }
            }
            Ok(())
        })
        .detach_and_log_err(cx);
        cx.spawn(async move |widget, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(14))
                .await;
            if let Some(widget) = widget.upgrade() {
                widget.update(cx, |widget, cx| {
                    if widget.epoch == current && widget.loading {
                        widget.fail("插件页面未在限时内就绪", cx);
                    }
                });
            }
        })
        .detach();
        Ok(())
    }

    fn receive(&mut self, event: Event, cx: &mut Context<Self>) -> Result<()> {
        match event {
            Event::Failed(error) => self.fail(error, cx),
            Event::Focus(true) | Event::Accelerator(_) => {
                let link = self.link.clone();
                let focus = self.focus.clone();
                let browser = self.browser.clone();
                let epoch = self.epoch;
                let generation = self.generation;
                let widget = cx.weak_entity();
                cx.defer(move |cx| {
                    let Some(host) = link.host.upgrade() else {
                        return;
                    };
                    let destination = host.read(cx).window(&link.key);
                    if let Some(destination) = destination {
                        destination
                            .update(cx, |_, window, cx| {
                                if !widget.upgrade().is_some_and(|widget| {
                                    widget.read(cx).epoch == epoch
                                        && widget.read(cx).generation == generation
                                }) {
                                    return;
                                }
                                window.focus(&focus, cx);
                                if let Event::Accelerator(key) = event
                                    && let Some(browser) = browser
                                {
                                    browser.release_focus().log_err();
                                    if key == "f6" {
                                        window.focus_next(cx);
                                    } else if let Some(key) = Keystroke::parse(key).log_err() {
                                        window.dispatch_keystroke(key, cx);
                                    }
                                }
                            })
                            .log_err();
                    }
                });
            }
            Event::Focus(false) => {}
            Event::Message(message) => match message.kind.as_str() {
                "ready" if !self.ready => {
                    self.ready = true;
                    self.loading = false;
                    self.apply_theme(cx)?;
                    self.post(json!({"api":1,"type":"open","payload":self.data}))?;
                    for message in std::mem::take(&mut self.queue) {
                        self.post(message)?;
                    }
                    self.forward(message, cx);
                    cx.notify();
                }
                "state" | "restored" => {
                    if self.pending.as_ref().is_some_and(|(sequence, kind, _)| {
                        *kind == message.kind
                            && Some(*sequence) == message.payload["request"].as_u64()
                    }) && let Some((_, _, sender)) = self.pending.take()
                    {
                        sender.try_send(message.payload).log_err();
                    }
                }
                _ if self.ready && !self.moving => self.forward(message, cx),
                _ => {}
            },
        }
        Ok(())
    }

    fn forward(&self, message: Message, cx: &mut Context<Self>) {
        let link = self.link.clone();
        let sender = cx.entity_id();
        let widget = cx.weak_entity();
        let location = (self.epoch, self.generation);
        cx.defer(move |cx| {
            let Some(widget) = widget.upgrade() else {
                return;
            };
            let widget = widget.read(cx);
            if (widget.epoch, widget.generation) != location || !widget.ready || !widget.open {
                return;
            }
            link.home
                .update(cx, |_, window, cx| {
                    link.host
                        .update(cx, |host, cx| {
                            host.message(&link.key, sender, message, window, cx)
                        })
                        .log_err();
                })
                .log_err();
        });
    }

    pub fn post(&self, value: Value) -> Result<()> {
        self.browser.as_ref().context("插件页面未加载")?.send(value)
    }

    pub fn deliver(&mut self, value: Value) -> Result<()> {
        if self.ready {
            self.post(value)?;
        } else if self.open {
            ensure!(self.queue.len() < 32, "插件页面消息队列已满");
            self.queue.push(value);
        }
        Ok(())
    }

    pub fn handshake(
        &mut self,
        sequence: u64,
        response: &'static str,
        message: Value,
    ) -> Result<Receiver<Value>> {
        ensure!(self.pending.is_none(), "上次迁移尚未完成");
        let (sender, receiver) = bounded(1);
        self.pending = Some((sequence, response, sender));
        self.post(message)?;
        Ok(receiver)
    }

    fn apply_theme(&mut self, cx: &App) -> Result<()> {
        let light = cx.theme().appearance().is_light();
        if self.ready && self.theme != Some(light) {
            self.post(json!({"api":1,"type":"theme","payload":{"light":light}}))?;
            self.theme = Some(light);
        }
        Ok(())
    }

    pub fn apply_layout(&mut self, layout: Layout, cx: &mut Context<Self>) {
        self.layout = layout;
        layout.save(self.layout_key.clone(), cx);
        self.moving = false;
        self.pending.take();
        self.open = true;
        if self.ready {
            self.post(json!({"api":1,"type":"settled"})).log_err();
        }
        cx.notify();
    }

    pub fn has_error(&self) -> bool {
        self.error.is_some()
    }

    pub fn cancel_move(&mut self, cx: &mut Context<Self>) {
        if self.ready {
            self.post(json!({"api":1,"type":"settled"})).log_err();
        }
        self.moving = false;
        self.pending.take();
        cx.notify();
    }

    pub fn destination(&self, placement: Placement, side: Option<Side>) -> Result<Layout> {
        let layout = Layout {
            placement,
            side: side.unwrap_or(self.layout.side),
        };
        ensure!(layout.allowed(&self.definition), "插件不允许此位置");
        if side.is_some() && placement != Placement::Sidebar {
            bail!("仅侧栏允许指定停靠侧");
        }
        Ok(layout)
    }
}

impl Panel for Widget {
    fn persistent_name() -> &'static str {
        "Plugin View"
    }
    fn panel_key() -> &'static str {
        "plugin_view"
    }
    fn instance_key(&self) -> Option<SharedString> {
        Some(self.link.key.clone())
    }

    fn position(&self, _: &Window, _: &App) -> DockPosition {
        self.layout.dock()
    }

    fn position_is_valid(&self, position: DockPosition) -> bool {
        let side = match position {
            DockPosition::Left => Side::Left,
            DockPosition::Right => Side::Right,
            DockPosition::Bottom => return false,
        };
        self.definition.dock_sides.contains(&side)
    }

    fn set_position(&mut self, position: DockPosition, _: &mut Window, cx: &mut Context<Self>) {
        if self.position_is_valid(position) {
            let side = if position == DockPosition::Left {
                Side::Left
            } else {
                Side::Right
            };
            self.link
                .dispatch(Intent::Move(Placement::Sidebar, Some(side)), cx);
        }
    }

    fn default_size(&self, _: &Window, _: &App) -> Pixels {
        px(352.)
    }
    fn min_size(&self, _: &Window, _: &App) -> Option<Pixels> {
        Some(px(210.))
    }
    fn icon(&self, _: &Window, _: &App) -> Option<IconName> {
        None
    }
    fn icon_tooltip(&self, _: &Window, _: &App) -> Option<&'static str> {
        None
    }
    fn activation_priority(&self) -> u32 {
        10_000
    }
    fn toggle_action(&self) -> Box<dyn Action> {
        Box::new(OpenView {
            plugin: self.package.id.to_string(),
            view: self.definition.id.clone(),
        })
    }

    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        if active && !self.open && !self.moving {
            self.link
                .dispatch(Intent::Move(Placement::Sidebar, Some(self.layout.side)), cx);
        }
    }

    fn custom_button(&self, active: bool, _: &Window, _: &App) -> Option<AnyElement> {
        let link = self.link.clone();
        let title: SharedString = self.definition.title.clone().into();
        let icon = self.icon.clone();
        let moves = self.moves();
        let menu_link = link.clone();
        let button = right_click_menu(link.key.clone())
            .menu(move |window, cx| {
                ContextMenu::build(window, cx, |mut menu, _, _| {
                    for (label, _, intent) in moves.iter().copied() {
                        let link = menu_link.clone();
                        menu = menu.entry(label, None, move |_, cx| link.dispatch(intent, cx));
                    }
                    let link = menu_link.clone();
                    menu.entry("关闭视图", None, move |_, cx| {
                        link.dispatch(Intent::Close, cx)
                    })
                })
            })
            .trigger(move |showing_menu, _, _| {
                ButtonLike::new(link.key.clone())
                    .aria_label(title.clone())
                    .toggle_state(active || showing_menu)
                    .tab_index(0isize)
                    .child(
                        Icon::from_svg_data(icon)
                            .size(IconSize::Small)
                            .color(if active { Color::Accent } else { Color::Muted }),
                    )
                    .tooltip(Tooltip::text(title))
                    .on_click(move |_, _, cx| {
                        link.dispatch(
                            if active {
                                Intent::Close
                            } else {
                                Intent::Open { focus: true }
                            },
                            cx,
                        );
                    })
            });
        Some(button.into_any_element())
    }
}

impl Widget {
    fn moves(&self) -> Vec<(&'static str, IconName, Intent)> {
        let mut moves = Vec::new();
        if self.definition.placements.contains(&Placement::Sidebar) {
            for (side, label, icon) in [
                (Side::Left, "移至左侧栏", IconName::ThreadsSidebarLeftClosed),
                (
                    Side::Right,
                    "移至右侧栏",
                    IconName::ThreadsSidebarRightClosed,
                ),
            ] {
                if self.definition.dock_sides.contains(&side)
                    && (!self.open
                        || self.layout.placement != Placement::Sidebar
                        || self.layout.side != side)
                {
                    moves.push((label, icon, Intent::Move(Placement::Sidebar, Some(side))));
                }
            }
        }
        for (placement, label, icon) in [
            (Placement::Tab, "移至编辑区", IconName::Tab),
            (
                Placement::Window,
                "在独立窗口中打开",
                IconName::ArrowUpRight,
            ),
        ] {
            if self.definition.placements.contains(&placement)
                && (!self.open || placement != self.layout.placement)
            {
                moves.push((label, icon, Intent::Move(placement, None)));
            }
        }
        moves
    }
}

impl Render for Widget {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.open
            && !self.loading
            && self.browser.is_none()
            && self.error.is_none()
            && let Err(error) = self.start(window, cx)
        {
            self.fail(error, cx);
        }
        if let Err(error) = self.apply_theme(cx) {
            self.fail(error, cx);
        }
        let mut controls = h_flex().flex_none().gap_0p5();
        for (title, icon, intent) in self.moves() {
            let link = self.link.clone();
            controls = controls.child(
                IconButton::new(title, icon)
                    .icon_size(IconSize::Small)
                    .disabled(self.moving || self.loading)
                    .tooltip(Tooltip::text(title))
                    .on_click(move |_, _, cx| link.dispatch(intent, cx)),
            );
        }
        let link = self.link.clone();
        controls = controls.child(
            IconButton::new("close-plugin-view", IconName::Close)
                .icon_size(IconSize::Small)
                .tooltip(Tooltip::text("关闭视图"))
                .on_click(move |_, _, cx| link.dispatch(Intent::Close, cx)),
        );
        let header = h_flex()
            .flex_none()
            .h_8()
            .px_2()
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().colors().border_variant)
            .child(
                Icon::from_svg_data(self.icon.clone())
                    .size(IconSize::Small)
                    .color(Color::Muted),
            )
            .child(
                div().flex_1().min_w_0().overflow_hidden().child(
                    Label::new(self.definition.title.clone())
                        .size(LabelSize::Small)
                        .single_line()
                        .truncate(),
                ),
            )
            .child(controls);
        let mut content = v_flex().flex_1().min_h_0().overflow_hidden().px_1().pb_1();
        if let Some(error) = &self.error {
            content = content
                .p_3()
                .gap_2()
                .child(
                    Label::new(error.clone())
                        .color(Color::Error)
                        .size(LabelSize::Small),
                )
                .child(
                    Button::new("retry-plugin-view", "重新加载").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.reset(cx);
                            this.open = true;
                        },
                    )),
                );
        } else if let Some(browser) = &self.browser {
            content = content.child(browser.render(self.generation, &self.focus, window, cx));
        } else {
            content = content
                .p_3()
                .child(Label::new("正在加载…").color(Color::Muted));
        }
        v_flex()
            .size_full()
            .key_context("PluginView")
            .bg(cx.theme().colors().panel_background)
            .child(header)
            .child(content)
    }
}

pub(super) struct Container {
    pub widget: Entity<Widget>,
    pub floating: bool,
}

impl EventEmitter<()> for Container {}

impl Focusable for Container {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.widget.read(cx).focus.clone()
    }
}

impl Item for Container {
    type Event = ();

    fn tab_content_text(&self, _: usize, cx: &App) -> SharedString {
        self.widget.read(cx).definition.title.clone().into()
    }

    fn tab_icon(&self, _: &Window, cx: &App) -> Option<Icon> {
        Some(Icon::from_svg_data(self.widget.read(cx).icon.clone()))
    }

    fn can_split(&self) -> bool {
        false
    }
    fn show_toolbar(&self) -> bool {
        false
    }

    fn on_removed(&self, cx: &mut Context<Self>) {
        let id = cx.entity_id();
        self.widget
            .read(cx)
            .link
            .clone()
            .dispatch(Intent::Removed(id), cx);
    }
}

impl Render for Container {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let widget = self.widget.read(cx);
        let expected = if self.floating {
            Placement::Window
        } else {
            Placement::Tab
        };
        div()
            .size_full()
            .bg(cx.theme().colors().panel_background)
            .when(widget.layout.placement == expected && widget.open, |root| {
                root.child(self.widget.clone())
            })
    }
}

#[derive(Clone)]
pub(super) enum Target {
    Sidebar,
    Tab(WeakEntity<Container>),
    Window(WindowHandle<Container>),
}

pub(super) struct Slot {
    pub widget: Entity<Widget>,
    pub target: Option<Target>,
}

impl Slot {
    pub fn show(
        &self,
        focus: bool,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Result<()> {
        let view = self.widget.read(cx);
        let key = view.link.key.clone();
        let dock = view.layout.dock();
        let handle = view.focus.clone();
        match &self.target {
            Some(Target::Sidebar) => {
                workspace.dock_at_position(dock).update(cx, |dock, cx| {
                    let index = dock
                        .panel_index_for_persistent_name(&key, cx)
                        .context("未找到插件侧栏")?;
                    dock.activate_panel(index, window, cx);
                    dock.set_open(true, window, cx);
                    anyhow::Ok(())
                })?;
                if focus {
                    window.focus(&handle, cx);
                }
            }
            Some(Target::Tab(tab)) => {
                let tab = tab.upgrade().context("插件标签已关闭")?;
                if !workspace.activate_item(&tab, true, focus, window, cx) {
                    workspace.add_item_to_active_pane(Box::new(tab), None, focus, window, cx);
                }
            }
            Some(Target::Window(target)) => {
                target.update(cx, |_, window, cx| {
                    if focus {
                        #[cfg(feature = "probe")]
                        if !crate::probe::hidden() {
                            window.activate_window();
                        }
                        #[cfg(not(feature = "probe"))]
                        window.activate_window();
                        window.focus(&handle, cx);
                    }
                    cx.notify();
                })?;
            }
            None => bail!("尚未选择插件位置"),
        }
        Ok(())
    }

    pub fn hide(
        &mut self,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        match self.target.take() {
            Some(Target::Sidebar) => {
                let position = self.widget.read(cx).layout.dock();
                workspace.dock_at_position(position).update(cx, |dock, cx| {
                    if dock
                        .visible_panel()
                        .is_some_and(|panel| panel.panel_id() == self.widget.entity_id())
                    {
                        dock.set_open(false, window, cx);
                    }
                });
            }
            Some(Target::Tab(tab)) => {
                if let Some(pane) = workspace.pane_for_item_id(tab.entity_id()) {
                    pane.update(cx, |pane, cx| {
                        pane.remove_item(tab.entity_id(), false, true, window, cx)
                    });
                }
            }
            Some(Target::Window(target)) => {
                target
                    .update(cx, |_, window, _| window.remove_window())
                    .log_err();
            }
            None => {}
        }
    }
}
