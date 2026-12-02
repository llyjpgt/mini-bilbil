# mini bilbil

一款专为 Windows 打造的**超低内存原生 B站（Bilibili）后台听歌客户端**，采用纯 Rust + `iced 0.13` + 动态加载 `libmpv-2.dll` 构建。

设计初衷：替代在浏览器里挂着 B站听歌（动辄 600MB–1.5GB 内存），同时不打扰日常浏览器的标签页管理。

---

## 核心特性

- **默认纯音频 DASH 播放（超低内存）**
  - 默认只拉取高码率 DASH 音频流（`vo=null`、`vid=no`、`demuxer-max-bytes=4MiB`），不解码视频帧；
  - 默认 OpenGL GPU 加速前景私有内存约 **130 MB**，最小化到托盘后自动清理封面缓存并回收工作集内存。
- **按需看画面（零常驻视频开销）**
  - 在「正在播放」页点击 **看画面** 才动态创建独立 Win32 子窗口播放视频并自动挂载 DASH 音轨同步；切回纯音频、切换页面或隐藏托盘立即销毁视频解码器释放显存。
- **完整 B站听歌体验**
  - B站 App 扫码登录（凭据仅保存在本机 `%APPDATA%\bililite\bili-lite\config\session.json`）+ WBI 签名；
  - 个性化首页推荐 & 换一批、关键词搜索 / 直搜 BV 号（内置 Win32 `imm32.dll` 中文输入法桥接）；
  - **UP 主作者主页挑歌**：点击卡片、正在播放或队列中的 UP 主名称，直达作者投稿列表，支持「最新 / 最多播放」排序、翻页与一键全部连播；
  - 我的收藏（多收藏夹）、稍后再看、观看历史（自动向 B站同步播放进度）；
  - 分 P 与合集（Season）自动连播、播放队列、4 种循环模式（自动推荐连播 / 列表循环 / 单曲循环 / 随机）；
  - 评论区（热门/最新）、发评论、回复、点赞、收藏。
- **暖奶油编辑风 UI × Windows 原生集成**
  - 紧凑 `720×520` 无边框窗体，支持「自动跟随系统 / 浅色暖奶油 / 深色暖炭」三档外观及「通透 / 标准 / 实纸」三档画布质感；
  - `170ms / 190ms CubicEase` 平滑滑动胶囊与入场动效（静止 0% 空转）；
  - Win32 `UpdateLayeredWindow` 自绘毛玻璃托盘右键菜单；
  - Windows SMTC 系统媒体控制（键盘多媒体键 / 耳机线控）；
  - 单实例互斥锁：托盘后台时再次点击图标自动唤醒已有窗口，绝不重复多开。

---

## 快速使用（Windows x64）

1. 前往右侧 **[Releases](../../releases)** 下载最新 `mini-bilbil-windows-x64.zip` 便携压缩包并解压到任意目录；
2. 确保 `mini bilbil.exe` 与 `libmpv-2.dll` 位于同一目录下，直接双击运行 `mini bilbil.exe`；
3. 点击右上角 **登录**，使用手机 B站 App 扫码即可同步你的首页推荐、收藏夹、稍后再看与历史记录。

> **隐私说明**：本软件为纯本地客户端，所有请求直连 B站官方 API；登录 Cookie 仅存储在你的本机 `%APPDATA%\bililite\bili-lite\config\session.json`，不会上传至任何第三方服务器。

---

## 从源码编译

### 依赖准备
1. 安装 Rust（推荐 `x86_64-pc-windows-gnullvm` 或 `x86_64-pc-windows-msvc` 目标）；
2. 获取 Windows x64 预编译的 `libmpv-2.dll`（例如从 `shinchiro/mpv-winbuild-cmake` Releases 下载 `mpv-dev-x86_64`），放置于运行目录同级（如 `dist/libmpv-2.dll`）。

### 编译命令
```powershell
cargo build --release
```
编译产物位于 `target/<target>/release/bili-lite.exe`，将其复制到包含 `libmpv-2.dll` 的目录并重命名为 `mini bilbil.exe` 即可运行。

### 可选环境变量
- `WGPU_BACKEND=gl`（程序默认）：OpenGL GPU 渲染，流畅且显存/内存显著低于 DX12 透明窗口；
- `ICED_BACKEND=tiny-skia`：纯 CPU 软件渲染（极低内存约 ~65 MB）；
- `BILI_LIGHT_MODE=1` / `0`：临时指定浅色或深色模式启动。

---

## 免责声明与许可

本项目仅供个人学习与低内存听歌体验使用，与哔哩哔哩（Bilibili）官方无隶属关系。源代码基于 [MIT License](LICENSE) 开源。
