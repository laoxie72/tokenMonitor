import * as v from 'vscode'
import { basename, relative, isAbsolute, sep } from 'node:path'
import { open, stat } from 'node:fs/promises'
import { discover, SessionReader } from '../../../packages/core/src/index.js'

type Session = { path: string, cwd: string, time: number }
const config = () => v.workspace.getConfiguration('tokenMonitor')
const pct = (n: number | null) => n === null ? '—' : (n * 100).toFixed(1) + '%'
const compact = new Intl.NumberFormat('en', { notation: 'compact', maximumFractionDigits: 1 })
const id = (path: string) => basename(path, '.jsonl').slice(-36)
const inside = (root: string, cwd: string) => {
  if (!cwd) return false
  const r = relative(root, cwd)
  return !isAbsolute(r) && r !== '..' && !r.startsWith('..' + sep)
}

async function directory(path: string): Promise<string> {
  const f = await open(path, 'r')
  try {
    const buf = Buffer.alloc(65536)
    const { bytesRead } = await f.read(buf)
    const line = buf.toString('utf8', 0, bytesRead).split('\n')[0]
    const cwd = JSON.parse(line).payload?.cwd
    return typeof cwd === 'string' ? cwd : ''
  } catch { return '' } finally { await f.close() }
}

export function activate(ctx: v.ExtensionContext) {
  const bar = v.window.createStatusBarItem('tokenMonitor', v.StatusBarAlignment.Right, 100)
  bar.name = 'Codex Token Monitor'
  const hint = '点击查看 Token 用量详情'
  bar.command = 'tokenMonitor.showCard'
  bar.tooltip = hint
  let resetHint: NodeJS.Timeout | undefined
  const changed = new v.EventEmitter<void>()
  let rows: v.TreeItem[] = []
  const tree = v.window.createTreeView('tokenMonitor.stats', { treeDataProvider: {
    getTreeItem: (item: v.TreeItem) => item, getChildren: () => rows, onDidChangeTreeData: changed.event
  }})
  let pinned = ctx.workspaceState.get<string>('session')
  let sessions: Session[] = []
  let reader: SessionReader | undefined
  let nextScan = 0
  let stopped = false
  let timer: NodeJS.Timeout
  const cache = new Map<string,string>()
  function row(label: string, value: string) {
    const item = new v.TreeItem(label)
    item.description = value
    item.tooltip = label + '  ' + value
    return item
  }
  function render(text: string, data: v.TreeItem[], level = 0) {
    if (stopped) return
    const pick = row('选择会话', pinned ? '已锁定' : '自动')
    pick.command = { command: 'tokenMonitor.select', title: '选择会话' }
    pick.iconPath = new v.ThemeIcon('list-selection')
    rows = [pick, ...data]
    bar.text = '$(pulse) ' + text
    bar.backgroundColor = level >= .7 ? new v.ThemeColor(level >= .9 ?
      'statusBarItem.errorBackground' : 'statusBarItem.warningBackground') : undefined
    bar.show()
    changed.fire()
  }

  async function scan() {
    const found: Session[] = []
    for (const path of await discover()) {
      try {
        const time = (await stat(path)).mtimeMs
        const cwd = cache.get(path) || await directory(path)
        if (cwd) cache.set(path, cwd)
        found.push({ path, cwd, time })
      } catch { /* Rotated or unavailable log */ }
    }
    sessions = found.sort((a,b) => b.time - a.time)
    nextScan = Date.now() + 10000
  }

  async function update(force: boolean) {
    if (force || (!pinned && Date.now() >= nextScan) || !sessions.length) await scan()
    const folders = v.workspace.workspaceFolders || []
    const match = sessions.find(s => folders.some(f => inside(f.uri.fsPath, s.cwd)))
    const active = pinned ? sessions.find(s => s.path === pinned) : match || sessions[0]
    if (!active) {
      render('Codex —', [row('状态', pinned ? '锁定的会话不可用，请重新选择' : '等待本地 Codex 会话')])
      return
    }
    if (reader?.path !== active.path) reader = new SessionReader(active.path)
    const s = await reader.poll()
    const meta = [row('会话', id(active.path)), row('目录', active.cwd || '未知'),
      row('来源', pinned ? '手动锁定' : match ? '工作区最近更新' : '全局最近更新')]
    if (!s) { render('Codex —', [...meta, row('状态','等待用量记录')]); return }
    const mode = config().get<string>('rate', 'both')
    const fmt = (n: number | null) => n === null ? '—' : n.toFixed(1)
    const speeds = [
      mode !== 'output' && 'All ' + fmt(s.tokensPerSecond),
      mode !== 'total' && 'Out ' + fmt(s.outputPerSecond)
    ].filter(Boolean).join('  ')
    const age = s.intervalSeconds === null ? '' : ' · ' + s.ageSeconds + 's前'
    const ms = s.lastTtftMs
    const ttft = ms === null ? '—' : ms < 1000 ? ms + 'ms' : (ms / 1000).toFixed(2) + 's'
    const fields: Record<string,string> = {
      rate: speeds + ' t/s' + age,
      ttft: 'TTFT ' + ttft,
      total: 'Σ ' + compact.format(s.totalTokens),
      cache: 'Cache ' + pct(s.cacheRatio),
      context: 'Ctx ' + pct(s.estimatedContextRatio)
    }
    const text = config().get<string[]>('fields', Object.keys(fields)).map(k => fields[k]).filter(Boolean).join('  ·  ')
    render(text || 'Codex', [
      row('总消耗 / 秒（估算）', fmt(s.tokensPerSecond)),
      row('输出 / 秒（估算）', fmt(s.outputPerSecond)),
      row('首 Token 时间（最近已完成回合）', ms === null ? '暂无记录' : ms + ' ms'),
      row('采样间隔', s.intervalSeconds === null ? '等待新记录' : s.intervalSeconds.toFixed(2) + ' 秒'),
      row('用量更新', s.ageSeconds + ' 秒前'),
      row('累计 Token', s.totalTokens.toLocaleString()), row('输入', s.inputTokens.toLocaleString()),
      row('输出', s.outputTokens.toLocaleString()), row('缓存输入', s.cachedTokens.toLocaleString()),
      row('缓存命中', pct(s.cacheRatio)), row('上下文估算', pct(s.estimatedContextRatio)), ...meta
    ], s.estimatedContextRatio ?? 0)
  }

  let queue = Promise.resolve()
  function tick(force = false) {
    queue = queue.then(async () => {
      if (stopped) return
      clearTimeout(timer)
      try { await update(force) }
      catch {
        nextScan = 0
        render('Codex —', [row('状态','无法读取会话，请检查本地 sessions 目录或重新选择')])
      }
      if (!stopped) timer = setTimeout(() => tick(), Math.max(1, config().get<number>('refreshSeconds',1)) * 1000)
    })
    return queue
  }
  ctx.subscriptions.push(tree, bar, changed, { dispose() { stopped = true; clearTimeout(timer) } },
    { dispose() { clearTimeout(resetHint) } },
    v.commands.registerCommand('tokenMonitor.showCard', async () => {
      clearTimeout(resetHint)
      bar.tooltip = rows.map(row => row.tooltip).join('\n') || '等待用量记录'
      // Let the extension host publish the tooltip before asking VS Code to show it.
      await new Promise(resolve => setTimeout(resolve, 20))
      if (stopped) return
      resetHint = setTimeout(() => { bar.tooltip = hint }, 10000)
      await v.commands.executeCommand('workbench.action.showHover')
    }),
    v.commands.registerCommand('tokenMonitor.details', () => v.commands.executeCommand('tokenMonitor.stats.focus')),
    v.commands.registerCommand('tokenMonitor.refresh', () => tick(true)),
    v.commands.registerCommand('tokenMonitor.select', async () => {
      await tick(true)
      const choice = await v.window.showQuickPick([
        { label: '$(sync) 自动匹配', path: undefined },
        ...sessions.map(s => ({label: id(s.path), description: new Date(s.time).toLocaleString(),
          detail: s.cwd, path: s.path }))
      ], { title: 'Codex 会话', matchOnDetail: true })
      if (!choice) return
      pinned = choice.path
      await ctx.workspaceState.update('session', pinned)
      await tick(true)
    }),
    v.workspace.onDidChangeConfiguration(e => { if (e.affectsConfiguration('tokenMonitor')) void tick() }),
    v.workspace.onDidChangeWorkspaceFolders(() => tick(true)))
  void tick()
  return { snapshot: () => ({
    text: bar.text, tooltip: bar.tooltip, command: bar.command, visible: tree.visible,
    details: rows.map(item => item.description)
  }) }
}
