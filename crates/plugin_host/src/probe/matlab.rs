use super::*;
use crate::service::Instance;
use editor::{Editor, SelectionEffects};
use gpui::Focusable as _;
use language::Point;
use terminal::Terminal;
use terminal_view::terminal_panel::TerminalPanel;

const ID: &str = "matlab-math";

fn command(host: &Entity<Host>, name: &str, cx: &mut AsyncApp) -> Result<()> {
    let home = host.read_with(cx, |host, _| host.home);
    home.update(cx, |_, window, cx| {
        host.update(cx, |host, cx| {
            host.command(
                &RunCommand {
                    plugin: ID.into(),
                    command: name.into(),
                },
                window,
                cx,
            );
        })
    })
}

async fn ready(
    instance: &Entity<Instance>,
    version: u64,
    attempts: usize,
    cx: &AsyncApp,
) -> Result<Value> {
    for _ in 0..attempts {
        let status = instance.read_with(cx, |instance, _| instance.status.clone());
        if status["idle"] == true && status["version"].as_u64() >= Some(version) {
            return Ok(status);
        }
        ensure!(
            status["phase"] != "OFFLINE" && status["phase"] != "CLOSED",
            "unexpected {status}"
        );
        pause(cx, 100).await;
    }
    bail!(
        "timeout waiting for snapshot {version}, status {}",
        instance.read_with(cx, |instance, _| instance.status.clone())
    )
}

async fn condition(web: &WebView, expression: &str, cx: &AsyncApp) -> Result<()> {
    record(format!("check {expression}"));
    for attempt in 0..70 {
        let evaluation = evaluate(web, expression);
        let timeout = cx.background_executor().timer(Duration::from_secs(4));
        futures::pin_mut!(evaluation);
        let value = match futures::future::select(evaluation, timeout).await {
            futures::future::Either::Left((result, _)) => result?,
            futures::future::Either::Right(_) => bail!("webview timed out {expression}"),
        };
        if value == true {
            return Ok(());
        }
        if attempt == 15 {
            record(format!("pending check {}",evaluate(web,"[document.body.innerText.slice(0,140),capture(),status.phase,lastSnapshot,scroll.scrollTop,scroll.clientHeight]").await?));
        }
        pause(cx, 110).await;
    }
    bail!(
        "missing {expression}, page {}",
        evaluate(web, "document.body.innerText.slice(0,360)").await?
    )
}

async fn terminal(instance: &Entity<Instance>, cx: &AsyncApp) -> Result<Entity<Terminal>> {
    for _ in 0..130 {
        if let Some(terminal) = instance.read_with(cx, |instance, _| {
            instance.terminal.as_ref().and_then(WeakEntity::upgrade)
        }) {
            return Ok(terminal);
        }
        pause(cx, 100).await;
    }
    bail!("terminal client did not appear")
}

fn contents(terminal: &Entity<Terminal>, cx: &AsyncApp) -> String {
    terminal.read_with(cx, |terminal, _| {
        terminal
            .last_content()
            .cells
            .iter()
            .map(|cell| cell.character())
            .collect::<String>()
    })
}

fn input(terminal: &Entity<Terminal>, line: &str, cx: &mut AsyncApp) {
    terminal.update(cx, |terminal, _| {
        terminal.input(format!("{line}\r").into_bytes())
    });
}

async fn shortcut(
    home: AnyWindowHandle,
    instance: &Entity<Instance>,
    keys: &'static str,
    version: u64,
    cx: &mut AsyncApp,
) -> Result<()> {
    let keystroke = gpui::Keystroke::parse(keys)?;
    let handled = home.update(cx, |_, window, cx| window.dispatch_keystroke(keystroke, cx))?;
    ensure!(handled, "trial binding was not dispatched {keys}");
    ready(instance, version, 150, cx).await?;
    record(format!("PASS trial key {keys} snapshot {version}"));
    Ok(())
}

async fn execute(
    host: &Entity<Host>,
    instance: &Entity<Instance>,
    name: &str,
    version: u64,
    cx: &mut AsyncApp,
) -> Result<()> {
    command(host, name, cx)?;
    ready(instance, version, 150, cx).await?;
    record(format!("PASS {name} snapshot {version}"));
    Ok(())
}

