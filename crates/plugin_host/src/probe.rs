mod matlab;
use super::*;
use gpui::AsyncApp;
use plugin_ui::WebView;
use std::{
    fs::OpenOptions,
    io::Write as _,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
struct ProbeHosts(Vec<WeakEntity<Host>>);
impl Global for ProbeHosts {}

static STARTED: AtomicBool = AtomicBool::new(false);

pub(super) fn hidden() -> bool {
    paths::uses_custom_data_dir()
        && std::env::var("ZED_MATH_ISOLATED_TEST").as_deref() == Ok("1")
        && paths::data_dir().parent() == Some(std::path::Path::new(r"H:\temp\Zed-test\profiles"))
        && paths::data_dir()
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("probe-"))
}

fn record(line: impl AsRef<str>) {
    let path = paths::data_dir().join("probe.log");
    match OpenOptions::new().create(true).append(true).open(path) {
        Ok(mut file) => {
            writeln!(file, "{}", line.as_ref()).log_err();
        }
        Err(error) => log::error!("probe log {error}"),
    }
}

pub(super) fn start(host: WeakEntity<Host>, cx: &mut App) {
    if !hidden() {
        return;
    }
    let Ok(case) = std::env::var("ZED_MATH_PROBE") else {
        return;
    };
    cx.default_global::<ProbeHosts>().0.push(host.clone());
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    record(format!("started {case}"));
    let timeout = if case.starts_with("canvas") {
        60000
    } else if matches!(
        case.as_str(),
        "matlab-transfer" | "matlab-windows" | "matlab-restart"
    ) {
        650000
    } else {
        330000
    };
    cx.spawn(async move |cx| {
        pause(cx, timeout).await;
        record("FAIL timeout");
        cx.update(|cx| cx.quit());
    })
    .detach();
    cx.spawn(async move |cx| {
        let result = run(host, &case, cx).await;
        match result {
            Ok(()) => record("PASS complete"),
            Err(error) => record(format!("FAIL {error:#}")),
        }
        cx.update(|cx| cx.quit());
    })
    .detach();
}

async fn pause(cx: &AsyncApp, millis: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(millis))
        .await;
}

fn intent(host: &Entity<Host>, key: &str, intent: Intent, cx: &mut AsyncApp) -> Result<()> {
    let window = host.read_with(cx, |host, _| host.home);
    window.update(cx, |_, window, cx| {
        host.update(cx, |host, cx| host.handle(key, intent, window, cx))
    })?
}

async fn visible(
    host: &Entity<Host>,
    key: &str,
    expected: Layout,
    cx: &AsyncApp,
) -> Result<WebView> {
    let mut detail = String::new();
    for _ in 0..125 {
        pause(cx, 80).await;
        let result = host.read_with(cx, |host, cx| -> Result<Option<WebView>> {
            let slot = host.slots.get(key).context("missing UI")?;
            let widget = slot.widget.read(cx);
            detail = format!(
                "{key} layout {:?} opened={} ready={} moving={} generation={} error={}",
                widget.layout,
                widget.open,
                widget.ready,
                widget.moving,
                widget.generation,
                widget.has_error()
            );
            if widget.ready
                && widget.layout == expected
                && !widget.moving
                && let Some(browser) = widget.browser.as_ref()
            {
                let web = browser.probe();
                let geometry = web.geometry()?;
                detail.push_str(&format!(" {geometry:?}"));
                if geometry.0 {
                    return Ok(Some(web));
                }
            }
            Ok(None)
        })?;
        if let Some(web) = result {
            record(format!("visible {detail}"));
            return Ok(web);
        }
    }
    bail!("visibility {detail}")
}

async fn evaluate(browser: &WebView, expression: &str) -> Result<Value> {
    let response = browser.inspect("Runtime.evaluate",json!({"expression":expression,"returnByValue":true,"awaitPromise":false,"timeout":2500})).await?;
    ensure!(
        response.get("exceptionDetails").is_none(),
        "script {response}"
    );
    Ok(response["result"]["value"].clone())
}

