use crate::{ExtensionManifest, SchemaVersion};
use anyhow::{Context as _, Result, ensure};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, PartialEq, Eq, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginManifest {
    pub api_version: u32,
    pub capabilities: Vec<Capability>,
    pub views: Vec<View>,
    #[serde(default)]
    pub service: Option<Service>,
    #[serde(default)]
    pub commands: Vec<Command>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Views,
    ActiveFile,
    SaveRead,
    Terminal,
    Service,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    Sidebar,
    Window,
    Tab,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Renderer {
    WebView2,
    Gpui,
}

#[derive(Debug, PartialEq, Eq, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    pub id: String,
    pub title: String,
    pub icon: String,
    pub entry: String,
    pub renderer: Renderer,
    pub placements: Vec<Placement>,
    #[serde(default)]
    pub dock_sides: Vec<Side>,
    pub default_placement: Placement,
    #[serde(default)]
    pub default_dock: Option<Side>,
    #[serde(default)]
    pub requests: Vec<String>,
}

#[derive(Debug, PartialEq, Eq, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    pub program: String,
    pub entry: String,
    pub purpose: String,
    pub language: String,
    pub suffix: String,
    #[serde(default)]
    pub exclude_line_prefixes: Vec<String>,
    pub terminal: Option<String>,
    #[serde(default)]
    pub runtime: bool,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandTarget {
    Document,
    Terminal,
    Interrupt,
    Stop,
    View,
}

#[derive(Debug, PartialEq, Eq, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub id: String,
    pub label: String,
    pub target: CommandTarget,
    pub view: Option<String>,
}

fn unique<T: Ord>(items: &[T]) -> bool {
    items.iter().collect::<BTreeSet<_>>().len() == items.len()
}

fn valid_id(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn valid_label(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 160 && !name.contains(char::is_control)
}

fn resource(name: &str, directory: &str, suffix: &str) -> bool {
    name.starts_with(directory)
        && name.ends_with(suffix)
        && name.len() <= 200
        && name.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with('.')
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
        })
}

impl PluginManifest {
    pub fn resource_directories(&self) -> Vec<&'static str> {
        let mut directories = vec!["ui", "assets"];
        if let Some(service) = &self.service {
            directories.push("backend");
            if service.runtime {
                directories.push("runtime");
            }
        }
        directories
    }

    pub fn allows(&self, permission: Capability) -> bool {
        self.capabilities.contains(&permission)
    }

    pub fn validate(&self, extension: &ExtensionManifest) -> Result<()> {
        ensure!(
            extension.schema_version == SchemaVersion::CURRENT && self.api_version == 1,
            "插件接口版本不受支持"
        );
        ensure!(
            valid_id(&extension.id) && valid_label(&extension.name),
            "插件标识或名称无效"
        );
        Version::parse(&extension.version).context("插件版本无效")?;
        ensure!(
            unique(&self.capabilities) && self.allows(Capability::Views),
            "需要单独声明视图权限"
        );
        ensure!(
            self.service.is_some() == self.allows(Capability::Service),
            "后台声明与服务权限不匹配"
        );
        ensure!(
            !self.views.is_empty() && self.views.len() <= 64,
            "插件视图数量无效"
        );
        let mut ids = BTreeSet::new();
        for view in &self.views {
            ensure!(
                valid_id(&view.id) && ids.insert(&view.id) && valid_label(&view.title),
                "视图标识无效或重复"
            );
            ensure!(view.renderer == Renderer::WebView2, "暂未安装此原生渲染器");
            ensure!(
                resource(&view.entry, "ui/", ".html") && resource(&view.icon, "assets/", ".svg"),
                "视图资源路径无效"
            );
            ensure!(
                unique(&view.placements) && view.placements.contains(&view.default_placement),
                "视图默认位置无效"
            );
            ensure!(
                unique(&view.dock_sides)
                    && view.placements.contains(&Placement::Sidebar) != view.dock_sides.is_empty(),
                "侧栏位置无效"
            );
            if let Some(side) = view.default_dock {
                ensure!(view.dock_sides.contains(&side), "默认停靠侧无效");
            }
            ensure!(
                view.requests.is_empty()
                    || self.service.is_some()
                        && unique(&view.requests)
                        && view.requests.iter().all(|request| valid_id(request)),
                "页面请求缺少授权"
            );
        }
        if let Some(service) = &self.service {
            ensure!(
                self.allows(Capability::ActiveFile)
                    && valid_label(&service.language)
                    && valid_id(&service.suffix)
                    && valid_label(&service.purpose),
                "请声明需要的活动文档权限、语言和后台用途"
            );
            ensure!(
                service.exclude_line_prefixes.len() <= 32
                    && service
                        .exclude_line_prefixes
                        .iter()
                        .all(|prefix| valid_label(prefix)),
                "不支持的排除条件"
            );
            ensure!(
                service.program.eq_ignore_ascii_case(r"D:\nodejs\node.exe")
                    && resource(&service.entry, "backend/", ".mjs"),
                "仅允许本机 Node.js 启动包内的服务"
            );
            ensure!(
                service.terminal.is_some() == self.allows(Capability::Terminal),
                "终端权限不匹配"
            );
            if let Some(client) = &service.terminal {
                ensure!(
                    resource(client, "backend/", ".mjs") && client != &service.entry,
                    "终端客户端无效"
                );
            }
        } else {
            ensure!(
                self.capabilities == [Capability::Views],
                "纯界面插件不允许申请原生能力"
            );
        }

        let mut commands = BTreeSet::new();
        for command in &self.commands {
            ensure!(
                valid_id(&command.id)
                    && valid_label(&command.label)
                    && commands.insert(&command.id),
                "命令无效或重复"
            );
            let authorized = match command.target {
                CommandTarget::Document => self.allows(Capability::SaveRead),
                CommandTarget::Terminal => self.allows(Capability::Terminal),
                CommandTarget::Interrupt | CommandTarget::Stop => self.allows(Capability::Service),
                CommandTarget::View => command.view.as_ref().is_some_and(|id| ids.contains(id)),
            };
            ensure!(
                authorized && (command.target == CommandTarget::View) == command.view.is_some(),
                "命令超出插件权限"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEMO: &str = include_str!("../../../extensions/canvas_demo/extension.toml");

    fn check(text: &str) -> Result<()> {
        let extension: ExtensionManifest = toml::from_str(text)?;
        extension
            .zed_math
            .as_ref()
            .context("missing manifest")?
            .validate(&extension)
    }

    #[test]
    fn optional_and_strict() -> Result<()> {
        let (legacy, _) = DEMO.split_once("[zed_math]").context("missing manifest")?;
        let legacy: ExtensionManifest = toml::from_str(legacy)?;
        assert!(legacy.zed_math.is_none());
        check(DEMO)?;
        for (before, after) in [
            ("api_version = 1", "api_version = 9"),
            ("canvas-demo", "../canvas"),
            ("id = \"canvas\"", "id = \"tools\""),
            ("ui/tools.html", "ui/../backend/main.html"),
            ("assets/tools.svg", "assets\\tools.svg"),
            ("\"views\"", "\"views\", \"terminal\""),
            ("\"views\"", "\"views\", \"service\""),
            ("placements = [\"sidebar\"]", "placements = [\"tab\"]"),
            (
                "default_placement = \"sidebar\"",
                "default_placement = \"window\"",
            ),
            ("default_dock = \"right\"", "default_dock = \"bottom\""),
            ("renderer = \"webview2\"", "renderer = \"gpui\""),
        ] {
            assert!(check(&DEMO.replace(before, after)).is_err(), "{after}");
        }
        Ok(())
    }
}
