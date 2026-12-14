use crate::{Event, Message, Page, Surface};
use anyhow::{Context as _, Result, bail, ensure};
use async_channel::{Receiver, Sender, bounded};
use gpui::{
    App, Bounds, FocusHandle, HitboxBehavior, Pixels, Window, canvas, div, point, prelude::*, px,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::Value;
use std::{
    cell::Cell,
    path::Path,
    rc::{Rc, Weak},
};
use util::ResultExt as _;
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        UI::{
            Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_CONTROL, VK_SHIFT},
            Shell::SHCreateMemStream,
            WindowsAndMessaging::IsWindow,
        },
    },
    core::{HSTRING, Interface, PCWSTR, PWSTR, w},
};

#[derive(Clone)]
pub struct WebView(Rc<Controller>);

struct Controller {
    control: ICoreWebView2Controller,
    web: ICoreWebView2,
    parent: Cell<HWND>,
    generation: Cell<u64>,
    focused: Rc<Cell<bool>>,
    visible: Cell<bool>,
    rect: Cell<Option<RECT>>,
    events: Sender<Event>,
}

impl Drop for Controller {
    fn drop(&mut self) {
        unsafe { self.control.Close() }.log_err();
    }
}

struct Lease {
    controller: Weak<Controller>,
    generation: u64,
    _focus: [gpui::Subscription; 2],
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(controller) = self.controller.upgrade()
            && controller.generation.get() == self.generation
        {
            controller.show(false).log_err();
        }
    }
}

fn parent_of(window: &Window) -> Result<HWND> {
    let RawWindowHandle::Win32(native) = HasWindowHandle::window_handle(window)
        .map_err(|error| anyhow::anyhow!("{error}"))?
        .as_raw()
    else {
        bail!("需要 Windows 窗口");
    };
    Ok(HWND(native.hwnd.get() as *mut _))
}

fn publish(sender: &Sender<Event>, event: Event) {
    if let Err(error) = sender.try_send(event)
        && error.is_full()
    {
        log::warn!("插件消息队列已满");
    }
}

impl WebView {
    pub fn create(
        window: &Window,
        data_directory: &Path,
        page: Page,
    ) -> Result<impl Future<Output = Result<(Self, Receiver<Event>)>> + use<>> {
        let parent = parent_of(window)?;
        let (sender, environment) = bounded(1);
        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                &HSTRING::from(data_directory.as_os_str()),
                None,
                &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
                    move |status, environment| {
                        let result = status
                            .map_err(anyhow::Error::from)
                            .and_then(|()| environment.context("无法初始化 WebView2"));
                        if sender.try_send(result).is_err() {
                            log::debug!("WebView2 创建已取消");
                        }
                        Ok(())
                    },
                )),
            )?;
        }
        Ok(async move {
            let environment = environment.recv().await??;
            let (sender, created) = bounded(1);
            unsafe {
                ensure!(IsWindow(Some(parent)).as_bool(), "插件所属窗口已关闭");
                environment.CreateCoreWebView2Controller(
                    parent,
                    &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                        move |status, control| {
                            let result = status
                                .map_err(anyhow::Error::from)
                                .and_then(|()| control.context("无法创建 WebView2 控件"));
                            if let Err(error) = sender.try_send(result)
                                && let Ok(control) = error.into_inner()
                            {
                                control.Close().log_err();
                            }
                            Ok(())
                        },
                    )),
                )?;
            }
            let control = created.recv().await??;
            let (events, receiver) = bounded(256);
            let controller = Controller {
                web: unsafe { control.CoreWebView2()? },
                control,
                parent: Cell::new(parent),
                generation: Cell::new(0),
                focused: Rc::default(),
                visible: Cell::new(false),
                rect: Cell::new(None),
                events,
            };
            controller.configure(environment, page)?;
            Ok((Self(Rc::new(controller)), receiver))
        })
    }

    #[cfg(feature = "probe")]
    pub async fn inspect(&self, method: &str, options: Value) -> Result<Value> {
        let (sender, receiver) = bounded(1);
        unsafe {
            self.0.web.CallDevToolsProtocolMethod(
                &HSTRING::from(method),
                &HSTRING::from(options.to_string()),
                &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
                    move |status, text| {
                        if sender.try_send(status.map(|()| text)).is_err() {
                            log::debug!("页面检查已取消");
                        }
                        Ok(())
                    },
                )),
            )?;
        }
        let response: Value = serde_json::from_str(&receiver.recv().await??)?;
        ensure!(response.get("error").is_none(), "{response}");
        Ok(response)
    }

    #[cfg(feature = "probe")]
    pub fn geometry(&self) -> Result<(bool, [i32; 4])> {
        let mut visible = windows::core::BOOL::default();
        let mut rect = RECT::default();
        unsafe {
            self.0.control.IsVisible(&mut visible)?;
            self.0.control.Bounds(&mut rect)?;
        }
        Ok((
            visible.as_bool(),
            [rect.left, rect.top, rect.right, rect.bottom],
        ))
    }
}

