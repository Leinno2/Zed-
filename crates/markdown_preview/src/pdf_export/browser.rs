use anyhow::{Context as _, Result, bail, ensure};
use async_tungstenite::{WebSocketStream, client_async, tungstenite::Message};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use gpui::BackgroundExecutor;
use serde_json::{Value, json};
use smol::{future, net::TcpStream, stream::StreamExt as _};
use std::{
    env, fs,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use util::{ResultExt as _, new_std_command, process::Child};

pub(super) struct PrintedPdf {
    pub bytes: Vec<u8>,
    pub missing_images: usize,
}

pub(super) async fn print(html: String, executor: BackgroundExecutor) -> Result<PrintedPdf> {
    let browser = find_browser(installed_browser)?;
    print_with(&browser, html, Duration::from_secs(90), &executor).await
}

fn find_browser(mut locate: impl FnMut(&str, &str) -> Option<PathBuf>) -> Result<PathBuf> {
    locate("chrome.exe", r"Google\Chrome\Application")
        .or_else(|| locate("msedge.exe", r"Microsoft\Edge\Application"))
        .context("PDF export requires Google Chrome or Microsoft Edge")
}

fn installed_browser(executable: &str, folder: &str) -> Option<PathBuf> {
    let roots = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"];
    let known_folder = roots
        .into_iter()
        .filter_map(env::var_os)
        .map(|root| PathBuf::from(root).join(folder).join(executable));
    let registered = [
        windows_registry::CURRENT_USER,
        windows_registry::LOCAL_MACHINE,
    ]
    .into_iter()
    .filter_map(|registry| {
        let key = registry
            .open(format!(
                r"Software\Microsoft\Windows\CurrentVersion\App Paths\{executable}"
            ))
            .ok()?;
        let path = key.get_string("").ok()?;
        Some(PathBuf::from(path.trim_matches('"')))
    });
    known_folder
        .chain(registered)
        .find(|path| path.is_absolute() && path.is_file())
}

async fn print_with(
    browser: &Path,
    html: String,
    timeout: Duration,
    executor: &BackgroundExecutor,
) -> Result<PrintedPdf> {
    let profile = tempfile::Builder::new()
        .prefix("zed-pdf-")
        .tempdir()
        .context("Could not create a temporary browser profile")?;
    let mut command = new_std_command(browser);
    let mut user_data = std::ffi::OsString::from("--user-data-dir=");
    user_data.push(profile.path());
    command.arg(user_data).args([
        "--headless",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-background-networking",
        "--disable-component-update",
        "--disable-sync",
        "--disable-extensions",
        "--disable-breakpad",
        "--host-resolver-rules=MAP * ~NOTFOUND",
        "--remote-debugging-address=127.0.0.1",
        "--remote-debugging-port=0",
        "about:blank",
    ]);
    let mut process = Child::spawn(command, Stdio::null(), Stdio::null(), Stdio::null())
        .with_context(|| format!("Could not start {} for PDF export", browser.display()))?;
    let result = future::or(
        print_in_browser(&mut process, profile.path(), html, executor),
        async {
            executor.timer(timeout).await;
            bail!("PDF export timed out after {} seconds", timeout.as_secs())
        },
    )
    .await;
    // Chrome may still have the profile or its crash database open after Browser.close.
    let start = Instant::now();
    let mut terminating = false;
    while process
        .has_running_processes()?
        .unwrap_or(process.try_status()?.is_none())
    {
        if !terminating && (result.is_err() || start.elapsed() >= Duration::from_secs(2)) {
            process.kill().log_err();
            terminating = true;
        }
        if start.elapsed() >= Duration::from_secs(5) {
            break;
        }
        executor.timer(Duration::from_millis(25)).await;
    }
    drop(process);
    profile
        .close()
        .context("Could not remove the temporary PDF browser profile")
        .log_err();
    result
}

struct DevTools {
    stream: WebSocketStream<TcpStream>,
    next_id: u64,
    session: Option<String>,
}

impl DevTools {
    async fn connect(
        process: &mut Child,
        profile: &Path,
        executor: &BackgroundExecutor,
    ) -> Result<Self> {
        let active_port = profile.join("DevToolsActivePort");
        let (port, path) = loop {
            // Edge can exit its launcher after handing the profile to a child process.
            if let Some(status) = process.try_status()?
                && process.has_running_processes()? != Some(true)
            {
                bail!("The browser exited before PDF export started ({status})");
            }
            match fs::read_to_string(&active_port) {
                Ok(content) => {
                    let mut lines = content.lines();
                    if let (Some(port), Some(path)) = (lines.next(), lines.next()) {
                        ensure!(
                            path.starts_with("/devtools/browser/"),
                            "Invalid browser endpoint"
                        );
                        break (port.parse::<u16>()?, path.to_owned());
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(error).context("Cannot read the browser's local endpoint");
                }
            }
            executor.timer(Duration::from_millis(25)).await;
        };
        let tcp = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await?;
        let (stream, _) = client_async(format!("ws://127.0.0.1:{port}{path}"), tcp).await?;
        Ok(Self {
            stream,
            next_id: 0,
            session: None,
        })
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.next_id += 1;
        let id = self.next_id;
        let mut request = json!({"id": id, "method": method});
        request["params"] = params;
        if let Some(session) = &self.session {
            request["sessionId"] = json!(session);
        }
        self.stream.send(Message::text(request.to_string())).await?;
        drop(request);
        while let Some(message) = self.stream.next().await {
            let Message::Text(text) = message? else {
                continue;
            };
            let mut response: Value = serde_json::from_str(&text)?;
            if response["id"].as_u64() != Some(id) {
                continue;
            }
            if let Some(error) = response.get("error") {
                bail!("Browser failed at {method}: {error}");
            }
            return Ok(response["result"].take());
        }
        bail!("Browser disconnected during {method}")
    }
}

async fn print_in_browser(
    process: &mut Child,
    profile: &Path,
    html: String,
    executor: &BackgroundExecutor,
) -> Result<PrintedPdf> {
    let mut browser = DevTools::connect(process, profile, executor)
        .await
        .context("Could not connect to the PDF browser")?;
    // A background tab in headless Chrome can suspend image.decode() indefinitely.
    let target = browser
        .call("Target.createTarget", json!({"url":"about:blank"}))
        .await?;
    let attached = browser
        .call(
            "Target.attachToTarget",
            json!({"targetId":target["targetId"],"flatten":true}),
        )
        .await?;
    browser.session = Some(
        attached["sessionId"]
            .as_str()
            .context("No browser session")?
            .to_string(),
    );
    browser
        .call("Emulation.setEmulatedMedia", json!({"media":"print"}))
        .await?;
    let frame = browser.call("Page.getFrameTree", json!({})).await?;
    let mut document = json!({"frameId":frame["frameTree"]["frame"]["id"]});
    document["html"] = Value::String(html);
    browser.call("Page.setDocumentContent", document).await?;
    let ready = browser
        .call(
            "Runtime.evaluate",
            json!({
                "expression": PREPARE_PRINT,
                "awaitPromise": true,
                "returnByValue": true
            }),
        )
        .await?;
    let missing_images = ready["result"]["value"]
        .as_u64()
        .context("Could not prepare PDF images and fonts")?;
    let pdf = browser
        .call(
            "Page.printToPDF",
            json!({
                "preferCSSPageSize":true, "printBackground":true, "displayHeaderFooter":false,
                "scale":1, "marginTop":0, "marginBottom":0, "marginLeft":0, "marginRight":0,
                "transferMode":"ReturnAsStream"
            }),
        )
        .await?;
    let handle = pdf["stream"]
        .as_str()
        .context("Browser did not return a PDF stream")?;
    let mut bytes = Vec::new();
    loop {
        let chunk = browser
            .call("IO.read", json!({"handle": handle, "size": 1024*1024}))
            .await?;
        let data = chunk["data"].as_str().context("Missing PDF data")?;
        if chunk["base64Encoded"] == true {
            STANDARD.decode_vec(data, &mut bytes)?;
        } else {
            bytes.extend_from_slice(data.as_bytes());
        }
        if chunk["eof"] == true {
            break;
        }
        ensure!(!data.is_empty(), "Browser returned an empty PDF fragment");
    }
    browser.call("IO.close", json!({"handle":handle})).await?;
    browser.session = None;
    browser.call("Browser.close", json!({})).await.log_err();
    ensure!(
        bytes.starts_with(b"%PDF-") && bytes.trim_ascii_end().ends_with(b"%%EOF"),
        "Browser returned an incomplete PDF"
    );
    Ok(PrintedPdf {
        bytes,
        missing_images: missing_images.try_into()?,
    })
}

const PREPARE_PRINT: &str = r#"
(async () => {
    let missing = 0;
    await Promise.all(Array.from(document.images, async image => {
        try {
            await image.decode();
            if (image.naturalWidth) return;
        } catch {}
        const placeholder = document.createElement('span');
        placeholder.className = 'missing-image';
        placeholder.textContent = image.alt ? '[缺图] ' + image.alt : '[缺图]';
        image.replaceWith(placeholder);
        missing++;
    }));
    await document.fonts.ready;
    return missing;
})()
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_chrome_before_edge_and_report_no_browser() -> Result<()> {
        let mut attempts = Vec::new();
        let browser = find_browser(|name, _| {
            attempts.push(name.to_owned());
            Some(PathBuf::from(name))
        })?;
        assert_eq!(browser, Path::new("chrome.exe"));
        assert_eq!(attempts, ["chrome.exe"]);
        let browser = find_browser(|name, _| (name == "msedge.exe").then(|| PathBuf::from(name)))?;
        assert_eq!(browser, Path::new("msedge.exe"));
        assert!(find_browser(|_, _| None).is_err());
        Ok(())
    }
}
