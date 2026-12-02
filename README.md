# 肝肝鼠

肝肝鼠是基于 [OnmyojiAutoScript](https://github.com/nearaura/OnmyojiAutoScript) 的 Windows 桌面项目。任务范围覆盖御魂副本、肝帝专属和阴阳寮，限时活动包含当期爬塔、超鬼王、对弈竞猜。

首次使用时，在 GitHub 的 [Releases](https://github.com/HaJi-Lan/gangan-mouse/releases) 下载 Windows x64 基础包，完整解压后运行 `GanganMouse.exe`。后续可在桌面程序内更新。

桌面和任务主流程由 Rust 负责，页面操作和部分玩法仍使用随包提供的 Python 运行时。模块分工和本地验证命令见[开发说明](docs/rust-migration.md)。

启动 `GanganMouse.exe` 后，可在本机浏览器打开 [OAS Web 标注工具](http://127.0.0.1:22288/tool/annotator)。标注工具读取桌面当前使用的配置，规则和素材保存到该运行目录下的 `tasks`。

## Gitee 发行同步

先在 Gitee 创建或导入目标仓库。在 GitHub 仓库的 **Settings → Secrets and variables → Actions** 中添加 `GITEE_TOKEN` Secret，使用对目标仓库有写权限的 Gitee 私人令牌，允许读取当前账号、推送标签和管理发行版。

默认同步到令牌所属账号下与 GitHub 同名的仓库。若目标是组织仓库或仓库名不同，在 **Variables** 中设置 `GITEE_OWNER` 或 `GITEE_REPO`。

发布 GitHub Release 或上传 `desktop-builds` 的预编译附件后，工作流会同步对应的标签、发行说明和新增附件。已有发行版可在 GitHub 的 **Actions → Sync GitHub releases to Gitee → Run workflow** 输入标签补同步。Gitee 上较大的附件以 `.001`、`.002` 等分卷提供，下载所有分卷后用 7-Zip 打开 `.001` 还原原文件。
