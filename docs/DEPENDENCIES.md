# 依赖与第三方许可

岛仔原创代码采用 MIT。第三方依赖、字体、图标及品牌标识遵循各自许可；MIT 不授予第三方商标权。完整归属及许可文本见 [THIRD_PARTY_NOTICES.txt](../THIRD_PARTY_NOTICES.txt)。

## 屏幕工具

局域网互传采用 tiny_http、if-addrs 和 qrcode。浏览器扩展使用 Chrome / Edge Downloads API。原生隔空投送使用 WirDrop v0.2.14 的后台引擎、usbfwd 和 Wintun 0.14.1 amd64，按原始字节嵌入安装版、免安装版和更新包，离线解包并按 SHA-256 校验。进程之间通过本机命名管道交换事件。二进制出处和校验值见 [组件清单](../assets/airdrop/README.md)。

- **录屏**使用 Windows Graphics Capture、Direct3D 11、WASAPI 和 Media Foundation。NVIDIA 显卡通过驱动自带的 NVENC 编码。构建脚本下载并校验 [nvEncodeAPI.h n12.2.72.0](https://github.com/FFmpeg/nv-codec-headers/blob/n12.2.72.0/include/ffnvcodec/nvEncodeAPI.h)（MIT）。安装与录制均无需下载编码工具。
- **旧版更新兼容**。v1.3.4 及更早版本的更新器会核对旧组件清单，因此保留 [ScreenRecorderLib 7.0.1](https://www.nuget.org/packages/ScreenRecorderLib/7.0.1)、对应的许可文件及运行库。打包脚本校验 NuGet 包的 SHA-256。
- **录屏运行库**中的 Microsoft Visual C++ DLL 来自 Visual Studio Build Tools 的 x64 可再发行文件，保留微软的版权及再分发条款。[Microsoft 分发说明](https://learn.microsoft.com/en-us/cpp/windows/redistributing-visual-cpp-files)
- **截图工具**调用 Windows OCR 和本机 [rqrr](https://crates.io/crates/rqrr/0.10.1) 二维码解码器。rqrr 的 Rust 实现采用 MIT 或 Apache-2.0，源自 quirc 的部分采用 ISC。对应版权及许可随发布包提供。

## 外设电量

- 岛仔通过 hidapi-rs 访问 Windows HID 设备，随程序分发的 Windows 后端使用 HIDAPI 的 BSD 三条款许可。[hidapi-rs](https://github.com/ruabmbua/hidapi-rs) · [HIDAPI](https://github.com/libusb/hidapi)
- ROG Omni 接收器以及 Keris II Origin、Falchion RX Low Profile 的 USB 电量解析使用 Squire Gear 公开记录的报文字段和测试数据。测试数据采用 MIT 许可。[Squire Gear 电量报文](https://github.com/phifogg/squire-gear/blob/main/protocol.json)
- 安装 Armoury Crate 的电脑上，岛仔使用 roxmltree 解析本地设备目录，将具名型号与接收器序列号对应。电量、充电标志和低电量阈值由 HID 设备直接返回。[roxmltree](https://github.com/RazrFalcon/roxmltree)

## 本地补丁

- `vendor/eframe`：基于 0.31.1，处理 Windows WGL 上下文复用、岛体缩放和窗口焦点。
- `vendor/egui`：基于 0.31.1，为不同缩放倍率维护独立的字体纹理。
- `vendor/imap`：基于 2.4.1，关闭 `nom` 默认功能并保留 `std`，移除邮件协议解析不需要的 `lexical-core` 浮点解析依赖。服务器拒绝进入 IDLE 时直接回到轮询。
- `vendor/ureq`：基于 2.12.1。HTTP 代理的明文请求保持 absolute-form，HTTPS 的 CONNECT 隧道内改用 origin-form。原 MIT 与 Apache-2.0 许可证随源码保留。

- `vendor/imap-proto`：兼容腾讯企业邮箱 CAPABILITY 响应末尾的空格，保留 IMAP4rev1 校验和下一条响应边界。

## 安全检查

2026 年 11 月 3 日发布前，对 Cargo.lock 的 registry 依赖查询了 OSV 公告库，并运行完整测试。已移除受 [RUSTSEC-2023-0086](https://rustsec.org/advisories/RUSTSEC-2023-0086.html) 影响的 `lexical-core 0.7.6`。

当前仍有两项上游停止维护提示：

| 依赖 | 公告 | 当前处理 |
| --- | --- | --- |
| paste 1.0.15 | [RUSTSEC-2024-0436](https://rustsec.org/advisories/RUSTSEC-2024-0436.html) | 随现有 UI 依赖使用，后续跟随上游升级 |
| ttf-parser 0.25.1 | [RUSTSEC-2026-0192](https://rustsec.org/advisories/RUSTSEC-2026-0192.html) | 随字体栈使用，后续评估维护中的替代版本 |

这两项属于维护状态提示，并非本次检查确认的可利用漏洞。公告库检查不能代替完整安全审计。`imap-proto` 还会产生 Rust 未来兼容性警告，当前编译和测试通过。