pub(super) async fn run_test(
    host: &Entity<Host>,
    workspace: &Entity<Workspace>,
    home: AnyWindowHandle,
    case: &str,
    cx: &mut AsyncApp,
) -> Result<()> {
    let root = PathBuf::from(std::env::var("ZED_MATH_PROBE_ROOT")?);
    ensure!(
        root.starts_with(r"H:\temp\Zed-test\tests")
            && root
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("probe-")),
        "unexpected fixture"
    );
    let workspace_key = view_key(ID, "workspace");
    let viewer_key = view_key(ID, "viewer");
    let registered = host.read_with(cx, |host, _| host.slots.contains_key(&workspace_key));
    ensure!(
        registered == (case != "no-grant"),
        "registration={registered}"
    );
    let editor = workspace
        .read_with(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
        .context("missing editor")?;
    let language = editor.read_with(cx, |editor, cx| {
        editor.buffer().read(cx).as_singleton().and_then(|buffer| {
            buffer
                .read(cx)
                .language()
                .map(|language| language.name().to_string())
        })
    });
    record(format!("language={language:?}, registered={registered}"));
    if matches!(case, "untrusted" | "objective" | "no-grant") {
        pause(cx, 1800).await;
        ensure!(
            cx.update(|cx| Instance::find(home, ID, cx)).is_none(),
            "unexpected service"
        );
        record(format!("PASS {case} did not launch"));
        return Ok(());
    }
    ensure!(
        language.as_deref() == Some("MATLAB"),
        "language not recognized"
    );
    if matches!(case, "matlab-missing" | "matlab-license") {
        for _ in 0..80 {
            if host.read_with(cx, |host, _| host.suppressed.contains(ID)) {
                break;
            }
            pause(cx, 80).await;
        }
        ensure!(
            host.read_with(cx, |host, _| host.suppressed.contains(ID))
                && cx.update(|cx| Instance::find(home, ID, cx)).is_none(),
            "startup error did not stop the service"
        );
        ensure!(
            editor.read_with(cx, |editor, cx| !editor.read_only(cx)),
            "editor disabled by failure"
        );
        record(format!(
            "PASS {case} stopped without retry, editor available"
        ));
        return Ok(());
    }
    let service = cx
        .update(|cx| Instance::find(home, ID, cx))
        .context("activation did not start service")?;
    let client = terminal(&service, cx).await?;
    pause(cx, 1200).await;
    record(format!(
        "terminal text {:?}",
        contents(&client, cx)
            .trim()
            .chars()
            .take(80)
            .collect::<String>()
    ));
    let terminal_count = workspace.read_with(cx, |workspace, cx| {
        workspace.panel::<TerminalPanel>(cx).map(|panel| {
            panel
                .read(cx)
                .panes()
                .into_iter()
                .map(|pane| pane.read(cx).items_len())
                .sum::<usize>()
        })
    });
    ensure!(
        terminal_count == Some(1),
        "terminal count {terminal_count:?}"
    );
    ensure!(
        client.read_with(cx, |terminal, _| terminal.task().is_some_and(|task| task
            .spawned_task
            .env
            .is_empty()
            && task.status == terminal::TaskStatus::Running)),
        "terminal client not running"
    );
    let focused = home.update(cx, |_, window, cx| {
        editor.focus_handle(cx).contains_focused(window, cx)
    })?;
    ensure!(focused, "editor lost focus");
    record("PASS one terminal, private connection and retained editor focus");
    if case == "matlab-safety" {
        ensure!(
            service.read_with(cx, |service, _| service.status["phase"] == "STARTING"),
            "slow startup case needs a starting session"
        );
        home.update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                    selections.select_ranges([Point::new(0, 0)..Point::new(0, 6)])
                })
            })
        })?;
        command(host, "run-selection", cx)?;
        pause(cx, 500).await;
        ensure!(!host.read_with(cx, |host, _| host.saving), "save pending");
        home.update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                    selections.select_ranges([Point::new(0, 0)..Point::new(0, 0)])
                })
            })
        })?;
    }
    let status = ready(&service, 0, 1750, cx).await?;
    if case == "matlab-safety" {
        ensure!(status["first"] == true, "stale selection submitted");
        record("PASS changed selection during startup rejected without execution");
    }
    ensure!(
        status["first"] == true && status["folder"] == json!(root),
        "startup {status}"
    );
    ensure!(
        host.read_with(cx, |host, _| host
            .slots
            .get(&workspace_key)
            .is_some_and(|slot| slot.target.is_none())),
        "premature workspace"
    );
    record(format!(
        "PASS ready PID {} before first execution",
        status["pid"]
    ));
    let right = Layout {
        placement: Placement::Sidebar,
        side: Side::Right,
    };
    let tab = Layout {
        placement: Placement::Tab,
        side: Side::Left,
    };
    if matches!(case, "matlab-transfer" | "matlab-refusal") {
        return transfer_suite(
            host,
            workspace,
            &service,
            &client,
            case == "matlab-refusal",
            cx,
        )
        .await;
    }
    if case == "matlab-restart" {
        return restart_suite(host, workspace, &editor, &service, &root, cx).await;
    } else if case == "matlab-windows" {
        windows_suite(workspace, &service, &client, cx).await?;
    } else if case == "matlab-safety" {
        safety_suite(host, &editor, &service, &root, cx).await?;
    } else if case == "matlab-data" {
        data_suite(host, &editor, &service, &client, cx).await?;
    } else if matches!(case, "matlab-crash" | "matlab-fault") {
        input(&client, "prior=123;", cx);
        ready(&service, 1, 150, cx).await?;
        let web = visible(host, &workspace_key, right, cx).await?;
        condition(
            &web,
            "items.some(v=>v.name==='prior' && v.value==='123')",
            cx,
        )
        .await?;
        if case == "matlab-fault" {
            input(&client, "unknownResult = input('Hold: ');", cx);
            phase(&service, "INPUT", cx).await?;
            service.read_with(cx, |instance, _| {
                instance.send(json!({"type":"failure-probe"}))
            })?;
        } else {
            input(&client, "exit", cx);
        }
        for _ in 0..560 {
            if cx.update(|cx| Instance::find(home, ID, cx)).is_none() {
                break;
            }
            pause(cx, 100).await;
        }
        condition(
            &web,
            "status.phase==='OFFLINE' && lastSnapshot===1 && items.some(v=>v.name==='prior')",
            cx,
        )
        .await?;
        pause(cx, 1000).await;
        ensure!(
            cx.update(|cx| Instance::find(home, ID, cx)).is_none()
                && host.read_with(cx, |host, _| host.suppressed.contains(ID)),
            "unexpected retry after exit"
        );
        record("PASS disconnected session marked offline, no automatic rerun");
        return Ok(());
    } else if case == "matlab-input" {
        input_suite(host, workspace, &service, client, cx).await?;
    } else {
        home.update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| editor.set_text("x = 1:5;\n", window, cx))
        })?;
        ensure!(
            std::fs::read_to_string(root.join("start_values.m"))?.contains("x = 0;"),
            "fixture not dirty"
        );
        shortcut(home, &service, "ctrl-alt-r", 1, cx).await?;
        ensure!(
            std::fs::read_to_string(root.join("start_values.m"))?.contains("x = 1:5;"),
            "disk not saved"
        );
        let web = visible(host, &workspace_key, right, cx).await?;
        condition(
            &web,
            "items.some(v=>v.name==='x' && v.size.join(',')==='1,5')",
            cx,
        )
        .await?;
        let opened = home
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_abs_path(root.join("steps.m"), Default::default(), window, cx)
                })
            })?
            .await?;
        let steps = opened.downcast::<Editor>().context("not an editor")?;
        pause(cx, 650).await;
        home.update(cx, |_, window, cx| {
            steps.update(cx, |editor, cx| {
                editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                    selections.select_ranges([Point::new(2, 0)..Point::new(2, 9)])
                });
            })
        })?;
        shortcut(home, &service, "ctrl-alt-s", 2, cx).await?;
        home.update(cx, |_, window, cx| {
            steps.update(cx, |editor, cx| {
                editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                    selections.select_ranges([Point::new(5, 0)..Point::new(5, 0)])
                });
            })
        })?;
        shortcut(home, &service, "ctrl-alt-e", 3, cx).await?;
        shortcut(home, &service, "ctrl-alt-t", 3, cx).await?;
        pause(cx, 450).await;
        ensure!(
            terminal(&service, cx).await? == client,
            "shortcut duplicated terminal"
        );
        input(&client, "m", cx);
        ready(&service, 4, 140, cx).await?;
        condition(&web,"items.some(v=>v.name==='m' && v.value==='11') && items.some(v=>v.name==='y' && v.value==='[1, 4, 9, 16, 25]')",cx).await?;
        pause(cx, 300).await;
        ensure!(
            contents(&client, cx).contains("11"),
            "no 11 in real terminal"
        );
        record("PASS four commands, same terminal, m=11");
        input(&client, "signal=reshape(1:96000,48000,2);", cx);
        ready(&service, 5, 160, cx).await?;
        condition(
            &web,
            "!!document.querySelector('tr[data-name=signal] button')",
            cx,
        )
        .await?;
        evaluate(
            &web,
            "document.querySelector('tr[data-name=signal] button').click();true",
        )
        .await?;
        let viewer = visible(host, &viewer_key, tab, cx).await?;
        condition(&viewer, "element('r0c1')?.title==='48001'", cx).await?;
        evaluate(&viewer, "scroll.scrollTop=scroll.scrollHeight;true").await?;
        condition(&viewer, "element('r47999c1')?.title==='96000'", cx).await?;
        evaluate(&viewer, "element('r47999c1').click();true").await?;
        record("PASS first and last matrix page");
        intent(host, &viewer_key, Intent::Move(Placement::Window, None), cx)?;
        let viewer = visible(
            host,
            &viewer_key,
            Layout {
                placement: Placement::Window,
                ..tab
            },
            cx,
        )
        .await?;
        condition(
            &viewer,
            "capture().selected?.row===47999 && element('r47999c1')?.title==='96000'",
            cx,
        )
        .await?;
        input(&client, "signal(end,2)=12345;", cx);
        ready(&service, 6, 160, cx).await?;
        condition(&viewer, "element('r47999c1')?.title==='12345'", cx).await?;
        let reopened = home
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_abs_path(root.join("steps.m"), Default::default(), window, cx)
                })
            })?
            .await?
            .downcast::<Editor>()
            .context("steps not reopened")?;
        let line = "signal(end,2) = 12346;";
        let steps_text = format!(
            "%% first\n{line}\n%% second\nsignal(end,2) = 12347;\n%% third\nsignal(end,2) = 12348;\n"
        );
        home.update(cx, |_, window, cx| {
            reopened.update(cx, |editor, cx| editor.set_text(steps_text, window, cx))
        })?;
        execute(host, &service, "run-script", 7, cx).await?;
        condition(&viewer, "element('r47999c1')?.title==='12348'", cx).await?;
        for (row, end, command, snapshot, expected) in [
            (1, u32::try_from(line.len())?, "run-selection", 8, "12346"),
            (2, 0, "run-section", 9, "12347"),
        ] {
            home.update(cx, |_, window, cx| {
                reopened.update(cx, |editor, cx| {
                    editor.change_selections(
                        SelectionEffects::no_scroll(),
                        window,
                        cx,
                        |selections| {
                            selections.select_ranges([Point::new(row, 0)..Point::new(row, end)])
                        },
                    );
                })
            })?;
            execute(host, &service, command, snapshot, cx).await?;
            condition(
                &viewer,
                &format!(
                    "element('r47999c1')?.title==='{expected}' && capture().selected?.row===47999"
                ),
                cx,
            )
            .await?;
        }
        input(
            &client,
            "assert(signal(end,2)==12347); fprintf('CHECK_%d\\n',signal(end,2));",
            cx,
        );
        ready(&service, 10, 160, cx).await?;
        pause(cx, 220).await;
        ensure!(
            contents(&client, cx).contains("CHECK_12347"),
            "matrix disagrees with terminal"
        );
        record(
            "PASS all four paths refreshed the detached page and kept selection, MATLAB confirmed 12347",
        );
        input(&client, "signal=signal(1:100,:);", cx);
        ready(&service, 11, 160, cx).await?;
        condition(
            &viewer,
            "page?.size[0]===100 && !!element('r99c1') && !element('r47999c1')",
            cx,
        )
        .await?;
        input(&client, "clear signal", cx);
        ready(&service, 12, 160, cx).await?;
        condition(&viewer, "!variable && !element('r99c1') && !selected", cx).await?;
        record("PASS detached viewer, same-size refresh, resize and clear");
        intent(host, &viewer_key, Intent::Close, cx)?;
        intent(host, &workspace_key, Intent::Close, cx)?;
        input(&client, "disp(m);", cx);
        ready(&service, 13, 160, cx).await?;
        pause(cx, 400).await;
        ensure!(
            host.read_with(cx, |host, _| host
                .slots
                .get(&workspace_key)
                .is_some_and(|slot| slot.target.is_none())),
            "workspace reopened"
        );
        record("PASS no repeated auto-open");
    }
    command(host, "stop", cx)?;
    for _ in 0..340 {
        if cx.update(|cx| Instance::find(home, ID, cx)).is_none() {
            break;
        }
        pause(cx, 100).await;
    }
    ensure!(
        service.read_with(cx, |service, _| service.status["phase"] == "CLOSED"),
        "shutdown was not confirmed"
    );
    record("PASS managed session stopped");
    Ok(())
}
async fn next_service(home: AnyWindowHandle, cx: &mut AsyncApp) -> Result<Entity<Instance>> {
    for _ in 0..120 {
        if let Some(instance) = cx.update(|cx| Instance::find(home, ID, cx)) {
            return Ok(instance);
        }
        pause(cx, 100).await;
    }
    bail!("no activation on opening file")
}

