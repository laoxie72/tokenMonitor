# Codex Token Monitor

在 VS Code 里使用 Codex 时，右下角状态栏可以同时显示当前会话的 Token 总消耗速率、模型输出速率、首 Token 时间、累计用量、缓存命中率和上下文占用。点击状态栏即可查看输入、输出、缓存明细和正在跟踪的会话。

```text
All 320.0  Out 24.0 t/s · 2s前  ·  TTFT 4.29s  ·  Σ 128K  ·  Cache 92.0%  ·  Ctx 38.0%
```

扩展只读本机 Codex 会话日志，默认目录为 `~/.codex/sessions`。如果设置了 `CODEX_HOME`，则读取该目录下的 `sessions`。无需 API Key，扩展不会上传对话内容。

## 如何读懂状态栏

| 指标 | 含义 |
| --- | --- |
| All | 每秒输入与输出 Token 的合计，包含缓存输入 |
| Out | 每秒输出 Token，已计入 All |
| 2s前 | 距上一次用量增加的时间 |
| TTFT | 最近已完成回合的首 Token 等待时间。Codex 在回合结束时写入 time_to_first_token_ms，缺少记录时显示 —。 |
| Σ | 当前会话累计消耗的 Token 数 |
| Cache | 累计缓存输入占累计输入的比例 |
| Ctx | 最近一次请求用量占上下文窗口的比例估算 |

**默认每秒检查一次日志。** Codex 会分批写入用量。扩展计算相邻两条不同用量记录之间的 Token 增量，再除以时间间隔来估算速率，间隔包含等待时间。例如，10 秒内累计增加 3,200 个 Token，其中输出增加 240 个，状态栏就会显示 `All 320.0  Out 24.0 t/s`。首次采样或连续 30 秒没有新用量时，速率显示为 `—`。

## 安装与使用

从源码构建需要 Node.js 22.13 或更高版本、pnpm 11.25.0 和 VS Code 1.96 或更高版本。在项目根目录运行以下命令。

```sh
pnpm install --frozen-lockfile
pnpm test
pnpm run vsix
code --install-extension ./token-monitor.vsix
```

1. 在 VS Code 中打开项目并开始一次本地 Codex 对话。若升级后仍显示旧版，执行 `Developer: Reload Window`。
2. 点击右下角的指标，在状态栏上方的提示卡中查看本次数据快照。需要持续查看时，执行 **Token Monitor: 查看详情** 打开侧栏。
3. 同时使用多个对话时，按 `Ctrl+Shift+P`，执行 **Token Monitor: 选择会话**，锁定想观察的对话。选择“自动匹配”可恢复自动跟踪。

自动模式优先跟踪工作区内最近更新的会话。没有匹配项时，扩展会选择全局最近更新的会话，因此可能与当前前台对话不同。

## 设置

在 VS Code 设置中搜索 `tokenMonitor`。以下是默认配置。

```json
{
  "tokenMonitor.refreshSeconds": 1,
  "tokenMonitor.rate": "both",
  "tokenMonitor.fields": ["rate", "ttft", "total", "cache", "context"]
}
```

刷新间隔可设为 1 至 60 秒。将 `rate` 改为 `total` 或 `output` 可只显示一种速率。调整 `fields` 数组可以隐藏或重排指标。

## 项目结构

- [packages/core](packages/core) 负责发现会话、增量读取日志和计算指标。
- [apps/vscode](apps/vscode) 提供状态栏、详情视图和会话选择。
- [apps/desktop](apps/desktop) 提供 Rust 原生 Windows 桌面监控条，支持窗口跟随、点击展开和手动锁定会话。