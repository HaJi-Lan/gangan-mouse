# 肝肝鼠

肝肝鼠是基于 [OnmyojiAutoScript](https://github.com/nearaura/OnmyojiAutoScript) 二次开发的阴阳师自动化桌面工具，将 OAS 和 OASX 的常用功能整合到一个面板中。

桌面界面、任务调度和部分任务流程由 Rust 实现。设备控制、页面操作和其他游戏流程由随包提供的 Python 运行时负责。图像模板匹配和 Windows 桌面输入使用 Rust 后端，OCR 使用 RapidOCR 与 ONNX Runtime。

## 下载与启动

从 [GitHub Releases](https://github.com/HaJi-Lan/gangan-mouse/releases/latest) 下载 Windows x64 基础包 ZIP，解压后运行 `GanganMouse.exe`。基础包包含 Python 运行时及应用所需依赖。首次运行前，请先启动并登录游戏模拟器或连接受支持的 Android 设备。

## 功能

- 在统一面板中配置和运行御魂副本、阴阳寮、活动及其他任务。
- 管理任务配置，控制任务运行并查看日志。
- 使用内置素材标注工具截取游戏画面、测试识别规则和编辑图像素材。
- 从应用内检查并安装兼容版本更新。

具体可用任务会随版本调整。首次使用和故障排查说明见[桌面架构与开发文档](docs/rust-migration.md)。

## 开发

项目使用 Rust 和 Python。Windows 本地构建、桌面检查及基础包打包步骤见[开发文档](docs/rust-migration.md)。Python 依赖由 `requirements-in.txt` 声明，并通过 `requirements.txt` 锁定。

## 截图

<img width="1222" height="812" alt="肝肝鼠桌面界面" src="https://github.com/user-attachments/assets/646297b7-b288-4150-af7c-85b15aa5da96" />

## 说明

本项目为个人需求修改，部分任务和任务逻辑与上游项目不同。项目采用 GPL-3.0-only，第三方依赖及素材的版权信息见 `LICENSE` 和 `licenses/`。