async fn restart_suite(
    host: &Entity<Host>,
    workspace: &Entity<Workspace>,
    original: &Entity<Editor>,
    service: &Entity<Instance>,
    root: &std::path::Path,
    cx: &mut AsyncApp,
) -> Result<()> {
    let home = host.read_with(cx, |host, _| host.home);
    let session = service.read_with(cx, |instance, _| instance.status["session"].clone());
    command(host, "stop", cx)?;
    phase(service, "CLOSED", cx).await?;
    pause(cx, 1300).await;
    ensure!(
        cx.update(|cx| Instance::find(home, ID, cx)).is_none(),
        "stop restarted service"
    );
    home.update(cx, |_, window, cx| {
        let pane = workspace.read(cx).active_pane().clone();
        pane.update(cx, |pane, cx| {
            pane.remove_item(original.entity_id(), false, true, window, cx)
        });
    })?;
    pause(cx, 450).await;
    home.update(cx, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_abs_path(root.join("start_values.m"), Default::default(), window, cx)
        })
    })?
    .await?;
    let reopened = next_service(home, cx).await?;
    let client = terminal(&reopened, cx).await?;
    let status = ready(&reopened, 0, 1750, cx).await?;
    ensure!(
        status["session"] != session && status["first"] == true,
        "stale session"
    );
    input(&client, "start_values", cx);
    ready(&reopened, 1, 150, cx).await?;
    let web = visible(
        host,
        &view_key(ID, "workspace"),
        Layout {
            placement: Placement::Sidebar,
            side: Side::Right,
        },
        cx,
    )
    .await?;
    condition(&web, "items.some(v=>v.name==='x' && v.value==='0')", cx).await?;
    command(host, "stop", cx)?;
    phase(&reopened, "CLOSED", cx).await?;
    record(
        "PASS stop stayed stopped, reopening file started fresh, first terminal command opened the workspace",
    );
    Ok(())
}

