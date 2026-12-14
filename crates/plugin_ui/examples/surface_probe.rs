use anyhow::{Context as _, Result, bail, ensure};
use async_channel::Receiver;
use gpui::{
    App, AsyncApp, Bounds, Context, FocusHandle, IntoElement, Window, WindowBounds, WindowHandle,
    WindowOptions, div, prelude::*, px, rgb, size,
};
use plugin_ui::{Event, Page, Surface, WebView};
use serde_json::{Value, json};
use std::{
    cell::Cell, collections::BTreeMap, env, path::PathBuf, rc::Rc, sync::Arc, time::Duration,
};

struct Probe {
    view: Option<(WebView, u64)>,
    focus: FocusHandle,
    width: Option<f32>,
    overlay: bool,
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div().size_full().bg(rgb(0x18212c)).flex().relative();
        if let Some((browser, generation)) = &self.view {
            let content = browser.render(*generation, &self.focus, window, cx);
            root = root.child(
                div()
                    .h_full()
                    .when_some(self.width, |container, width| container.w(px(width)))
                    .when(self.width.is_none(), |container| container.flex_1())
                    .child(content),
            );
            if self.width.is_some() {
                root = root.child(
                    div()
                        .flex_1()
                        .h_full()
                        .border_l_1()
                        .border_color(rgb(0x444e5a)),
                );
            }
        }
        root.when(self.overlay, |root| {
            root.child(
                div()
                    .absolute()
                    .left(px(60.))
                    .top(px(55.))
                    .w(px(260.))
                    .h(px(125.))
                    .bg(rgb(0x485b76))
                    .rounded_lg()
                    .occlude(),
            )
        })
    }
}

async fn open(cx: &mut AsyncApp, width: f32, height: f32) -> Result<WindowHandle<Probe>> {
    let bounds = cx.update(|cx| Bounds::centered(None, size(px(width), px(height)), cx));
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            focus: false,
            ..Default::default()
        },
        |_, cx| {
            cx.new(|cx| Probe {
                view: None,
                focus: cx.focus_handle(),
                width: None,
                overlay: false,
            })
        },
    )
    .await
}

fn mount(
    cx: &mut AsyncApp,
    target: WindowHandle<Probe>,
    browser: &WebView,
    width: Option<f32>,
) -> Result<()> {
    target.update(cx, |view, window, cx| {
        let generation = browser.mount(window)?;
        view.width = width;
        view.view = Some((browser.clone(), generation));
        println!("mount {} @ {}x", generation, window.scale_factor());
        cx.notify();
        Ok(())
    })?
}

async fn pause(cx: &AsyncApp, millis: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(millis))
        .await;
}

async fn wait_visible(cx: &AsyncApp, browser: &WebView, expected: bool) -> Result<()> {
    for _ in 0..30 {
        pause(cx, 35).await;
        if browser.geometry()?.0 == expected {
            return Ok(());
        }
    }
    bail!("unexpected controller visibility {:?}", browser.geometry()?)
}

async fn read_message(receiver: &Receiver<Event>, name: &str) -> Result<Value> {
    loop {
        match receiver.recv().await? {
            Event::Message(message) if message.kind == name => return Ok(message.payload),
            Event::Failed(error) => bail!(error),
            event => println!("event {event:?}"),
        }
    }
}

async fn capture(browser: &WebView, receiver: &Receiver<Event>, sequence: usize) -> Result<Value> {
    browser.send(json!({"api":1, "type":"capture", "request":sequence}))?;
    let message = read_message(receiver, "state").await?;
    ensure!(
        message["request"] == json!(sequence),
        "wrong capture response"
    );
    Ok(message["state"].clone())
}

async fn evaluate(browser: &WebView, expression: &str) -> Result<Value> {
    let result = browser
        .inspect(
            "Runtime.evaluate",
            json!({"expression":expression, "returnByValue":true, "awaitPromise":true}),
        )
        .await?;
    ensure!(result.get("exceptionDetails").is_none(), "{result}");
    Ok(result["result"]["value"].clone())
}

