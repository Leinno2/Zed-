use anyhow::{Context as _, Result, ensure};
use extension::{
    ExtensionManifest,
    plugin::{PluginManifest, View},
};
use plugin_ui::Page;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Write as _,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
};

pub(crate) struct Package {
    pub id: Arc<str>,
    pub name: String,
    pub version: Arc<str>,
    service_files: BTreeMap<String, Vec<u8>>,
    pub manifest: PluginManifest,
    pub digest: String,
    pages: BTreeMap<String, Page>,
    icons: BTreeMap<String, String>,
}

const REPARSE_POINT: u32 = 0x400;
const MAX_BYTES: usize = 64 * 1024 * 1024;

fn read_file(path: &Path, remaining: &mut usize) -> Result<Vec<u8>> {
    let metadata = path.symlink_metadata()?;
    ensure!(
        metadata.file_attributes() & REPARSE_POINT == 0 && metadata.is_file(),
        "禁止读取重解析点或非文件"
    );
    ensure!(metadata.len() <= *remaining as u64, "插件包过大");
    let bytes = fs::read(path)?;
    *remaining = remaining.checked_sub(bytes.len()).context("插件包过大")?;
    Ok(bytes)
}

fn read_directory(
    base: &Path,
    directory: &Path,
    files: &mut BTreeMap<String, Vec<u8>>,
    remaining: &mut usize,
) -> Result<()> {
    ensure!(
        directory.symlink_metadata()?.file_attributes() & REPARSE_POINT == 0,
        "不允许链接资源目录"
    );
    for item in fs::read_dir(directory)? {
        let path = item?.path();
        let relative = path
            .strip_prefix(base)?
            .to_str()
            .context("无效资源文件名")?
            .replace('\\', "/");
        ensure!(
            relative.len() <= 240
                && relative.is_ascii()
                && !relative.contains(char::is_control)
                && relative.split('/').count() <= 16
                && files.len() < 2048,
            "插件资源数量或名称超限"
        );
        if path.symlink_metadata()?.is_dir() {
            read_directory(base, &path, files, remaining)?;
        } else {
            let bytes = read_file(&path, remaining)?;
            files.insert(relative, bytes);
        }
    }
    Ok(())
}

impl Package {
    pub fn load(directory: PathBuf, expected: &ExtensionManifest, grants: &Path) -> Result<Self> {
        let mut remaining = MAX_BYTES;
        let manifest = read_file(&directory.join("extension.toml"), &mut remaining)?;
        let actual: ExtensionManifest = toml::from_str(std::str::from_utf8(&manifest)?)?;
        ensure!(
            actual.id == expected.id
                && actual.version == expected.version
                && actual.zed_math == expected.zed_math,
            "加载时插件已改变"
        );
        let plugin = actual.zed_math.as_ref().context("插件清单缺失")?;
        plugin.validate(&actual)?;
        if plugin.service.is_some() {
            ensure!(
                directory.symlink_metadata()?.file_attributes() & REPARSE_POINT == 0,
                "后台必须从本地安装包运行"
            );
        }
        let mut files = BTreeMap::from([("extension.toml".to_string(), manifest)]);
        for folder in plugin.resource_directories() {
            read_directory(
                &directory,
                &directory.join(folder),
                &mut files,
                &mut remaining,
            )
            .with_context(|| format!("无法读取插件资源 {folder}"))?;
        }

        let mut digest = Sha256::new();
        for (name, bytes) in &files {
            digest.update(format!("{} {name}\n", hex::encode(Sha256::digest(bytes))));
        }
        let digest = hex::encode(digest.finalize());
        if let Some(service) = &plugin.service {
            ensure!(files.contains_key(&service.entry), "缺少插件后台");
            if let Some(client) = &service.terminal {
                ensure!(files.contains_key(client), "缺少插件终端");
            }
            let granted = fs::read_to_string(grants.join(format!("{}.sha256", actual.id)))
                .context("尚未授权此插件的本机服务")?;
            ensure!(granted.trim() == digest, "插件包已改变，需重新授权本机服务");
        }
        let mut icons = BTreeMap::new();
        for view in &plugin.views {
            let icon = files
                .remove(&view.icon)
                .or_else(|| {
                    icons
                        .get(&view.icon)
                        .map(|icon: &String| icon.as_bytes().to_vec())
                })
                .context("缺少视图图标")?;
            ensure!(icon.len() <= 32 * 1024, "视图图标过大");
            let icon = String::from_utf8(icon)?;
            let lower = icon.to_ascii_lowercase();
            ensure!(
                lower.trim_start().starts_with("<svg")
                    && lower.contains("</svg>")
                    && ![
                        "<script",
                        "<!entity",
                        "<image",
                        "href",
                        "url(",
                        "<foreignobject",
                        "<style"
                    ]
                    .iter()
                    .any(|term| lower.contains(term)),
                "视图图标格式无效"
            );
            icons.insert(view.icon.clone(), icon);
        }
        let service_files = files
            .extract_if(.., |name, _| {
                name.starts_with("backend/") || name.starts_with("runtime/")
            })
            .collect();
        files.retain(|name, _| name.starts_with("ui/"));
        let files = Arc::new(files);
        let mut pages = BTreeMap::new();
        for view in &plugin.views {
            pages.insert(
                view.id.clone(),
                Page::new(&actual.id, &view.entry, files.clone())?,
            );
        }
        Ok(Self {
            id: actual.id,
            name: actual.name,
            version: actual.version,
            service_files,
            manifest: actual.zed_math.context("插件清单缺失")?,
            digest,
            icons,
            pages,
        })
    }

