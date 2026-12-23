# Codex Token Monitor

在 VS Code 状态栏显示本机 Codex 用量。点击指标可在状态栏上方查看详情快照。执行“Token Monitor: 查看详情”可打开持续更新的侧栏。通过命令 “Token Monitor: 选择会话” 锁定会话或恢复自动匹配。

自动模式优先选择工作区内最近更新的会话，无匹配时跟踪全局最近更新的会话。默认每秒检查当前日志。All 统计输入和输出，Out 仅统计输出，单位均为 Token/秒。两项速率均按相邻两次累计用量的增量除以记录间隔估算，包含等待时间。首次采样或连续 30 秒没有新增用量时显示 —。设置 tokenMonitor.rate 为 both 可同时显示两项。上下文为最近一次请求用量占窗口的估算。仅读取本地 Codex 会话文件。

TTFT 表示最近已完成回合的首 Token 等待时间。Codex 在回合结束时写入 time_to_first_token_ms，缺少记录时显示 —。若已自定义 tokenMonitor.fields，请在列表中加入 "ttft"。
