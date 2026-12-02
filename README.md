# 肝肝鼠

肝肝鼠是基于 [OnmyojiAutoScript](https://github.com/nearaura/OnmyojiAutoScript) 的 Windows 桌面项目。任务范围覆盖御魂副本、肝帝专属和阴阳寮，限时活动包含当期爬塔、超鬼王、对弈竞猜。

首次使用时，在 GitHub 的 [Releases](https://github.com/HaJi-Lan/gangan-mouse/releases) 下载 Windows x64 基础包，完整解压后运行 `GanganMouse.exe`。后续可在桌面程序内更新。

桌面和任务主流程由 Rust 负责，页面操作和部分玩法仍使用随包提供的 Python 运行时。模块分工和本地验证命令见[开发说明](docs/rust-migration.md)。

启动 `GanganMouse.exe` 后，可在本机浏览器打开 [OAS Web 标注工具](http://127.0.0.1:22288/tool/annotator)。标注工具读取桌面当前使用的配置，规则和素材保存到该运行目录下的 `tasks`。