async fn windows_suite(
    workspace: &Entity<Workspace>,
    primary: &Entity<Instance>,
    client: &Entity<Terminal>,
    cx: &mut AsyncApp,
) -> Result<()> {
    let state = workspace.read_with(cx, |workspace, _| workspace.app_state().clone());
    let folder = PathBuf::from(std::env::var("ZED_MATH_PROBE_ROOT")? + "-other");
    let project = cx.update(|cx| {
        project::Project::local(
            state.client.clone(),
            state.managed_resources.clone(),
            state.user_store.clone(),
            state.languages.clone(),
            state.fs.clone(),
            None,
            Default::default(),
            cx,
        )
    });
    project
        .update(cx, |project, cx| {
            project.create_worktree(folder.clone(), true, cx)
        })
        .await?;
    let other = cx
        .update(|cx| {
            let mut options = (state.build_window_options)(None, cx);
            options.show = false;
            options.focus = false;
            cx.open_window(options, move |window, cx| {
                let workspace = cx.new(|cx| Workspace::new(None, project, state, window, cx));
                cx.new(|cx| workspace::MultiWorkspace::new(workspace, window, cx))
            })
        })
        .await?;
    other
        .update(cx, |multi, window, cx| {
            multi.workspace().update(cx, |workspace, cx| {
                workspace.open_abs_path(
                    folder.join("start_values.m"),
                    Default::default(),
                    window,
                    cx,
                )
            })
        })?
        .await?;
    let handle = other.into();
    let secondary = next_service(handle, cx).await?;
    let other_client = terminal(&secondary, cx).await?;
    let first = primary.read_with(cx, |instance, _| instance.status.clone());
    input(client, "markerA=101; answer=input('Window A: ','s');", cx);
    phase(primary, "INPUT", cx).await?;
    let second = ready(&secondary, 0, 1750, cx).await?;
    ensure!(
        first["pid"] != second["pid"]
            && first["session"] != second["session"]
            && second["folder"] == json!(folder),
        "sessions shared"
    );
    input(
        &other_client,
        "markerB=202; assert(~exist('markerA','var')); answer=input('Window B: ','s');",
        cx,
    );
    phase(&secondary, "INPUT", cx).await?;
    record(format!(
        "PASS separate Zed windows and MATLAB processes {} {}",
        first["pid"], second["pid"]
    ));
    other.update(cx, |_, window, _| window.remove_window())?;
    for _ in 0..520 {
        if cx.update(|cx| Instance::find(handle, ID, cx)).is_none() {
            break;
        }
        pause(cx, 100).await;
    }
    ensure!(
        secondary.read_with(cx, |service, _| service.status["phase"] == "CLOSED"),
        "window B did not shut down"
    );
    ensure!(
        primary.read_with(cx, |service, _| service.status["phase"] == "INPUT"),
        "window A interrupted"
    );
    input(client, "done", cx);
    ready(primary, 1, 150, cx).await?;
    input(
        client,
        "assert(strcmp(answer,'done') && markerA==101 && ~exist('markerB','var')); disp(markerA+980);",
        cx,
    );
    let final_state = ready(primary, 2, 150, cx).await?;
    pause(cx, 250).await;
    ensure!(
        contents(client, cx).contains("1081") && final_state["pid"] == first["pid"],
        "window A session not preserved"
    );
    record("PASS closing busy B preserved A input and variable scope");
    Ok(())
}

async fn phase(service: &Entity<Instance>, expected: &str, cx: &AsyncApp) -> Result<()> {
    for _ in 0..140 {
        if service.read_with(cx, |service, _| service.status["phase"] == expected) {
            return Ok(());
        }
        pause(cx, 80).await;
    }
    bail!(
        "did not reach phase {expected}: {}",
        service.read_with(cx, |service, _| service.status.clone())
    )
}

async fn detach_client(
    workspace: &Entity<Workspace>,
    home: AnyWindowHandle,
    client: Entity<Terminal>,
    cx: &mut AsyncApp,
) -> Result<()> {
    let weak = client.downgrade();
    home.update(cx, |_, window, cx| {
        let panel = workspace
            .read(cx)
            .panel::<TerminalPanel>(cx)
            .context("terminal panel missing")?;
        let (pane, id) = panel
            .read(cx)
            .panes()
            .into_iter()
            .find_map(|pane| {
                pane.read(cx).items().find_map(|item| {
                    item.downcast::<terminal_view::TerminalView>()
                        .and_then(|view| {
                            (view.read(cx).terminal() == &client)
                                .then_some((pane.clone(), view.entity_id()))
                        })
                })
            })
            .context("terminal tab missing")?;
        pane.update(cx, |pane, cx| pane.remove_item(id, false, true, window, cx));
        anyhow::Ok(())
    })??;
    drop(client);
    for _ in 0..70 {
        if weak.upgrade().is_none() {
            return Ok(());
        }
        pause(cx, 50).await;
    }
    bail!("client retained after tab close")
}

