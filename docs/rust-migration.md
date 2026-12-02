# 桌面架构与开发

## 运行路径

桌面程序启动 Python 兼容执行器，通过 JSON 行协议读取任务设置、控制任务和接收日志。自动化运行时还会调用同一个 EXE 的 Rust 工作进程。

| 模块 | 职责 |
| --- | --- |
| [`src/runtime.rs`](../src/runtime.rs)、[`bridge/worker.py`](../bridge/worker.py) | 启动兼容执行器，管理任务子进程及桌面请求 |
| [`assets/task-catalog.json`](../assets/task-catalog.json)、[`bridge/task_policy.py`](../bridge/task_policy.py) | 定义桌面任务清单，限制直接执行、调度和任务间回调 |
| [`src/task_worker.rs`](../src/task_worker.rs)、[`bridge/native_tasks.py`](../bridge/native_tasks.py) | Rust 执行任务主循环和分支，Python 适配器调用页面、战斗和设备组件 |
| [`src/native.rs`](../src/native.rs)、[`bridge/native_backend.py`](../bridge/native_backend.py) | Rust 对任务队列排序，并处理 Windows 截图相关操作、模板评分及本地 OCR 推理 |
| [`bridge/native_config.py`](../bridge/native_config.py) | Python 校验配置并负责文件锁，Rust 读取和原子替换 JSON 配置 |
| [`src/update.rs`](../src/update.rs)、[`scripts/install_prebuilt.py`](../scripts/install_prebuilt.py) | 下载并校验与源代码提交匹配的 Windows 程序，再应用更新 |

Rust 任务入口覆盖御魂副本、肝帝专属、阴阳寮、当期爬塔、超鬼王、对弈竞猜和重启。Python 仍负责页面导航、通用战斗和邀请、登录、异常恢复、设备发现，以及百鬼夜行单局、契灵捕捉、月之海各岛等子流程。远程 OCR 和 SIFT 仍由 Python 处理。

默认使用 Rust 路径。调试时可设置 `GANGAN_NATIVE_MODE=python` 对照原 Python 流程。桌面版仍需要随包提供的 Python 运行时。

## 素材标注

启动桌面后，在顶栏点击「素材标注」。打开游戏，再点击「连接游戏窗口」进行截帧、规则测试和裁剪。桌面窗口使用 Microsoft Edge WebView2，也可用浏览器打开本机的[标注工具](http://127.0.0.1:22288/tool/annotator)。

规则和素材保存到运行目录的 `tasks`。覆盖原路径的模板图或掩码后，Python 任务会在后续匹配时重新读取。修改识别区域或阈值等规则后，保存、生成 `assets.py` 并重启对应任务。

## 本地验证

在 Windows 项目根目录运行下列命令。源码编译需要 `rust-toolchain.toml` 指定的 Rust 工具链和 MinGW GCC。便携基础包将运行时放在根目录 `toolkit`，开发工作区也可使用 `runtime/upstream/toolkit`。

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build.ps1 -Release -LocalBuild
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

## Windows 更新附件

推送到 `main` 后，工作流根据 [`desktop-build-inputs.txt`](../scripts/desktop-build-inputs.txt) 查找最近一次影响 Windows 构建的提交。若该提交的 EXE 和 SHA-256 清单已发布并匹配，工作流跳过构建和上传。新附件校验通过后，`desktop-builds` 保留当前和上一组完整附件。新增嵌入式资源或构建输入时，请更新这份清单。