async fn exercise(cx: &mut AsyncApp) -> Result<()> {
    let data = PathBuf::from(
        env::var_os("WEBVIEW2_USER_DATA_FOLDER").context("Set an isolated data folder")?,
    );
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../extensions/canvas_demo");
    let mut files = BTreeMap::new();
    for name in ["ui/canvas.html", "ui/canvas.css", "ui/canvas.js"] {
        files.insert(name.into(), std::fs::read(path.join(name))?);
    }
    let page = Page::new("canvas-demo", "ui/canvas.html", Arc::new(files))?;
    println!("displays={}", cx.update(|cx| cx.displays().len()));
    let main = open(cx, 840., 520.).await?;
    let (view, receiver) = main
        .update(cx, |_, window, _| WebView::create(window, &data, page))??
        .await?;
    mount(cx, main, &view, Some(400.))?;
    read_message(&receiver, "ready").await?;
    wait_visible(cx, &view, true).await?;
    println!("ready {:?}", view.geometry()?);
    let node = evaluate(&view, "(() => { const box=document.querySelector('#node-1').getBoundingClientRect();return {x:box.left+20,y:box.top+20}; })()").await?;
    let x = node["x"].as_f64().context("node x")?;
    let y = node["y"].as_f64().context("node y")?;
    for (kind, offset, buttons) in [
        ("mousePressed", 0, 1),
        ("mouseMoved", 23, 1),
        ("mouseReleased", 23, 0),
    ] {
        view.inspect("Input.dispatchMouseEvent", json!({"type":kind,"button":"left","buttons":buttons,"x":x+f64::from(offset),"y":y+f64::from(offset),"clickCount":1})).await?;
    }
    view.inspect(
        "Input.dispatchMouseEvent",
        json!({"type":"mouseWheel","x":90,"y":140,"deltaX":0,"deltaY":-120,"modifiers":2}),
    )
    .await?;
    pause(cx, 150).await;
    view.inspect(
        "Input.dispatchMouseEvent",
        json!({"type":"mouseWheel","x":90,"y":140,"deltaX":0,"deltaY":95}),
    )
    .await?;
    pause(cx, 230).await;
    evaluate(&view,"draft.focus(); window.testIme = []; for (const event of ['compositionstart','compositionupdate','compositionend']) draft.addEventListener(event, () => window.testIme.push(event)); true").await?;
    view.inspect(
        "Input.imeSetComposition",
        json!({"text":"zhongwen","selectionStart":8,"selectionEnd":8}),
    )
    .await?;
    view.inspect("Input.insertText", json!({"text":"中文输入 · Zed Math"}))
        .await?;
    let ime = evaluate(&view, "draft.setSelectionRange(2,4);window.testIme").await?;
    ensure!(
        ime == json!([
            "compositionstart",
            "compositionupdate",
            "compositionupdate",
            "compositionend"
        ]) || (ime.to_string().contains("compositionstart")
            && ime.to_string().contains("compositionend")),
        "{ime}"
    );
    let state = capture(&view, &receiver, 0).await?;
    println!(
        "drag {} selection {} zoom {} scroll {} draft {} range {} composition {}",
        state["nodes"][1],
        state["selected"],
        state["zoom"],
        state["scroll"],
        state["draft"],
        state["range"],
        ime
    );
    ensure!(
        state["selected"] == 1 && state["nodes"][1]["x"] != 266,
        "drag"
    );
    ensure!(
        state["zoom"] == 1.1 && state["scroll"][1].as_f64().is_some_and(|value| value > 0.),
        "wheel"
    );
    ensure!(
        state["draft"] == "中文输入 · Zed Math" && state["range"] == json!([2, 4]),
        "draft"
    );
    let screenshot = view
        .inspect(
            "Page.captureScreenshot",
            json!({"format":"png","fromSurface":true}),
        )
        .await?;
    std::fs::write(
        data.join("canvas.b64"),
        screenshot["data"].as_str().context("no preview")?,
    )?;
    for expected in [true, false] {
        main.update(cx, |probe, _, cx| {
            probe.overlay = expected;
            cx.notify();
        })?;
        wait_visible(cx, &view, !expected).await?;
    }
    println!("PASS overlay");
    let secondary = open(cx, 580., 450.).await?;
    for sequence in 1..=9 {
        let (target, width) = match sequence % 3 {
            1 => (secondary, None),
            2 => (main, Some(515.)),
            _ => (main, Some(400.)),
        };
        mount(cx, target, &view, width)?;
        wait_visible(cx, &view, true).await?;
        pause(cx, 70).await;
        let current = capture(&view, &receiver, sequence).await?;
        ensure!(current == state, "state changed at {sequence}: {current}");
        println!("PASS move {sequence} {:?}", view.geometry()?);
    }
    secondary.update(cx, |_, window, _| window.remove_window())?;
    pause(cx, 120).await;
    ensure!(mount(cx, secondary, &view, None).is_err(), "closed window");
    ensure!(
        view.geometry()?.0 && capture(&view, &receiver, 10).await? == state,
        "rollback"
    );
    println!("PASS closed target leaves original page intact");
    evaluate(&view, "draft.value='reset';true").await?;
    view.send(json!({"api":1, "type":"restore", "request":11, "payload":state}))?;
    let restored = read_message(&receiver, "restored").await?;
    ensure!(
        restored["request"] == 11 && capture(&view, &receiver, 12).await? == state,
        "restore"
    );
    let blocked = evaluate(
        &view,
        "fetch('https://other.zed-math.invalid/ui/canvas.html').then(() => false, () => true)",
    )
    .await?;
    ensure!(blocked == true, "external fetch");
    evaluate(
        &view,
        "location.href='https://other.zed-math.invalid/';true",
    )
    .await?;
    pause(cx, 120).await;
    ensure!(
        capture(&view, &receiver, 13).await? == state,
        "navigation escaped"
    );
    println!("PASS restore and isolation");
    main.update(cx, |probe, _, cx| {
        probe.view = None;
        cx.notify();
    })?;
    wait_visible(cx, &view, false).await?;
    println!("PASS removal");
    Ok(())
}

fn main() {
    let passed = Rc::new(Cell::new(false));
    let outcome = passed.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        cx.spawn(async move |cx| {
            pause(cx, 35000).await;
            eprintln!("FAIL timed out");
            cx.update(|cx| cx.quit());
        })
        .detach();
        cx.spawn(async move |cx| {
            match exercise(cx).await {
                Ok(()) => {
                    outcome.set(true);
                    println!("PASS complete");
                }
                Err(error) => eprintln!("FAIL {error:#}"),
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    if !passed.get() {
        std::process::exit(1);
    }
}
