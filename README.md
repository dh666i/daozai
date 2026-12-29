<div align="center">

<img src="assets/daozai-logo.png" width="96" alt="岛仔标志" />

# 岛仔 · Daozai

迟迟（chichi）维护和发布的 Windows 桌面信息岛。鼠标靠近屏幕边缘，即可录屏、控制音乐、查看日程或取回刚复制的内容。

[![最新版本](https://img.shields.io/github/v/release/dh666i/daozai?label=最新版本)](https://github.com/dh666i/daozai/releases/latest)
[![Windows CI](https://github.com/dh666i/daozai/actions/workflows/ci.yml/badge.svg)](https://github.com/dh666i/daozai/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

**[下载 Windows x64 版](https://github.com/dh666i/daozai/releases/latest)** · [使用指南](docs/USAGE.md) · [更新记录](CHANGELOG.md) · [问题反馈](https://github.com/dh666i/daozai/issues)

</div>

## 安装和更新

支持 Windows 10 和 Windows 11 x64。迟迟的首个独立发行版为 **v1.0.0**。首次安装或从其他发行渠道切换时，请前往[正式版下载页](https://github.com/dh666i/daozai/releases/latest)。

| 下载文件 | 用法 |
| --- | --- |
| `Daozai-Setup-v版本号-x64.exe` | 双击安装。可选安装位置、桌面快捷方式和开机自启。 |
| `Daozai-v版本号-windows-x64.zip` | 完整解压后运行 `daozai.exe`，保留同目录下的 `recorder` 文件夹。 |
| `SHA256SUMS.txt` | 用 PowerShell 的 `Get-FileHash -Algorithm SHA256` 计算下载文件的哈希，和同名条目核对。 |

日常更新从「设置 → 关于 → 检查更新」进入。这版只从迟迟维护的 GitHub 仓库获取应用更新，安装前会校验大小和 SHA-256。Windows 正式版可选「自动更新」，开启后在后台下载，从托盘退出时安装，下次打开生效。安装版和免安装版都使用 `%APPDATA%\Daozai` 保存用户数据。

> **从 v1.3.5 或更早版本升级时**，如果要使用新增的 [Codex 桌面适配器](docs/plugins/codex-tasks.md)，请用完整安装包覆盖安装，或完整解压同版本的便携包。旧版应用内更新会保留用户数据并更新程序，但不会补装适配器。

## 屏幕录制

打开独立的「录屏」页，或右键系统托盘里的岛仔图标选择「录屏」，即可录制主显示器。系统声音默认开启，麦克风默认关闭，可在录屏页或「设置 → 录屏」中分别调整。

岛仔按主屏原分辨率录制，目标帧率跟随屏幕刷新率。开启 Windows HDR 后，支持的 NVIDIA 显卡优先使用 10 位 HEVC 录制 HDR，高光和暗部层次随视频保留。发给普通播放器时，可在「设置 → 录屏」关闭「保留 HDR」，将高光映射到 SDR 后保存为 H.264。录屏页显示实际使用的颜色模式和目标帧率。

录制时可暂停、继续，最后点击「停止并保存」生成 MP4。点击「录屏目录」可直接打开 Windows 视频文件夹下的「岛仔录屏」。

![录屏页面，包含系统声音、麦克风、开始录制和录屏目录](docs/images/readme/recorder.png)

## 桌面功能

在「设置 → 无线设备」可以分别设置提醒和自动上岛阈值，例如 20% 时提醒、10% 时在小岛常驻显示设备图标和电量环。也可以用「岛上电量」手动指定设备。支持 ROG 月刃 2 RGB、Falchion RX Low Profile 的 Omni 接收器和 USB 连接，也支持上报电池信息的蓝牙鼠标、键盘及耳机。

| 功能 | 在岛上可以做什么 |
| --- | --- |
| 系统性能 | 在「设置 → 页面管理」开启。查看 CPU、显卡、内存、磁盘和网速，把常用指标留在收起的小岛上。 |
| 工作台与会议 | 在「设置 → 通用」开启工作台。按 `Ctrl + Shift + 空格` 打开今天的时间轴，拖入待办设提醒。演示保护可暂时收起岛内私信。 |
| 时光岛与导航 | 启用时光岛后，点收起状态的时钟即可进入。通用设置可开启悬停切页，设置搜索支持直接定位开关。 |
| 插件集市 | 在「设置 → 插件 → 集市」查看权限，按需安装页面、外观和无线设备兼容包。可单独停用和更新。 |
| 手机文件互传 | 在「置物架 → 互传」直接浏览文件、从置物架选择、扫码双向收发。岛内的原生 AirDrop 使用随包提供的 WirDrop 后台，需要 Windows 11、蓝牙和兼容的专用 USB 无线网卡。 |
| 声音面板 | 在音乐页点「声音」切换默认播放设备，或单独调节、静音某个正在使用音频的应用。 |
| 浏览器下载 | 配对随程序提供的 Chrome / Edge 扩展后，下载进度显示在小岛上，点击可查看速度、剩余时间，以及暂停、继续、取消或定位文件。 |
| 外设续航 | 观察到外设从充电到 100% 时提醒；积累足够本机放电记录后显示估算续航。 |
| 截图和剪贴板 | 在「置物架 → 截图」框选屏幕，复制图片、识别文字或读取二维码。剪贴板保留最近 30 条未固定的图文，常用内容可以固定。文字识别使用本机 Windows OCR 语言包。 |
| 文件置物架 | 拖入文件临时收集，点开文件、定位到所在目录，或拖到其他应用。 |
| 音乐与歌词 | 控制播放、切歌、音量和进度。播放器提供媒体信息时，可查看封面和匹配到的同步歌词。 |
| 通知与邮件 | 接收微信、QQ 等通知，通过 IMAP 阅读来信、复制验证码和查看日历邀请。 |
| 日程与提醒 | 查看月历、导入 ICS、连接工作日历，设置待办、番茄专注、饮水和久坐提醒。 |
| 天气与 AI 额度 | 查看天气实况和七日预报。连接支持的工具后，可查看订阅额度、重置时间、积分或余额。 |
| 外观与停靠 | 内置十款皮肤，包括星雨、落雪和细雨。支持多屏、四边停靠、任务栏嵌入、全屏避让与截图录屏时隐藏岛仔。 |

![岛仔的五款皮肤及刘海、胶囊形态](docs/images/readme/appearance.webp)

邮箱、日历、天气和 AI 额度按需连接。各项服务的账号要求、数据目录和疑难解答见[使用指南](docs/USAGE.md)与[隐私说明](docs/PRIVACY.md)。

## 从源码运行

在 Windows x64 上安装 Rust stable、Visual Studio C++ 构建工具和 Windows SDK。以下命令启用插件支持，构建主程序和 Codex 适配器，并准备录屏运行库。

```powershell
cargo build --locked --release --features sdk-js,sdk-material --bin daozai --bin daozai-codex-adapter
.\scripts\prepare-recorder.ps1 -OutputDirectory .\target\release\recorder
.\target\release\daozai.exe
```

测试、项目结构和本地开发环境见[开发指南](CONTRIBUTING.md)。完整打包另需 .NET 10 SDK 和 NSIS 3。运行 `./scripts/package.ps1` 即可构建温度探针、录屏组件、安装包和便携包。

## 开源与致谢

迟迟（chichi）负责本发行版的开发、维护和发布。项目源自小唐的Token 与 Daozai 贡献者的[岛仔 v0.6.66](https://github.com/Renly1994/xiaotang-daozai/tree/v0.6.66)，已同步[上游 v0.6.81](https://github.com/Renly1994/xiaotang-daozai/tree/v0.6.81)及[后续文档](https://github.com/Renly1994/xiaotang-daozai/commit/ae17966)，按 MIT 许可分发。 · [MIT 许可证](LICENSE)

「悬浮云」皮肤由啵创作。桌面界面使用 Rust 和 egui，Windows 录屏使用 Windows Graphics Capture、Media Foundation 和可用的 NVENC 硬件编码器，二维码识别使用 rqrr。随附组件和素材的版权与许可证见[第三方声明](THIRD_PARTY_NOTICES.txt)和[依赖说明](docs/DEPENDENCIES.md)。[皮肤作者](https://github.com/hanhb123)