async fn input_suite(
    host: &Entity<Host>,
    workspace: &Entity<Workspace>,
    service: &Entity<Instance>,
    client: Entity<Terminal>,
    cx: &mut AsyncApp,
) -> Result<()> {
    let home = host.read_with(cx, |host, _| host.home);
    let key = view_key(ID, "workspace");
    let original = service.read_with(cx, |service, _| service.status.clone());
    input(&client, "start_values", cx);
    ready(service, 1, 180, cx).await?;
    let right = Layout {
        placement: Placement::Sidebar,
        side: Side::Right,
    };
    let web = visible(host, &key, right, cx).await?;
    condition(&web, "items.some(v=>v.name==='x' && v.value==='0')", cx).await?;
    record("PASS first execution from ConPTY");
    home.update(cx, |_, window, cx| {
        window.dispatch_action(cx.build_action("editor::RestartLanguageServer", None)?, cx);
        anyhow::Ok(())
    })??;
    pause(cx, 550).await;
    let first_id = client.entity_id();
    input(
        &client,
        "count=0;disp('BEFORE');pause(7);count=count+1;disp('AFTER');",
        cx,
    );
    phase(service, "BUSY", cx).await?;
    intent(host, &key, Intent::Close, cx)?;
    detach_client(workspace, home, client, cx).await?;
    pause(cx, 600).await;
    ensure!(
        service.read_with(cx, |service, _| service.status["busy"] == true),
        "lost background calculation"
    );
    command(host, "terminal", cx)?;
    let client = terminal(service, cx).await?;
    ensure!(client.entity_id() != first_id, "not a fresh client");
    phase(service, "BUSY", cx).await?;
    pause(cx, 350).await;
    detach_client(workspace, home, client, cx).await?;
    let after = ready(service, 2, 160, cx).await?;
    ensure!(
        after["pid"] == original["pid"] && after["session"] == original["session"],
        "changed session"
    );
    command(host, "terminal", cx)?;
    let client = terminal(service, cx).await?;
    pause(cx, 1250).await;
    let output = contents(&client, cx);
    ensure!(
        output.matches("AFTER").count() == 1 && !output.contains("BEFORE"),
        "wrong replay {output}"
    );
    input(&client, "assert(count==1);disp(count+40);", cx);
    ready(service, 3, 120, cx).await?;
    pause(cx, 450).await;
    ensure!(contents(&client, cx).contains("41"), "count not one");
    ensure!(
        host.read_with(cx, |host, _| host
            .slots
            .get(&key)
            .is_some_and(|slot| slot.target.is_none())),
        "workspace reopened"
    );
    record("PASS idle and busy reconnect, LS restart, same PID and once-only replay");
    input(&client, "answer=input('Number: ');disp(answer+5);", cx);
    phase(service, "INPUT", cx).await?;
    detach_client(workspace, home, client, cx).await?;
    command(host, "terminal", cx)?;
    let client = terminal(service, cx).await?;
    pause(cx, 1300).await;
    ensure!(
        contents(&client, cx).contains("Number:"),
        "input prompt lost"
    );
    input(&client, "32", cx);
    ready(service, 4, 130, cx).await?;
    pause(cx, 300).await;
    ensure!(
        contents(&client, cx).contains("37"),
        "incorrect response to input"
    );
    input(&client, "name=input('Name: ','s');", cx);
    phase(service, "INPUT", cx).await?;
    input(&client, "试验甲", cx);
    ready(service, 5, 120, cx).await?;
    input(&client, "for index=1:3", cx);
    phase(service, "COMPLETING_BLOCK", cx).await?;
    input(&client, "square=index^2;", cx);
    pause(cx, 350).await;
    input(&client, "end", cx);
    ready(service, 6, 120, cx).await?;
    input(&client, "pause", cx);
    phase(service, "PAUSE", cx).await?;
    input(&client, "", cx);
    ready(service, 7, 120, cx).await?;
    input(&client, "pause(35);unexpected=1;", cx);
    phase(service, "BUSY", cx).await?;
    pause(cx, 600).await;
    client.update(cx, |client, _| client.input(vec![3]));
    ready(service, 8, 140, cx).await?;
    input(
        &client,
        "assert(count==1 && square==9 && ~exist('unexpected','var'));disp(218+3);",
        cx,
    );
    ready(service, 9, 150, cx).await?;
    pause(cx, 400).await;
    ensure!(
        contents(&client, cx).contains("221"),
        "interrupt did not recover"
    );
    command(host, "workspace", cx)?;
    let web = visible(host, &key, right, cx).await?;
    condition(&web,"items.some(v=>v.name==='name'&&v.value==='试验甲') && items.some(v=>v.name==='square'&&v.value==='9')",cx).await?;
    record(
        "PASS real terminal prompt reconnect, Chinese text, multiline, pause, Ctrl+C and resumed execution",
    );
    Ok(())
}

async fn prompt_state(home: AnyWindowHandle, expected: bool, cx: &mut AsyncApp) -> Result<()> {
    for _ in 0..120 {
        if home.update(cx, |_, window, _| window.has_active_prompt())? == expected {
            pause(cx, 300).await;
            return Ok(());
        }
        pause(cx, 85).await;
    }
    bail!("prompt state did not become {expected}");
}

async fn answer(home: AnyWindowHandle, action: &str, cx: &mut AsyncApp) -> Result<()> {
    home.update(cx, |_, window, cx| {
        ensure!(window.has_active_prompt(), "no pending prompt");
        window.dispatch_action(cx.build_action(action, None)?, cx);
        anyhow::Ok(())
    })??;
    pause(cx, 350).await;
    Ok(())
}

async fn changed_session(
    home: AnyWindowHandle,
    previous: &Entity<Instance>,
    target: &Entity<Host>,
    cx: &mut AsyncApp,
) -> Result<Entity<Instance>> {
    for _ in 0..380 {
        if let Some(current) = cx.update(|cx| Instance::find(home, ID, cx))
            && &current != previous
        {
            ensure!(
                previous.read_with(cx, |old, _| old.status["phase"] == "CLOSED"),
                "replacement before old exit"
            );
            ensure!(
                current.read_with(cx, |current, _| current.owner.entity_id()
                    == target.entity_id()),
                "owner mismatch"
            );
            return Ok(current);
        }
        pause(cx, 100).await;
    }
    bail!(
        "transfer timeout, old status {}",
        previous.read_with(cx, |old, _| old.status.clone())
    )
}

