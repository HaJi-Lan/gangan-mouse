# 桌面架构与开发

## 运行路径

桌面程序启动 Python 兼容执行器，通过 JSON 行协议读取任务设置、控制任务和接收日志。自动化运行时还会调用同一个 EXE 的 Rust 工作进程。

| 模块 | 职责 |
| --- | --- |
| [`src/runtime.rs`](../src/runtime.rs)、[`bridge/worker.py`](../bridge/worker.py) | 启动兼容执行器，管理任务子进程及桌面请求 |
| [`assets/task-catalog.json`](../assets/task-catalog.json)、[`bridge/task_policy.py`](../bridge/task_policy.py) | 定义桌面任务清单，限制直接执行、调度和任务间回调 |
| [`src/task_worker.rs`](../src/task_worker.rs)、[`bridge/native_tasks.py`](../bridge/native_tasks.py) | Rust 执行任务主循环和分支，Python 适配器调用页面、战斗和设备组件 |
| [`src/native.rs`](../src/native.rs)、[`bridge/native_backend.py`](../bridge/native_backend.py) | Rust 对任务队列排序，并处理 Windows 截图相关操作和模板评分 |
| [`bridge/native_config.py`](../bridge/native_config.py) | Python 校验配置并负责文件锁，Rust 读取和原子替换 JSON 配置 |
| [`src/update.rs`](../src/update.rs) | 检查所选分支，对普通提交提供快进更新，对桌面程序或运行环境变更提供 GitHub Releases 入口 |

Rust 任务入口覆盖御魂副本、肝帝专属、阴阳寮、当期爬塔、超鬼王、对弈竞猜和重启。Python 仍负责页面导航、通用战斗和邀请、登录、异常恢复、设备发现，以及百鬼夜行单局、契灵捕捉、月之海各岛等子流程。远程 OCR 和 SIFT 仍由 Python 处理。

OCR 使用 RapidOCR 和 ONNX Runtime。桌面版随包提供 Python 3.14 运行时及所需模型。默认使用 Rust 路径处理模板匹配；调试时可设置 `GANGAN_NATIVE_MODE=python` 对照原 Python 流程。

## 素材标注

启动桌面后，在顶栏点击「素材标注」。打开游戏，再点击「连接游戏窗口」进行截帧、规则测试和裁剪。桌面窗口使用 Microsoft Edge WebView2，也可用浏览器打开本机的[标注工具](http://127.0.0.1:22288/tool/annotator)。

规则和素材保存到运行目录的 `tasks`。覆盖原路径的模板图或掩码后，Python 任务会在后续匹配时重新读取。修改识别区域或阈值等规则后，保存、生成 `assets.py` 并重启对应任务。

## 本地验证

在 Windows 项目根目录运行下列命令。源码编译需要 `rust-toolchain.toml` 指定的 Rust 工具链和 MinGW GCC。便携基础包将运行时放在根目录 `toolkit`，开发工作区也可使用 `runtime/upstream/toolkit`。

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build.ps1 -LocalBuild
.\GanganMouse.exe --check
```

```powershell
$toolkit = if (Test-Path 'runtime/upstream/toolkit/python.exe') {
    (Resolve-Path 'runtime/upstream/toolkit').Path
} else {
    (Resolve-Path 'toolkit').Path
}
$env:PATH = "$toolkit\Git\cmd;$env:PATH"
$env:PYTHONUTF8 = '1'
$env:GANGAN_TEST_NATIVE = (Resolve-Path '.\GanganMouse.exe').Path
$env:GANGAN_NATIVE_EXE = $env:GANGAN_TEST_NATIVE
& "$toolkit\python.exe" scripts/check_desktop.py
```

桌面测试从根目录的 `tests` 自动发现用例，使用保存的截图、隔离配置和模拟设备进行验证。

## 发布 Windows 基础包

安装含 `GanganMouseUpdater.exe` 的基础包后，点击「检查更新」即可检查 GitHub 的 `main` 分支。任务脚本、常规素材和文档可以通过「确认更新」快进到检查时显示的提交。Rust、内嵌资源、Python 依赖、随包工具或 DLL 发生变化时，软件检查与 `main` 兼容的 GitHub 正式发行版，确认后下载完整 ZIP 并校验 SHA-256。更新助手等待主程序退出，替换基础包、保留用户配置和日志并重启软件。新版启动失败时会尝试恢复旧版。V1.3 等较早版本需要先手动安装一次含更新助手的基础包。

首次发布或更新桌面程序和运行环境时发布 Windows 基础包。在 GitHub Actions 从 `main` 运行 **Publish Windows release**，填写版本标签（如 `V1.2`）。工作流从上一正式版本取得运行环境，编译当前提交并发布 ZIP。

Python 运行时固定为 3.14，依赖版本由 `requirements.txt` 锁定。Windows 上使用 `py -3.14 scripts/prepare_runtime.py <运行时目录>` 准备发布工具包，再通过 [`scripts/package_release.py`](../scripts/package_release.py) 的 `stage` 和 `zip` 命令打包。发布工作流会在 Windows 构建机上执行相同的准备步骤。
