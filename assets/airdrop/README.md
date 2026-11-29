# 内置隔空投送组件

固定采用 WirDrop v0.2.14，源代码提交 `f226a1ba63a709d9a8dc3e6065bb81d89d5f214b`。从官方 ZIP 中取出以下三个文件，分别用 gzip 无损压缩。打包时将字节嵌入主程序，运行时核对解压后的 SHA-256。[上游发布页](https://github.com/JungyoKim/WirDrop/releases/tag/v0.2.14)

| 原始文件 | SHA-256 |
| --- | --- |
| WirDrop-0.2.14.zip | `0281b405809c752ce5ee0c7c93cdc0cafcece52fa0e4b96dd226adbf1daeb15d` |
| WirDrop.exe | `004436a52f89e1cb151f683fad356c4bca398be1f10c7686de7e0676091a3989` |
| usbfwd.exe | `db237bfadb3ef82ff404d0f8597cc94cfb3283529d59060cac6ad49313a827c2` |
| wintun.dll | `e5da8447dc2c320edc0fc52fa01885c103de8c118481f683643cacc3220dafce` |

Wintun DLL 与官方 Wintun 0.14.1 amd64 分发文件逐字节一致，使用其公开 API。许可文本随正式包提供。[Wintun](https://www.wintun.net/)