async fn transfer_suite(
    host: &Entity<Host>,
    workspace: &Entity<Workspace>,
    service: &Entity<Instance>,
    client: &Entity<Terminal>,
    refusal: bool,
    cx: &mut AsyncApp,
) -> Result<()> {
    use workspace::{MultiWorkspace, OpenMode, PathList};
    let home = host.read_with(cx, |host, _| host.home);
    let folder = PathBuf::from(std::env::var("ZED_MATH_PROBE_ROOT")? + "-other");
    let multi = home
        .update(cx, |_, window, _| window.root::<MultiWorkspace>().flatten())?
        .context("multi-workspace unavailable")?;
    let old = service.read_with(cx, |service, _| service.status.clone());
    let detached = if refusal {
        None
    } else {
        input(client, "scopeA=[101 102];", cx);
        ready(service, 1, 160, cx).await?;
        let web = visible(
            host,
            &view_key(ID, "workspace"),
            Layout {
                placement: Placement::Sidebar,
                side: Side::Right,
            },
            cx,
        )
        .await?;
        condition(
            &web,
            "!!document.querySelector('tr[data-name=scopeA] button')",
            cx,
        )
        .await?;
        evaluate(
            &web,
            "document.querySelector('tr[data-name=scopeA] button').click();true",
        )
        .await?;
        let key = view_key(ID, "viewer");
        let viewer = visible(
            host,
            &key,
            Layout {
                placement: Placement::Tab,
                side: Side::Left,
            },
            cx,
        )
        .await?;
        condition(&viewer, "element('r0c0')?.title==='101'", cx).await?;
        intent(host, &key, Intent::Move(Placement::Window, None), cx)?;
        let viewer = visible(
            host,
            &key,
            Layout {
                placement: Placement::Window,
                side: Side::Left,
            },
            cx,
        )
        .await?;
        condition(&viewer, "element('r0c1')?.title==='102'", cx).await?;
        Some(viewer)
    };
    input(client, "markerA=101; answer=input('Project A: ','s');", cx);
    phase(service, "INPUT", cx).await?;
    let other = home
        .update(cx, |_, window, cx| {
            multi.update(cx, |multi, cx| {
                multi.retain_active_workspace(cx);
                multi.find_or_create_local_workspace(
                    PathList::new(std::slice::from_ref(&folder)),
                    None,
                    None,
                    OpenMode::Activate,
                    None,
                    window,
                    cx,
                )
            })
        })?
        .await?;
    ensure!(workspace != &other, "projects were merged");
    home.update(cx, |_, window, cx| {
        other.update(cx, |workspace, cx| {
            workspace.open_abs_path(folder.join("browse.txt"), Default::default(), window, cx)
        })
    })?
    .await?;
    pause(cx, 1000).await;
    let target = cx
        .update(|cx| {
            cx.global::<ProbeHosts>()
                .0
                .iter()
                .filter_map(WeakEntity::upgrade)
                .find(|host| host.read(cx).workspace.entity_id() == other.entity_id())
        })
        .context("project B host")?;
    ensure!(
        service.read_with(cx, |service, _| service.status["phase"] == "INPUT"
            && service.status["pid"] == old["pid"]
            && !service.asking),
        "browsing affected session"
    );
    record("PASS same window, browsing project B preserves A");
    home.update(cx, |_, window, cx| {
        other.update(cx, |workspace, cx| {
            workspace.open_abs_path(
                folder.join("start_values.m"),
                Default::default(),
                window,
                cx,
            )
        })
    })?
    .await?;
    prompt_state(home, true, cx).await?;
    answer(home, "menu::Confirm", cx).await?;
    prompt_state(home, false, cx).await?;
    ensure!(
        target.read_with(cx, |host, _| host.suppressed.contains(ID)),
        "did not suppress retry"
    );
    ensure!(
        service.read_with(cx, |service, _| service.status["phase"] == "INPUT"
            && service.status["folder"] == old["folder"]),
        "request leaked to A"
    );
    home.update(cx, |_, window, cx| {
        multi.update(cx, |multi, cx| {
            multi.retain_active_workspace(cx);
            multi.activate(workspace.clone(), None, window, cx);
        })
    })?;
    pause(cx, 600).await;
    home.update(cx, |_, window, cx| {
        multi.update(cx, |multi, cx| {
            multi.activate(other.clone(), None, window, cx)
        })
    })?;
    pause(cx, 800).await;
    ensure!(
        !home.update(cx, |_, window, _| window.has_active_prompt())?,
        "automatic retry after keep"
    );
    record("PASS keep old, no repeated prompt or cross-project command");
    command(&target, "terminal", cx)?;
    prompt_state(home, true, cx).await?;
    answer(home, "menu::Cancel", cx).await?;
    prompt_state(home, false, cx).await?;
    ensure!(
        service.read_with(cx, |service, _| service.status["phase"] == "INPUT"),
        "escape interrupted"
    );
    record("PASS manual retry and escape");
    command(&target, "terminal", cx)?;
    prompt_state(home, true, cx).await?;
    answer(home, "menu::SelectNext", cx).await?;
    answer(home, "menu::Confirm", cx).await?;
    prompt_state(home, false, cx).await?;
    if refusal {
        pause(cx, 11100).await;
        ensure!(
            cx.update(|cx| Instance::find(home, ID, cx)).as_ref() == Some(service),
            "new session despite failed interrupt"
        );
        ensure!(
            target.read_with(cx, |host, _| host.suppressed.contains(ID)),
            "B did not receive refusal"
        );
        ensure!(
            service.read_with(cx, |service, _| service.status["phase"] == "INPUT"
                && service.status["pid"] == old["pid"]),
            "old session lost after timeout"
        );
        home.update(cx, |_, window, cx| {
            multi.update(cx, |multi, cx| {
                multi.activate(workspace.clone(), None, window, cx)
            })
        })?;
        pause(cx, 550).await;
        input(client, "retained", cx);
        ready(service, 1, 120, cx).await?;
        input(
            client,
            "assert(markerA==101 && strcmp(answer,'retained')); disp(101+202);",
            cx,
        );
        ready(service, 2, 120, cx).await?;
        pause(cx, 450).await;
        ensure!(
            contents(client, cx).contains("303"),
            "could not continue original session"
        );
        record(
            "PASS injected interrupt timeout kept original live MATLAB, no command to B, continued input",
        );
        command(host, "stop", cx)?;
        phase(service, "CLOSED", cx).await?;
        return Ok(());
    }
    let second = changed_session(home, service, &target, cx).await?;
    record("PASS interrupt then wait for owned MATLAB shutdown before new launch");
    let b = ready(&second, 0, 1750, cx).await?;
    ensure!(
        b["folder"] == json!(folder) && b["session"] != old["session"] && b["first"] == true,
        "new session incorrect {b}"
    );
    execute(&target, &second, "run-script", 1, cx).await?;
    let key = view_key(ID, "workspace");
    let web = visible(
        &target,
        &key,
        Layout {
            placement: Placement::Sidebar,
            side: Side::Right,
        },
        cx,
    )
    .await?;
    condition(
        &web,
        "items.length===1 && items.some(v=>v.name==='markerB' && v.value==='202')",
        cx,
    )
    .await?;
    record("PASS B independent workspace values");
    let detached = detached.context("no A viewer at handover")?;
    condition(
        &detached,
        "status.phase==='CLOSED' && !variable && !page && !selected && !element('r0c0')",
        cx,
    )
    .await?;
    ensure!(evaluate(&detached, "!document.body.innerText.includes('markerB') && !document.body.innerText.includes('202')").await? == true, "B data reached A viewer");
    record("PASS detached A viewer cleared, did not subscribe to B");
    home.update(cx, |_, window, cx| {
        multi.update(cx, |multi, cx| {
            multi.activate(workspace.clone(), None, window, cx)
        })
    })?;
    let third = changed_session(home, &second, host, cx).await?;
    ensure!(
        !home.update(cx, |_, window, _| window.has_active_prompt())?,
        "idle handover prompted"
    );
    let a = ready(&third, 0, 1750, cx).await?;
    ensure!(
        a["folder"] == old["folder"] && a["first"] == true && a["session"] != old["session"],
        "old snapshot leaked"
    );
    record(format!(
        "PASS idle switch back to A, new owner PID {} for window close test",
        a["pid"]
    ));
    Ok(())
}

