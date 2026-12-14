use crate::Package;
use anyhow::{Context as _, Result, ensure};
use async_channel::{Receiver, Sender};
use serde_json::Value;
use smol::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use std::{path::PathBuf, process::Stdio, sync::Arc};
use util::{command::new_std_command, process::Child};

const MAX_REPLY: u64 = 4 * 1024 * 1024;

pub(super) async fn run(
    package: Arc<Package>,
    directory: PathBuf,
    generation: u64,
    commands: Receiver<Value>,
    events: Sender<Value>,
    executor: gpui::BackgroundExecutor,
) -> Result<()> {
    use std::time::Duration;
    let snapshot = package.stage(&directory, &crate::package::grants())?;
    let config = package
        .manifest
        .service
        .as_ref()
        .context("插件未声明后台")?;
    let mut command = new_std_command(&config.program);
    command
        .arg(snapshot.path().join(&config.entry))
        .env_remove("NODE_OPTIONS")
        .env_remove("NODE_PATH")
        .env_remove("ZED_PLUGIN_TERMINAL")
        .current_dir(directory);
    let mut child = Child::spawn(command, Stdio::piped(), Stdio::piped(), Stdio::null())?;
    // The manager may only launch descendants after receiving the first frame.
    if child.has_running_processes()? != Some(true) {
        child.kill()?;
        anyhow::bail!("未能为插件创建独立的 Windows 作业，已阻止启动");
    }
    log::info!(
        "插件服务 {} 代次 {generation} PID {}",
        package.id,
        child.id()
    );
    let mut writer = child.stdin.take().context("后台缺少输入通道")?;
    let mut reader = BufReader::new(child.stdout.take().context("后台缺少输出通道")?);
    let writer_executor = executor.clone();
    let write = async move {
        while let Ok(mut command) = commands.recv().await {
            command["api"] = Value::from(1);
            command["generation"] = Value::from(generation);
            let mut bytes = serde_json::to_vec(&command)?;
            ensure!(bytes.len() < 8 * 1024 * 1024, "插件请求过大");
            bytes.push(b'\n');
            writer.write_all(&bytes).await?;
            writer.flush().await?;
        }
        writer_executor.timer(Duration::from_secs(40)).await;
        anyhow::bail!("窗口已关闭，后台未及时退出")
    };
    let read = async move {
        let mut bytes = Vec::new();
        loop {
            bytes.clear();
            let count = (&mut reader)
                .take(MAX_REPLY + 1)
                .read_until(b'\n', &mut bytes)
                .await?;
            if count == 0 {
                break;
            }
            ensure!(
                count as u64 <= MAX_REPLY && bytes.last() == Some(&b'\n'),
                "插件响应无效或过长"
            );
            let message: Value = serde_json::from_slice(&bytes)?;
            ensure!(
                message["api"] == 1
                    && message["generation"] == generation
                    && message["type"].is_string(),
                "插件响应版本或代次不符"
            );
            if events.send(message).await.is_err() {
                break;
            }
        }
        anyhow::Ok(())
    };
    smol::future::race(write, read).await?;
    let status = smol::future::race(
        async { Ok::<_, anyhow::Error>(child.status().await?) },
        async {
            executor.timer(Duration::from_secs(8)).await;
            anyhow::bail!("通信已关闭，后台仍未退出")
        },
    )
    .await?;
    drop(child);
    if let Err(error) = snapshot.close() {
        log::warn!("清理插件运行副本失败: {error}");
    }
    ensure!(status.success(), "插件服务已退出 ({status})");
    Ok(())
}
