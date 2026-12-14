mod browser;

use anyhow::{Context as _, Result, ensure};
pub use browser::WebView;
use gpui::{App, Bounds, FocusHandle, Pixels, Window};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

pub const API_VERSION: u32 = 1;
const MAX_MESSAGE: usize = 128 * 1024;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    pub api: u32,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub payload: Value,
}

impl Message {
    fn parse(raw: &str) -> Result<Self> {
        ensure!(raw.len() <= MAX_MESSAGE, "插件消息超过 128 KiB");
        let message: Self = serde_json::from_str(raw)?;
        ensure!(message.api == API_VERSION, "插件消息版本不匹配");
        ensure!(
            matches!(
                message.kind.as_str(),
                "ready"
                    | "broadcast"
                    | "state"
                    | "restored"
                    | "request"
                    | "move"
                    | "open"
                    | "close"
            ),
            "不支持的插件消息"
        );
        Ok(message)
    }
}

#[derive(Debug)]
pub enum Event {
    Message(Message),
    Focus(bool),
    Accelerator(&'static str),
    Failed(String),
}

#[derive(Clone)]
pub struct Page {
    origin: String,
    uri: String,
    files: Arc<BTreeMap<String, Vec<u8>>>,
}

impl Page {
    pub fn new(package: &str, entry: &str, files: Arc<BTreeMap<String, Vec<u8>>>) -> Result<Self> {
        ensure!(
            !package.is_empty()
                && package.len() <= 63
                && !package.starts_with('-')
                && !package.ends_with('-')
                && package
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'),
            "插件来源标识无效"
        );
        ensure!(
            entry.ends_with(".html") && files.contains_key(entry),
            "缺少插件页面 {entry}"
        );
        for name in files.keys() {
            ensure!(
                name.starts_with("ui/")
                    && name.split('/').all(|part| {
                        !part.is_empty()
                            && !part.starts_with('.')
                            && part
                                .bytes()
                                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
                    }),
                "插件资源路径无效 {name}"
            );
            content_type(name).context("插件资源类型不受支持")?;
        }
        let origin = format!("https://{package}.zed-math.invalid/");
        let uri = format!("{origin}{entry}");
        Ok(Self { origin, uri, files })
    }

    pub fn for_instance(&self, instance: u128) -> Result<Self> {
        // WebView2 shares persistent storage between controllers with the same origin.
        let entry = self
            .uri
            .strip_prefix(&self.origin)
            .context("插件资源来源不匹配")?;
        let origin = format!("https://view-{instance:032x}.invalid/");
        let uri = format!("{origin}{entry}");
        Ok(Self {
            origin,
            uri,
            files: self.files.clone(),
        })
    }

    fn resource(&self, uri: &str) -> Option<(&[u8], &'static str)> {
        let path = uri.strip_prefix(&self.origin)?;
        Some((self.files.get(path)?.as_slice(), content_type(path)?))
    }
}

fn content_type(name: &str) -> Option<&'static str> {
    Some(match name.rsplit_once('.')?.1 {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        _ => return None,
    })
}

pub trait Surface {
    #[cfg(feature = "probe")]
    fn probe(&self) -> WebView;
    fn mount(&self, window: &Window) -> Result<u64>;
    fn unmount(&self) -> Result<()>;
    fn place(
        &self,
        generation: u64,
        bounds: Bounds<Pixels>,
        scale: f32,
        visible: bool,
    ) -> Result<()>;
    fn focus(&self) -> Result<()>;
    fn release_focus(&self) -> Result<()>;
    fn send(&self, message: Value) -> Result<()>;
    fn render(
        &self,
        generation: u64,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::AnyElement;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_only_serves_local_ui_resources() -> Result<()> {
        let files = Arc::new(BTreeMap::from([("ui/index.html".into(), vec![1])]));
        let page = Page::new("one", "ui/index.html", files.clone())?;
        assert!(
            page.resource("https://one.zed-math.invalid/ui/index.html")
                .is_some()
        );
        for uri in [
            "file:///ui/index.html",
            "https://two.zed-math.invalid/ui/index.html",
            "https://one.zed-math.invalid/ui/../ui/index.html",
            "https://one.zed-math.invalid/backend/index.js",
        ] {
            assert!(page.resource(uri).is_none());
        }
        let first = page.for_instance(1)?;
        let other = page.for_instance(2)?;
        assert!(first.resource(&first.uri).is_some());
        assert!(first.resource(&other.uri).is_none());
        assert!(first.resource(&page.uri).is_none());
        assert!(Page::new("x/../", "ui/index.html", files).is_err());
        assert!(Message::parse(r#"{"api":1,"type":"ready"}"#).is_ok());
        for raw in [
            r#"{"api":2,"type":"ready"}"#,
            r#"{"api":1,"type":"exec"}"#,
            r#"{"api":1,"type":"request","project":1}"#,
        ] {
            assert!(Message::parse(raw).is_err());
        }
        assert!(Message::parse(&" ".repeat(MAX_MESSAGE + 1)).is_err());
        Ok(())
    }
}