async fn safety_suite(
    host: &Entity<Host>,
    editor: &Entity<Editor>,
    service: &Entity<Instance>,
    root: &std::path::Path,
    cx: &mut AsyncApp,
) -> Result<()> {
    let home = host.read_with(cx, |host, _| host.home);
    let path = root.join("start_values.m");
    ensure!(
        std::fs::canonicalize(&path)?.starts_with(r"\\?\H:\temp\Zed-test\tests"),
        "fixture outside test directory"
    );
    let original = std::fs::read_to_string(&path)?;
    let unused = |cx: &AsyncApp| {
        service.read_with(cx, |instance, _| {
            instance.status["version"] == 0
                && instance.status["first"] == true
                && instance.status["idle"] == true
        })
    };
    let set_text = |code: &'static str, cx: &mut AsyncApp| {
        home.update(cx, |_, window, cx| {
            editor.update(cx, |editor, cx| editor.set_text(code, window, cx))
        })
    };
    command(host, "run-selection", cx)?;
    pause(cx, 1000).await;
    ensure!(unused(cx), "empty selection ran");
    record("PASS empty selection did not evaluate");
    set_text("unexpected = 44;\n", cx)?;
    let permissions = std::fs::metadata(&path)?.permissions();
    let mut locked = permissions.clone();
    locked.set_readonly(true);
    std::fs::set_permissions(&path, locked)?;
    let result = command(host, "run-script", cx);
    pause(cx, 900).await;
    std::fs::set_permissions(&path, permissions)?;
    result?;
    ensure!(
        unused(cx) && std::fs::read_to_string(&path)? == original,
        "read-only document executed or overwritten"
    );
    record("PASS read-only dirty file unchanged, no execution");
    pause(cx, 400).await;
    home.update(cx, |_, window, cx| {
        host.update(cx, |host, cx| {
            host.command(
                &RunCommand {
                    plugin: ID.into(),
                    command: "run-script".into(),
                },
                window,
                cx,
            )
        });
        editor.update(cx, |editor, cx| {
            editor.set_text("unexpected = 45;\n", window, cx)
        });
    })?;
    pause(cx, 900).await;
    ensure!(
        unused(cx) && std::fs::read_to_string(&path)? == original,
        "changed content was submitted or saved"
    );
    record("PASS edit while waiting to save aborted");
    set_text("saved = 77;   \n", cx)?;
    command(host, "run-script", cx)?;
    pause(cx, 1250).await;
    let formatted = std::fs::read_to_string(&path)?.replace("\r\n", "\n");
    ensure!(
        unused(cx) && formatted == "saved = 77;\n",
        "formatter mismatch {formatted:?}"
    );
    record("PASS formatter changed bytes, saved but did not run");
    execute(host, service, "run-script", 1, cx).await?;
    let web = visible(
        host,
        &view_key(ID, "workspace"),
        Layout {
            placement: Placement::Sidebar,
            side: Side::Right,
        },
        cx,
    )
    .await?;
    condition(
        &web,
        "items.length===1 && items.some(v=>v.name==='saved' && v.value==='77')",
        cx,
    )
    .await?;
    set_text("unexpected = 100;\n", cx)?;
    std::fs::write(&path, b"outside = 1;\n")?;
    pause(cx, 900).await;
    let conflicted = editor.read_with(cx, |editor, cx| {
        editor
            .buffer()
            .read(cx)
            .as_singleton()
            .is_some_and(|buffer| buffer.read(cx).has_conflict())
    });
    ensure!(conflicted, "disk conflict not detected");
    command(host, "run-script", cx)?;
    pause(cx, 800).await;
    ensure!(
        service.read_with(cx, |service, _| service.status["version"] == 1)
            && std::fs::read_to_string(&path)? == "outside = 1;\n",
        "overwrote external change"
    );
    record("PASS manual retry uses saved version, disk conflict left external change untouched");
    Ok(())
}

async fn screenshot(web: &WebView, name: &str) -> Result<()> {
    let capture = web
        .inspect("Page.captureScreenshot", json!({"format":"png"}))
        .await?;
    let data = capture["data"].as_str().context("no screenshot")?;
    std::fs::write(paths::data_dir().join(format!("{name}.b64")), data)?;
    Ok(())
}

