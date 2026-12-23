# Token Monitor · Rust 桌面端

Windows x64 原生浮条。使用 Rust、Win32 和 GDI，独立读取本地 Codex 日志，无需 Node.js。VS Code 扩展仍使用 TypeScript。两端独立实现统计，修改日志格式时应同步测试。

## 使用

运行项目根目录下的 `target/release/token-monitor.exe`。只需复制这个文件。切到 ChatGPT 或 Codex 桌面窗口时显示，切走或最小化后隐藏。点击展开或收起详情，右键浮条或系统托盘的信息图标切换底部和右侧、暂停、选择会话或退出。

自动模式每 250 毫秒只读检查 Codex 本地状态库中的当前账号和最近打开的页面。点击桌面端本地会话即可切换，无需发送消息。未识别到本地会话时显示提示，不回退到其他会话。多窗口共用最近一次导航状态。右键可锁定最近 30 条主会话之一，选择“自动 · 跟随桌面选中会话”恢复跟随。此功能依赖桌面端内部状态格式，不适用于 VS Code 内的会话切换。设置保存在 `%LOCALAPPDATA%\TokenMonitor\desktop.txt`。日志目录默认为 `%USERPROFILE%\.codex\sessions`，支持 `CODEX_HOME`。

每秒增量读取一次。All 和 Out 是两次用量变更之间的平均速率，30 秒没有新数据时显示 —。TTFT 来自最近完成回合，Ctx 是上下文占用估算。前台切换用 WinEvent 通知，窗口位置约每 150 ms 检查一次。

## 单独调试

用 VS Code 打开包含 Cargo.toml 的仓库根目录。安装 rust-analyzer 和 CodeLLDB。按 F5 选择：

- **Rust · 独立预览** 在主屏幕显示浮条，无须打开 ChatGPT。Shift+F5 结束。
- **Rust · 跟随桌面窗口** 先退出托盘中的发布版，再切换到 ChatGPT 检查跟随。
- **Rust · 自测** 需要本地已有包含 Token 记录的会话。检查托盘、真实日志、布局、展开和暂停，然后自动退出。

在 src/main.rs 的 ui::run 调用处设断点验证启动。数据解析见 src/data.rs，布局、绘制和交互见 src/ui.rs。Ctrl+Shift+B 编译调试版。

## 构建

使用 Rust stable（edition 2024）。本机已验证 x86_64-pc-windows-gnu。若与旧版 MinGW 链接器冲突，可在 Cargo 用户配置中为该目标设置 `rustflags = ["-C", "link-self-contained=yes"]`。

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo run -- --preview
cargo run -- --self-test
cargo build --release --locked
```

重新构建发布版之前请从托盘退出正在使用该文件的程序。
