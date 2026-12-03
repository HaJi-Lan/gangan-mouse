# 肝肝鼠

肝肝鼠是基于 [OnmyojiAutoScript](https://github.com/nearaura/OnmyojiAutoScript) 的 Windows 桌面项目。

从 [GitHub Releases](https://github.com/HaJi-Lan/gangan-mouse/releases/latest) 下载 Windows x64 基础包，完整解压后运行 `GanganMouse.exe`。在支持基础包更新的版本中，点击「更多 → 更新软件」即可下载最新正式版本的 ZIP 并同步对应的代码，配置和日志会保留。使用旧版更新器或遇到 Python 依赖变化时，请从正式 Release 解压新版基础包。

桌面和任务主流程由 Rust 负责，页面操作和部分玩法仍使用随包提供的 Python 运行时。模块分工和本地验证命令见[开发说明](docs/rust-migration.md)。