async fn data_suite(
    host: &Entity<Host>,
    editor: &Entity<Editor>,
    service: &Entity<Instance>,
    client: &Entity<Terminal>,
    cx: &mut AsyncApp,
) -> Result<()> {
    let home = host.read_with(cx, |host, _| host.home);
    let source = "across = [10 20 30];\ndown = across';\nnotes = table([1;2], [\"实验甲\";\"同学乙\"], 'VariableNames', {'序号','说明'}, 'RowNames', {'甲组','乙组'});\nx=1:5;\nf=figure('Name','Zed Math 2D','NumberTitle','off','WindowStyle','normal','WindowState','minimized');\ncurve=plot(x,x.^2,'-o'); grid on; drawnow;\nd=datatip(curve,3,9); assert(isequal(d.DataIndex,3)); zoom(1.12); pan on; drawnow;\nplotCheck=double(isgraphics(f) && strcmp(f.Visible,'on') && isequal(d.DataIndex,3)); close(f);\n";
    home.update(cx, |_, window, cx| {
        editor.update(cx, |editor, cx| editor.set_text(source, window, cx))
    })?;
    command(host, "run-script", cx)?;
    ready(service, 1, 900, cx).await?;
    let list = view_key(ID, "workspace");
    let key = view_key(ID, "viewer");
    let right = Layout {
        placement: Placement::Sidebar,
        side: Side::Right,
    };
    let tab = Layout {
        placement: Placement::Tab,
        side: Side::Left,
    };
    let web = visible(host, &list, right, cx).await?;
    condition(&web,"items.some(v=>v.name==='plotCheck' && v.value==='1') && items.some(v=>v.name==='notes' && v.type==='table')",cx).await?;
    screenshot(&web, "workspace").await?;
    record("PASS native 2D figure from saved script with data tip, zoom and pan");
    evaluate(
        &web,
        "document.querySelector('tr[data-name=across] button').click();true",
    )
    .await?;
    let viewer = visible(host, &key, tab, cx).await?;
    condition(
        &viewer,
        "page?.size.join(',')==='1,3' && element('r0c2')?.title==='30'",
        cx,
    )
    .await?;
    evaluate(
        &web,
        "document.querySelector('tr[data-name=down] button').click();true",
    )
    .await?;
    condition(
        &viewer,
        "page?.size.join(',')==='3,1' && element('r2c0')?.title==='30' && !element('r0c2')",
        cx,
    )
    .await?;
    evaluate(
        &web,
        "document.querySelector('tr[data-name=notes] button').click();true",
    )
    .await?;
    condition(&viewer,"page?.type==='table' && page.headers.join(',')==='序号,说明' && page.labels.join(',')==='甲组,乙组' && element('r1c1')?.title==='同学乙'",cx).await?;
    evaluate(&viewer, "element('r1c1').click();true").await?;
    condition(&viewer,"!element('r1c1').isContentEditable && !document.querySelector('input,textarea,[contenteditable=true]') && element('value').textContent==='同学乙'",cx).await?;
    screenshot(&viewer, "table").await?;
    record(
        "PASS row and column orientation, table row names, headers, Chinese cells and read-only selection",
    );
    intent(
        host,
        &key,
        Intent::Move(Placement::Sidebar, Some(Side::Left)),
        cx,
    )?;
    let viewer = visible(
        host,
        &key,
        Layout {
            placement: Placement::Sidebar,
            side: Side::Left,
        },
        cx,
    )
    .await?;
    condition(
        &viewer,
        "capture().selected?.row===1 && element('r1c1')?.title==='同学乙'",
        cx,
    )
    .await?;
    input(
        client,
        "assert(notes{2,2}==\"同学乙\"); notes{2,2}=\"试验丙\";",
        cx,
    );
    ready(service, 2, 160, cx).await?;
    condition(
        &viewer,
        "element('r1c1')?.title==='试验丙' && element('value').textContent==='试验丙'",
        cx,
    )
    .await?;
    input(client, "clear notes", cx);
    ready(service, 3, 160, cx).await?;
    condition(&viewer, "!variable && !element('r1c1') && !selected", cx).await?;
    input(client, "notes=single([12 34]);", cx);
    ready(service, 4, 160, cx).await?;
    condition(
        &web,
        "items.some(v=>v.name==='notes' && v.type==='single')",
        cx,
    )
    .await?;
    condition(&viewer, "!variable && !element('r1c1')", cx).await?;
    evaluate(
        &web,
        "document.querySelector('tr[data-name=notes] button').click();true",
    )
    .await?;
    condition(
        &viewer,
        "page?.type==='single' && element('r0c1')?.title==='34' && !element('r1c1')",
        cx,
    )
    .await?;
    record("PASS selection migrated, table refreshed, old data discarded after type change");
    intent(host, &key, Intent::Close, cx)?;
    intent(host, &list, Intent::Close, cx)?;
    input(
        client,
        "g=figure('Name','Zed Math 3D','NumberTitle','off','WindowStyle','normal','WindowState','minimized'); surf(peaks(24)); rotate3d on; view(50,35); drawnow; [azimuth,elevation]=view; chartCheck=double(isgraphics(g) && norm([azimuth,elevation]-[50 35])<1e-8); close(g);",
        cx,
    );
    ready(service, 5, 750, cx).await?;
    command(host, "workspace", cx)?;
    let web = visible(host, &list, right, cx).await?;
    condition(
        &web,
        "items.some(v=>v.name==='chartCheck' && v.value==='1')",
        cx,
    )
    .await?;
    record("PASS native 3D figure via ConPTY while views closed, rotated and closed");
    Ok(())
}

pub(super) async fn transient(
    host: Entity<Host>,
    workspace: Entity<Workspace>,
    home: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> Result<()> {
    use workspace::{MultiWorkspace, OpenMode, PathList};
    let first = PathBuf::from(std::env::var("ZED_MATH_PROBE_ROOT")?);
    let second = PathBuf::from(std::env::var("ZED_MATH_PROBE_ROOT")? + "-other");
    let multi = home
        .update(cx, |_, window, _| window.root::<MultiWorkspace>().flatten())?
        .context("missing window")?;
    let service = cx
        .update(|cx| Instance::find(home, ID, cx))
        .context("no service")?;
    let client = terminal(&service, cx).await?;
    let status = ready(&service, 0, 1750, cx).await?;
    input(&client, "counter=47; reply=input('Continue: ','s');", cx);
    phase(&service, "INPUT", cx).await?;
    let key = view_key(ID, "workspace");
    intent(&host, &key, Intent::Close, cx)?;
    detach_client(&workspace, home, client, cx).await?;
    let initial = workspace.entity_id();
    let old_workspace = workspace.downgrade();
    let select = |folder: &std::path::Path, cx: &mut AsyncApp| {
        home.update(cx, |_, window, cx| {
            multi.update(cx, |multi, cx| {
                multi.find_or_create_local_workspace(
                    PathList::new(&[folder.to_path_buf()]),
                    None,
                    None,
                    OpenMode::Activate,
                    None,
                    window,
                    cx,
                )
            })
        })
    };
    let browser = select(&second, cx)?.await?;
    home.update(cx, |_, window, cx| {
        browser.update(cx, |workspace, cx| {
            workspace.open_abs_path(second.join("browse.txt"), Default::default(), window, cx)
        })
    })?
    .await?;
    drop(host);
    drop(workspace);
    pause(cx, 1300).await;
    ensure!(
        multi.read_with(cx, |multi, _| multi
            .workspaces()
            .all(|workspace| workspace.entity_id() != initial)),
        "transient workspace remained pinned"
    );
    ensure!(
        service.read_with(cx, |service, _| service.status["phase"] == "INPUT"
            && service.status["pid"] == status["pid"]),
        "transient switch ended session"
    );
    record(format!(
        "PASS detached transient A, workspace released={}",
        old_workspace.upgrade().is_none()
    ));
    let returned = select(&first, cx)?.await?;
    ensure!(
        returned.entity_id() != initial,
        "workspace was not recreated"
    );
    home.update(cx, |_, window, cx| {
        returned.update(cx, |workspace, cx| {
            workspace.open_abs_path(first.join("start_values.m"), Default::default(), window, cx)
        })
    })?
    .await?;
    pause(cx, 1400).await;
    ensure!(
        !home.update(cx, |_, window, _| window.has_active_prompt())?,
        "prompt to return to own session"
    );
    ensure!(
        cx.update(|cx| Instance::find(home, ID, cx)) == Some(service.clone()),
        "lost original service"
    );
    let client = terminal(&service, cx).await?;
    pause(cx, 550).await;
    ensure!(
        contents(&client, cx).contains("Continue:"),
        "missing prompt after recreated workspace"
    );
    input(&client, "done", cx);
    ready(&service, 1, 100, cx).await?;
    input(
        &client,
        "assert(strcmp(reply,'done')); disp(counter*23)",
        cx,
    );
    let state = ready(&service, 2, 120, cx).await?;
    pause(cx, 420).await;
    ensure!(
        contents(&client, cx).contains("1081") && state["pid"] == status["pid"],
        "variables lost"
    );
    record("PASS same window recreated project A, input and variables reattached");
    service.update(cx, |service, _| service.close("idle"))?;
    phase(&service, "CLOSED", cx).await?;
    Ok(())
}
