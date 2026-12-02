# 肝肝鼠

肝肝鼠是基于 [OnmyojiAutoScript](https://github.com/nearaura/OnmyojiAutoScript) 的 Windows 桌面项目。

桌面和任务主流程由 Rust 负责，页面操作和部分玩法仍使用随包提供的 Python 运行时。模块分工和本地验证命令见[开发说明](docs/rust-migration.md)。

启动 `GanganMouse.exe` 后，可在本机浏览器打开 [OAS Web 标注工具](http://127.0.0.1:22288/tool/annotator)。标注工具读取桌面当前使用的配置，规则和素材保存到该运行目录下的 `tasks`。