    pub fn view(&self, id: &str) -> Result<&View> {
        self.manifest
            .views
            .iter()
            .find(|view| view.id == id)
            .context("不存在此视图")
    }

    pub fn page(&self, id: &str) -> Result<Page> {
        self.pages
            .get(id)
            .context("视图入口未加载")?
            .for_instance(uuid::Uuid::new_v4().as_u128())
    }

    pub fn icon(&self, view: &View) -> Result<&str> {
        self.icons
            .get(&view.icon)
            .map(String::as_str)
            .context("视图图标未加载")
    }

    pub fn stage(&self, directory: &Path, permissions: &Path) -> Result<tempfile::TempDir> {
        ensure!(self.manifest.service.is_some(), "未声明后台");
        let grant = fs::read_to_string(permissions.join(format!("{}.sha256", self.id)))
            .context("本机服务授权已撤销")?;
        ensure!(
            grant.trim() == self.digest,
            "本机服务授权已改变，请重新加载插件"
        );
        fs::create_dir_all(directory.parent().context("缺少服务父目录")?)?;
        fs::create_dir(directory)?;
        // A reload must never swap code beneath a running manager or a reconnecting terminal.
        let snapshot = tempfile::Builder::new()
            .prefix("package")
            .rand_bytes(0)
            .tempdir_in(directory)?;
        for (relative, contents) in &self.service_files {
            let path = snapshot.path().join(relative);
            fs::create_dir_all(path.parent().context("后台文件路径无效")?)?;
            fs::File::create_new(path)?.write_all(contents)?;
        }
        Ok(snapshot)
    }

    pub fn confirm_service(&self, directory: &Path) -> Result<()> {
        let snapshot = directory.join("package");
        let mut files = BTreeMap::new();
        let mut remaining = MAX_BYTES;
        read_directory(&snapshot, &snapshot, &mut files, &mut remaining)?;
        ensure!(
            self.service_files == files,
            "运行中的插件文件已改变，已拒绝启动终端"
        );
        Ok(())
    }
}

pub(crate) fn grants() -> PathBuf {
    paths::config_dir().join("plugin-permissions")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_uses_approved_bytes_until_exit() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let base = directory.path();
        let manifest = r#"
id="test-service"
name="Local"
version="1.0.0"
schema_version=1
authors=[]
[zed_math]
api_version=1
capabilities=["views","service","active_file","terminal"]
[zed_math.service]
program='D:\nodejs\node.exe'
entry="backend/start.mjs"
purpose="test"
language="Text"
suffix="txt"
terminal="backend/tty.mjs"
[[zed_math.views]]
id="test"
title="Test"
entry="ui/test.html"
icon="assets/test.svg"
renderer="webview2"
placements=["tab"]
default_placement="tab"
"#;
        let expected = toml::from_str(manifest)?;
        let mut digest = Sha256::new();
        for (name, contents) in [
            ("assets/test.svg", "<svg></svg>"),
            ("backend/start.mjs", "approved"),
            ("backend/tty.mjs", "approved"),
            ("extension.toml", manifest),
            ("ui/test.html", "<html></html>"),
        ] {
            let path = base.join(name);
            fs::create_dir_all(path.parent().context("parent")?)?;
            fs::write(path, contents)?;
            digest.update(format!(
                "{} {name}\n",
                hex::encode(Sha256::digest(contents))
            ));
        }
        let load = || Package::load(base.to_owned(), &expected, base);
        let grant = base.join("test-service.sha256");
        assert!(load().is_err());
        fs::write(&grant, hex::encode(digest.finalize()))?;
        let package = load()?;
        let workspace = base.join("one");
        let snapshot = package.stage(&workspace, base)?;
        fs::write(base.join("backend/tty.mjs"), "unapproved")?;
        assert!(load().is_err());
        package.confirm_service(&workspace)?;
        let client = snapshot.path().join("backend/tty.mjs");
        assert_eq!(fs::read_to_string(&client)?, "approved");
        fs::write(client, "changed")?;
        assert!(package.confirm_service(&workspace).is_err());
        fs::remove_file(grant)?;
        assert!(package.stage(&base.join("two"), base).is_err());
        snapshot.close()?;
        assert!(!workspace.join("package").try_exists()?);
        Ok(())
    }

    #[test]
    fn snapshot_is_immutable_and_missing_files_fail() -> Result<()> {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extensions/canvas_demo");
        let directory = tempfile::tempdir()?;
        let target = directory.path();
        for folder in ["ui", "assets"] {
            fs::create_dir(target.join(folder))?;
            for item in fs::read_dir(source.join(folder))? {
                let item = item?;
                fs::copy(item.path(), target.join(folder).join(item.file_name()))?;
            }
        }
        fs::copy(source.join("extension.toml"), target.join("extension.toml"))?;
        let manifest: ExtensionManifest =
            toml::from_str(&fs::read_to_string(target.join("extension.toml"))?)?;
        let load = || Package::load(target.to_owned(), &manifest, target);
        let original = load()?;
        fs::write(target.join("ui/canvas.css"), b"body{}")?;
        assert_ne!(original.digest, load()?.digest);
        fs::remove_file(target.join("ui/canvas.html"))?;
        assert!(load().is_err());
        assert!(original.page("canvas").is_ok());
        fs::remove_file(target.join("assets/tools.svg"))?;
        assert!(load().is_err());
        assert!(original.page("missing").is_err());
        Ok(())
    }
}
