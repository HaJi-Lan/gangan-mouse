# 肝肝鼠

肝肝鼠是基于 [OnmyojiAutoScript](https://github.com/nearaura/OnmyojiAutoScript) 的 Windows 桌面项目。

从 [GitHub Releases](https://github.com/HaJi-Lan/gangan-mouse/releases/latest) 下载 Windows x64 基础包，完整解压后运行 `GanganMouse.exe`。从 1.0 升级到 1.1 时，请使用新的基础包，Python 依赖清单的变更会触发旧版更新器的检查。

桌面和任务主流程由 Rust 负责，页面操作和部分玩法仍使用随包提供的 Python 运行时。模块分工和本地验证命令见[开发说明](docs/rust-migration.md)。