async fn run(host: WeakEntity<Host>, case: &str, cx: &mut AsyncApp) -> Result<()> {
    let host = host.upgrade().context("no host")?;
    let tools = view_key("canvas-demo", "tools");
    let canvas = view_key("canvas-demo", "canvas");
    let registration = if case.starts_with("canvas") {
        canvas.clone()
    } else {
        view_key("matlab-math", "workspace")
    };
    for _ in 0..140 {
        pause(cx, 100).await;
        if host.read_with(cx, |host, cx| {
            host.slots.contains_key(&registration)
                || case == "no-grant"
                    && cx
                        .global::<Plugins>()
                        .0
                        .read(cx)
                        .errors
                        .contains_key("matlab-math")
        }) {
            break;
        }
    }
    let (workspace, home) = host.read_with(cx, |host, _| (host.workspace.clone(), host.home));
    let workspace = workspace.upgrade().context("no workspace")?;
    if let Some(id) = std::env::var_os("ZED_MATH_PROBE_ROOT") {
        record(format!(
            "tracked fixture {:?}",
            std::path::Path::new(&id).file_name()
        ));
    }
    pause(cx, 1150).await;
    home.update(cx, |_, window, cx| {
        record(format!(
            "main visible={} size={:?} active={} restoring={} active_item={}",
            window.is_visible(),
            window.viewport_size(),
            window.is_window_active(),
            workspace.read(cx).is_restoring(),
            workspace.read(cx).active_item(cx).is_some()
        ));
        if !window.is_visible() {
            cx.spawn(async move |cx| {
                loop {
                    pause(cx, 90).await;
                    if home
                        .update(cx, |_, window, cx| {
                            window.refresh();
                            window.draw(cx).clear(cx);
                            for handle in cx.windows() {
                                if handle != home && handle.downcast::<Container>().is_some() {
                                    handle
                                        .update(cx, |_, popup, cx| {
                                            popup.refresh();
                                            popup.draw(cx).clear(cx);
                                        })
                                        .log_err();
                                }
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
    })?;
    record(format!(
        "checking registration modal={}",
        home.update(cx, |_, window, cx| workspace
            .update(cx, |workspace, cx| workspace.has_active_modal(window, cx)))?
    ));
    if case == "matlab-transient" {
        return matlab::transient(host, workspace, home, cx).await;
    }
    if !case.starts_with("canvas") {
        return matlab::run_test(&host, &workspace, home, case, cx).await;
    }
    ensure!(
        intent(&host, &tools, Intent::Move(Placement::Window, None), cx).is_err(),
        "restricted placement"
    );
    let left = Layout {
        placement: Placement::Sidebar,
        side: Side::Left,
    };
    let right = Layout {
        placement: Placement::Sidebar,
        side: Side::Right,
    };
    if case == "canvas-restore" {
        let layouts = host.read_with(cx, |host, cx| {
            [&tools, &canvas].map(|key| host.slots.get(key).map(|slot| slot.widget.read(cx).layout))
        });
        ensure!(
            layouts == [Some(left), Some(right)],
            "unexpected restored layouts {layouts:?}"
        );
        for (command, view, layout) in [
            ("open-tools", &tools, left),
            ("open-canvas", &canvas, right),
        ] {
            home.update(cx, |_, window, cx| {
                window.dispatch_action(
                    Box::new(RunCommand {
                        plugin: "canvas-demo".to_owned(),
                        command: command.to_owned(),
                    }),
                    cx,
                )
            })?;
            visible(&host, view, layout, cx).await?;
        }
        let widths = home.update(cx, |_, window, cx| {
            let workspace = workspace.read(cx);
            [workspace.left_dock(), workspace.right_dock()]
                .map(|dock| dock.read(cx).stored_active_panel_size(window, cx))
        })?;
        ensure!(
            widths == [Some(px(315.)), Some(px(418.))],
            "restored widths {widths:?}"
        );
        record("PASS layout and independent widths restored across process restart");
        return Ok(());
    }
    intent(&host, &tools, Intent::Open { focus: false }, cx)?;
    let toolbar = visible(&host, &tools, left, cx).await?;
    intent(
        &host,
        &canvas,
        Intent::Move(Placement::Sidebar, Some(Side::Right)),
        cx,
    )?;
    let view = visible(&host, &canvas, right, cx).await?;
    let view_origin = evaluate(&view, "location.origin").await?;
    let toolbar_origin = evaluate(&toolbar, "location.origin").await?;
    evaluate(
        &toolbar,
        "localStorage.setItem('scope-test','toolbar'); true",
    )
    .await?;
    ensure!(
        evaluate(&view, "localStorage.getItem('scope-test')===null").await? == true
            && view_origin != toolbar_origin,
        "different views share browser storage"
    );
    record("PASS separate browser origins and storage");
    ensure!(toolbar.geometry()?.0, "toolbar hidden");
    let dock_keys = workspace.read_with(cx, |workspace, cx| {
        [workspace.left_dock(), workspace.right_dock()].map(|dock| {
            dock.read(cx)
                .visible_panel()
                .and_then(|panel| panel.instance_key(cx))
        })
    });
    ensure!(
        dock_keys == [Some(tools.clone()), Some(canvas.clone())],
        "dock identities {dock_keys:?}"
    );
    evaluate(&toolbar, "document.getElementById('node-8').click(); true").await?;
    pause(cx, 200).await;
    ensure!(
        evaluate(&view, "capture().selected").await? == 8,
        "cross-view broadcast"
    );
    evaluate(&view,"draft.focus();draft.value='项目甲';draft.setSelectionRange(0,2);zoomTo(1.4);scrolling.scrollTo(34,70);true").await?;
    pause(cx, 180).await;
    let original = evaluate(&view, "capture()").await?;
    record("PASS two docks, placement restrictions and broadcast");
    for (index, layout) in [
        Layout {
            placement: Placement::Window,
            ..right
        },
        Layout {
            placement: Placement::Tab,
            ..right
        },
        right,
        Layout {
            placement: Placement::Tab,
            ..right
        },
    ]
    .into_iter()
    .enumerate()
    {
        intent(&host, &canvas, Intent::Move(layout.placement, None), cx)?;
        let current = visible(&host, &canvas, layout, cx).await?;
        pause(cx, 160).await;
        ensure!(
            evaluate(&current, "location.origin").await? == view_origin,
            "browser recreated on move"
        );
        let next = evaluate(&current, "capture()").await?;
        ensure!(
            original == next,
            "move {index} state mismatch {:?} {:?} {} {}",
            original["scroll"],
            next["scroll"],
            next["draft"],
            next["selected"]
        );
        ensure!(toolbar.geometry()?.0, "toolbar lost");
    }
    record("PASS sidebar, window, tab, sidebar, tab");
    home.update(cx, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let pane = workspace.active_pane().clone();
            workspace.split_and_move(pane, workspace::SplitDirection::Right, window, cx);
        })
    })?;
    pause(cx, 420).await;
    let count = workspace.read_with(cx, |workspace, _| workspace.panes().len());
    record(host.read_with(cx, |host, cx| {
        let detail = host.slots.get(&canvas).map(|slot| {
            let widget = slot.widget.read(cx);
            let tab = if let Some(Target::Tab(tab)) = &slot.target {
                Some(tab.entity_id())
            } else {
                None
            };
            (widget.ready, widget.open, widget.generation, tab)
        });
        let items = workspace
            .read(cx)
            .panes()
            .iter()
            .map(|pane| pane.read(cx).active_item().map(|item| item.item_id()))
            .collect::<Vec<_>>();
        format!("split {detail:?} {items:?} {:?}", view.geometry())
    }));
    ensure!(
        count >= 2 && view.geometry()?.0,
        "split count {count}, geometry {:?}",
        view.geometry()?
    );
    ensure!(
        evaluate(&view, "capture()").await? == original,
        "split state"
    );
    record("PASS split");
    home.update(cx, |_, window, cx| {
        window.dispatch_action(cx.build_action("command_palette::Toggle", None)?, cx);
        anyhow::Ok(())
    })??;
    pause(cx, 550).await;
    let modal = home.update(cx, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.has_active_modal(window, cx))
    })?;
    record(format!(
        "palette modal={modal}, canvas={:?} toolbar={:?}",
        view.geometry()?,
        toolbar.geometry()?
    ));
    ensure!(
        modal && !view.geometry()?.0 && !toolbar.geometry()?.0,
        "command palette occlusion failed"
    );
    home.update(cx, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.hide_modal(window, cx))
    })?;
    pause(cx, 300).await;
    ensure!(view.geometry()?.0, "canvas hidden after modal");
    intent(
        &host,
        &canvas,
        Intent::Move(Placement::Sidebar, Some(Side::Left)),
        cx,
    )?;
    let same_side = visible(&host, &canvas, left, cx).await?;
    ensure!(
        !toolbar.geometry()?.0 && same_side.geometry()?.0,
        "two active views on one side"
    );
    intent(
        &host,
        &canvas,
        Intent::Move(Placement::Sidebar, Some(Side::Right)),
        cx,
    )?;
    visible(&host, &canvas, right, cx).await?;
    intent(&host, &tools, Intent::Open { focus: true }, cx)?;
    visible(&host, &tools, left, cx).await?;
    ensure!(
        evaluate(&view, "capture()").await? == original,
        "switch docks"
    );
    record("PASS dock switch and state");
    let widths = home.update(cx, |_, window, cx| {
        let left = workspace.read(cx).left_dock().clone();
        let right = workspace.read(cx).right_dock().clone();
        left.update(cx, |dock, cx| {
            dock.resize_panel_sizes(Some(px(315.)), None, window, cx)
        });
        right.update(cx, |dock, cx| {
            dock.resize_panel_sizes(Some(px(418.)), None, window, cx)
        });
        [left, right].map(|dock| dock.read(cx).stored_active_panel_size(window, cx))
    })?;
    ensure!(
        widths == [Some(px(315.)), Some(px(418.))],
        "not independent {widths:?}"
    );
    pause(cx, 1200).await;
    record("PASS dock widths");

    if std::env::var("ZED_MATH_PROBE").as_deref() == Ok("canvas-update") {
        record("WAIT invalid");
        for _ in 0..60 {
            pause(cx, 100).await;
            if cx.update(|cx| {
                cx.global::<Plugins>()
                    .0
                    .read(cx)
                    .errors
                    .contains_key("canvas-demo")
            }) {
                break;
            }
        }
        ensure!(
            cx.update(|cx| cx
                .global::<Plugins>()
                .0
                .read(cx)
                .errors
                .contains_key("canvas-demo")),
            "invalid update not rejected"
        );
        ensure!(
            evaluate(&view, "capture()").await? == original,
            "invalid update changed original"
        );
        record("WAIT update");
        let prior = host.read_with(cx, |host, _| {
            host.slots.get(&canvas).map(|slot| slot.widget.entity_id())
        });
        for _ in 0..95 {
            pause(cx, 100).await;
            if host.read_with(cx, |host, _| {
                host.slots
                    .get(&canvas)
                    .is_some_and(|slot| Some(slot.widget.entity_id()) != prior)
            }) {
                break;
            }
        }
        let replacement = visible(&host, &canvas, right, cx).await?;
        ensure!(
            evaluate(&replacement, "document.title").await? == "升级后的画布",
            "reload failed"
        );
        evaluate(&replacement, "document.getElementById('plus').click();true").await?;
        ensure!(
            evaluate(&replacement, "capture().zoom").await? == 1.2,
            "new interaction not loaded"
        );
        record("WAIT uninstall");
        for _ in 0..95 {
            pause(cx, 100).await;
            if host.read_with(cx, |host, _| !host.slots.contains_key(&canvas)) {
                break;
            }
        }
        ensure!(
            host.read_with(cx, |host, _| !host.slots.contains_key(&canvas)
                && !host.slots.contains_key(&tools)),
            "uninstall"
        );
        ensure!(
            !replacement.geometry()?.0,
            "stale controller after uninstall"
        );
        record("PASS retained old UI, updated behavior, uninstall");
        return Ok(());
    }
    intent(&host, &canvas, Intent::Close, cx)?;
    intent(&host, &tools, Intent::Close, cx)?;
    pause(cx, 350).await;
    ensure!(!view.geometry()?.0 && !toolbar.geometry()?.0, "removal");
    Ok(())
}