impl Controller {
    fn show(&self, visible: bool) -> Result<()> {
        if visible != self.visible.get() {
            unsafe { self.control.SetIsVisible(visible)? };
            self.visible.set(visible);
        }
        Ok(())
    }

    fn configure(&self, environment: ICoreWebView2Environment, page: Page) -> Result<()> {
        let mut token = 0;
        unsafe {
            self.control.SetIsVisible(false)?;
            let settings = self.web.Settings()?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetAreDefaultScriptDialogsEnabled(false)?;
            settings.SetAreDevToolsEnabled(false)?;
            settings.SetAreDefaultContextMenusEnabled(false)?;
            settings.SetIsStatusBarEnabled(false)?;
            settings.SetIsZoomControlEnabled(false)?;
            settings.SetIsBuiltInErrorPageEnabled(false)?;
            let settings: ICoreWebView2Settings6 = settings.cast()?;
            settings.SetAreBrowserAcceleratorKeysEnabled(false)?;
            settings.SetIsGeneralAutofillEnabled(false)?;
            settings.SetIsPasswordAutosaveEnabled(false)?;
            settings.SetIsPinchZoomEnabled(false)?;
            settings.SetIsSwipeNavigationEnabled(false)?;
            self.web.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            self.web.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetHandled(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let web4: ICoreWebView2_4 = self.web.cast()?;
            web4.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetCancel(true)?;
                        args.SetHandled(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let uri = page.uri.clone();
            self.web.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut requested = PWSTR::null();
                        args.Uri(&mut requested)?;
                        if take_pwstr(requested) != uri {
                            args.SetCancel(true)?;
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let events = self.events.clone();
            self.web.add_ProcessFailed(
                &ProcessFailedEventHandler::create(Box::new(move |_, _| {
                    publish(
                        &events,
                        Event::Failed("WebView2 进程异常，请关闭并重新打开视图。".into()),
                    );
                    Ok(())
                })),
                &mut token,
            )?;
            let events = self.events.clone();
            let uri = page.uri.clone();
            self.web.add_WebMessageReceived(
                &WebMessageReceivedEventHandler::create(Box::new(move |web, args| {
                    if let (Some(web), Some(args)) = (web, args) {
                        let mut source = PWSTR::null();
                        args.Source(&mut source)?;
                        if take_pwstr(source) != uri {
                            return Ok(());
                        }
                        web.Source(&mut source)?;
                        if take_pwstr(source) != uri {
                            return Ok(());
                        }
                        let mut raw = PWSTR::null();
                        args.WebMessageAsJson(&mut raw)?;
                        match Message::parse(&take_pwstr(raw)) {
                            Ok(message) => publish(&events, Event::Message(message)),
                            Err(error) => log::warn!("拒绝无效插件消息 {error}"),
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            self.web
                .AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
            let uri = HSTRING::from(&page.uri);
            self.web.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let request = args.Request()?;
                        let mut url = PWSTR::null();
                        request.Uri(&mut url)?;
                        let url = take_pwstr(url);
                        let response = if let Some((bytes, mime)) = page.resource(&url) {
                            let stream = SHCreateMemStream(Some(bytes));
                            let headers = HSTRING::from(format!(
                                "Content-Type: {mime}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; object-src 'none'; connect-src 'none'; worker-src 'none'"
                            ));
                            environment.CreateWebResourceResponse(stream.as_ref(), 200, w!("OK"), &headers)?
                        } else {
                            environment.CreateWebResourceResponse(None, 403, w!("Forbidden"), w!("Cache-Control: no-store"))?
                        };
                        args.SetResponse(&response)?;
                    }
                    Ok(())
                })), &mut token,
            )?;
            let focused = self.focused.clone();
            let events = self.events.clone();
            self.control.add_GotFocus(
                &FocusChangedEventHandler::create(Box::new(move |_, _| {
                    focused.set(true);
                    publish(&events, Event::Focus(true));
                    Ok(())
                })),
                &mut token,
            )?;
            let focused = self.focused.clone();
            let events = self.events.clone();
            self.control.add_LostFocus(
                &FocusChangedEventHandler::create(Box::new(move |_, _| {
                    focused.set(false);
                    publish(&events, Event::Focus(false));
                    Ok(())
                })),
                &mut token,
            )?;
            let events = self.events.clone();
            self.control.add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                        let mut key = 0;
                        args.KeyEventKind(&mut kind)?;
                        args.VirtualKey(&mut key)?;
                        if kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN {
                            let control = GetKeyState(i32::from(VK_CONTROL.0)) < 0;
                            let shift = GetKeyState(i32::from(VK_SHIFT.0)) < 0;
                            let accelerator = match (key, control, shift) {
                                (0x50, true, true) => Some("ctrl-shift-p"),
                                (0x50, true, false) => Some("ctrl-p"),
                                (0x57, true, false) => Some("ctrl-w"),
                                (0x75, false, false) => Some("f6"),
                                _ => None,
                            };
                            if let Some(accelerator) = accelerator {
                                args.SetHandled(true)?;
                                publish(&events, Event::Accelerator(accelerator));
                            }
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            self.web.Navigate(&uri)?;
        }
        Ok(())
    }
}

impl Surface for WebView {
    #[cfg(feature = "probe")]
    fn probe(&self) -> WebView {
        self.clone()
    }

    fn mount(&self, window: &Window) -> Result<u64> {
        let parent = parent_of(window)?;
        let controller = &self.0;
        let generation = controller
            .generation
            .get()
            .checked_add(1)
            .context("视图代次已用尽")?;
        unsafe {
            ensure!(IsWindow(Some(parent)).as_bool(), "目标窗口已关闭");
            // Old geometry stays valid for a child HWND even after GPUI moves to a different dock.
            let visible = controller.visible.get();
            controller.show(false)?;
            if parent != controller.parent.get() {
                if let Err(error) = controller.control.SetParentWindow(parent) {
                    controller.show(visible)?;
                    return Err(error.into());
                }
                controller.parent.set(parent);
            }
        }
        controller.rect.set(None);
        controller.generation.set(generation);
        Ok(generation)
    }

    fn unmount(&self) -> Result<()> {
        // The old GPUI frame can retain a controller until its next draw.
        let controller = &self.0;
        let next = controller
            .generation
            .get()
            .checked_add(1)
            .context("视图代次已用尽")?;
        controller.generation.set(next);
        controller.rect.set(None);
        controller.show(false)
    }

    fn place(
        &self,
        generation: u64,
        bounds: Bounds<Pixels>,
        scale: f32,
        visible: bool,
    ) -> Result<()> {
        let controller = &self.0;
        if generation != controller.generation.get() {
            return Ok(());
        }
        let physical = |value: Pixels| (f32::from(value) * scale).round() as i32;
        let rect = RECT {
            left: physical(bounds.left()),
            top: physical(bounds.top()),
            right: physical(bounds.right()),
            bottom: physical(bounds.bottom()),
        };
        if !visible || rect.left >= rect.right || rect.top >= rect.bottom {
            return controller.show(false);
        }
        if controller.rect.get() != Some(rect) {
            unsafe {
                controller.control.SetBounds(rect)?;
                controller.control.NotifyParentWindowPositionChanged()?;
            }
            controller.rect.set(Some(rect));
        }
        controller.show(true)
    }

    fn focus(&self) -> Result<()> {
        if self.0.visible.get() && !self.0.focused.get() {
            unsafe {
                self.0
                    .control
                    .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)?
            };
        }
        Ok(())
    }

    fn release_focus(&self) -> Result<()> {
        if self.0.focused.get() {
            unsafe { SetFocus(Some(self.0.parent.get()))? };
        }
        Ok(())
    }

    fn send(&self, message: Value) -> Result<()> {
        let text = serde_json::to_string(&message)?;
        ensure!(text.len() <= 4 * 1024 * 1024, "向插件发送的消息过大");
        unsafe { self.0.web.PostWebMessageAsJson(&HSTRING::from(text))? };
        Ok(())
    }

    fn render(
        &self,
        generation: u64,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::AnyElement {
        let controller = Rc::downgrade(&self.0);
        let lease = window.use_keyed_state(("webview", generation), cx, |window, cx| {
            let incoming = controller.clone();
            let outgoing = controller.clone();
            let enter = window.on_focus_in(focus, cx, move |window, _| {
                if let Some(controller) = incoming.upgrade()
                    && controller.generation.get() == generation
                    && window.is_window_active()
                {
                    WebView(controller).focus().log_err();
                }
            });
            let leave = window.on_focus_out(focus, cx, move |_, window, _| {
                if let Some(controller) = outgoing.upgrade()
                    && controller.generation.get() == generation
                    && window.is_window_active()
                {
                    WebView(controller).release_focus().log_err();
                }
            });
            Lease {
                controller: controller.clone(),
                generation,
                _focus: [enter, leave],
            }
        });
        let focus_after_paint = focus.clone();
        let lease = lease.downgrade();
        div()
            .size_full()
            .track_focus(focus)
            .child(
                canvas(
                    |bounds, window, _| {
                        let clipped = bounds.intersect(&window.content_mask().bounds);
                        let hitbox = window.insert_hitbox(clipped, HitboxBehavior::Normal);
                        (clipped, hitbox)
                    },
                    move |_, (bounds, hitbox), window, cx| {
                        // Win32 child windows paint above GPUI. Test the completed frame before
                        // exposing the child, so a modal or popover can take input over it.
                        window.defer(cx, move |window, _| {
                            let Some(controller) = controller.upgrade() else {
                                return;
                            };
                            if lease.upgrade().is_none()
                                || generation != controller.generation.get()
                            {
                                return;
                            }
                            let width = f32::from(bounds.size.width);
                            let height = f32::from(bounds.size.height);
                            let visible = width > 1. && height > 1. && {
                                let columns = (width / 36.).ceil() as u32;
                                let rows = (height / 36.).ceil() as u32;
                                (0..=rows).all(|row| {
                                    (0..=columns).all(|column| {
                                        let x = 0.5 + (width - 1.) * column as f32 / columns as f32;
                                        let y = 0.5 + (height - 1.) * row as f32 / rows as f32;
                                        hitbox.is_hovered_at(
                                            bounds.origin + point(px(x), px(y)),
                                            window,
                                        )
                                    })
                                })
                            };
                            let view = WebView(controller);
                            if let Err(error) =
                                view.place(generation, bounds, window.scale_factor(), visible)
                            {
                                publish(&view.0.events, Event::Failed(error.to_string()));
                            } else if visible
                                && window.is_window_active()
                                && focus_after_paint.is_focused(window)
                            {
                                view.focus().log_err();
                            }
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}
