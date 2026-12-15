# PonyoWallpaper Rust 重构 · 进度

> 分支 `feature/mvp` · 测试 **69** 条全过 · `cargo build --release` 通过（exe ≈ 6.2 MB）。
> 本轮收尾提交：start visible unless `--minimized` / proxy 407 direct fallback with log / font subset regen。

## 提交链（测试数 37 → 69）

| 提交 | 内容 | 测试 |
|---|---|---|
| 847c8c1 | favorites / history / LRU 缓存持久化 | 37 |
| 1c610a0 | 用户代理链路（http/socks5h），错误脱敏 | 42 |
| 3fb07e2 | 内嵌 CJK 字体、最小化到托盘、轮换范围、网络设置 | 43 |
| 8ce535f | 收藏随机轮换，零警告 | 44 |
| 58c91d9 | egui 图片加载器、工具栏文字标签、脱敏失败日志 + 托盘提示 | 45 |
| 2dcee4a | GitHub CDN 镜像兜底、WC 缩略图 wpt1x、构建期字形扫描 | 48 |
| a98c5a4 | file:/// URI、运行期字形、图片头校验、逐源列表日志 | 50 |
| 7138c96 | UI 重设计（设计稿）、收藏视图、源拖拽排序、子分类轮换、浮动设置视口、C# 设置对齐 | 56 |
| 13edcd2 | 网格不溢出、固定底部状态栏、徽章半透明底、显式菜单箭头、托盘单测 | 59 |
| e3042f4 | 顶栏固定设置位、方形缩略图垂直居中裁剪、SubMenuButton 原子菜单箭头 | 61 |
| 本轮 | 启动默认可见（只认 `--minimized`）、代理 407 回退直连并写日志、字体子集重生成、主题/网格细化 | 69 |

## 已完成功能

- 四个壁纸源：360 / WallpaperCave / GitHub / wallhaven（经反代链路，直连→默认反代主备→用户代理 socks5h/http 逐级故障转移）
- **代理 407 自动回退直连**：默认 Agent 显式 `proxy(None)` 不读环境代理；命中 407 时回退直连并写一行日志「代理 407，已回退直连」（不打印代理 URL / 凭据，DEF-6）
- 下载 + 设为壁纸（Windows IDesktopWallpaper COM，失败降级 SPI + 注册表）
- 主窗口：分类树、源多选、轮换▾ / 显示▾ 弹出面板、瀑布流卡片墙、预览窗、浮动设置窗
- 托盘图标 + 全局热键（Ctrl+Alt+N / P）、单实例、开机自启
- **启动可见性**：普通启动始终可见，只有显式 `--minimized`（自启项）才隐藏到托盘（DEF-1）
- 配置持久化（与 C# config.json 兼容的迁移链）、每屏独立设置
- 收藏 / 历史 / LRU 缓存持久化、启动清理坏缓存（HTML 错误页等非图片头）
- 内嵌中文字体子集（build 期按源码扫描字形生成、本轮流式重生成覆盖全部源码字形）、轮换范围（大类多选）
- 用户代理链路 + 网络与代理设置页（显示当前链路、恢复默认）

## #W64 第 4 轮视觉验收（结论：需再修）

- **结论：需再修**。设计稿对齐大部分已落（顶栏/缩略图裁剪/菜单箭头），但仍有未决项；第 **1 / 4 / 7 / 8** 项需换一台电脑补测。
- **DEF-1（中）已修**：启动只认 `--minimized` 才隐藏，`start_hidden=false` 已两次复现为正常可见。
- **DEF-5（高）— ✅ 已定位（2026-12-15，质量工程师）**：本机正常桌面会话（console 1，2560×1440）直接启动成品，窗口「Ponyo 壁纸」正常绘制——顶栏、左侧分类、空态文案、底部状态栏、中文与颜色渲染都正常，**没有黑白色块**。结论：第 4 轮的黑白块是当时那个渲染会话的问题，普通桌面不复现，按「环境所致」关闭，不改代码。唯一没做到的是回到原会话复现根因（该会话已不在）。证据：`D:\AI\PROJECT\qa-evidence\ponyo-rs\20261215\def5-normal-desktop-ponyo-window.png`
- **ENV-4（环境）— ✅ 已定位（2026-12-15，质量工程师）**：本会话确实复现 Schannel `SEC_E_NO_CREDENTIALS 0x8009030E`——PowerShell / SslStream / curl 访问 api.github.com 与 wallpapercave.com 全失败；同一命令下 Node fetch 返回 200（走 DSH 注入代理 + 自带 CA）。说明网是通的，是 Windows 原生栈在沙箱令牌下拿不到 Schannel 凭证，**不是 ponyo 的网络代码问题**。旁证：同一份 app-20261215.log 在 14:32（正常会话）有 `sources merged: 1/1 ok (wallhaven) -> 24 items`，14:58 起超时——换环境即成功。结论：环境限制，WallpaperCave 与缩略图需从普通用户桌面启动一次或换机补测。
- **DEF-6（低）已修**：代理 407 回退直连时写日志「代理 407，已回退直连」，日志不含代理 URL / 凭据。

## 构建环境

- 工具链 `stable-x86_64-pc-windows-gnu`，无 gcc：不引入需要 C 编译的依赖（无 rustls/ring），HTTP 用 `ureq` + native-tls。
- 构建前在 PowerShell 设置：
  ```powershell
  $env:Path = "$env:USERPROFILE\ponyo-tools\mingw64\bin;$env:USERPROFILE\.cargo\bin;" + $env:Path
  $env:CARGO_TARGET_DIR = "$env:USERPROFILE\ponyo-target"
  ```
- egui/eframe 0.38：`App::ui(&mut self, ui: &mut Ui, frame)`，面板用 `egui::Panel::top/left/bottom(...).show(ui, ..)`；edition 2024（`gen` 是保留字）。
- 字体子集：`pyftsubset C:/Windows/Fonts/NotoSansSC-VF.ttf --text-file=<OUT_DIR>/glyphs.txt --layout-features='' --no-hinting --drop-tables+=GDEF`（字模由 build.rs 从全部 `.rs` 源码收集），产物 `crates/ponyo-app/assets/PonyoCJK.ttf`。
- 每步提交须 `cargo build --release` 与 `cargo test --workspace` 全过；只提交本地分支，不推远端。

## 待办

- ~~**DEF-5（高）**~~ ✅ 2026-12-15 已定位：正常桌面会话不复现，按环境所致关闭，不改代码。
- ~~**ENV-4**~~ ✅ 2026-12-15 已定位：沙箱令牌下 Schannel 拿不到凭证，是环境限制，非代码问题。
- 第 4 轮验收第 **1 / 4 / 7 / 8** 项换电脑补测。
- 多屏 **R-4**（每屏独立轮换的进一步验收/边界）。
- **macOS / Linux 二期**（平台抽象已就位，`ponyo-platform` 目前仅 Windows 实现）。
