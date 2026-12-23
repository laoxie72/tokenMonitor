import { readdir, stat } from 'node:fs/promises'
import { createReadStream } from 'node:fs'
import { homedir } from 'node:os'
import { join } from 'node:path'
import { Metrics } from './metrics.js'

export async function discover(root = join(process.env.CODEX_HOME || join(homedir(), '.codex'), 'sessions')) {
  const entries = await readdir(root, { recursive: true, withFileTypes: true })
  return entries.filter(e => e.isFile() && /^rollout-.*\.jsonl$/.test(e.name))
    .map(e => join(e.parentPath, e.name))
}

// Poll serially. Only advance the cursor past complete newline-delimited events.
export class SessionReader {
  private offset = 0
  private inode?: number
  private metrics = new Metrics()
  constructor(readonly path: string) {}

  async poll() {
    const { size, ino } = await stat(this.path)
    if (size < this.offset || ino !== this.inode) {
      this.metrics = new Metrics()
      this.offset = 0
      this.inode = ino
    }
    if (size > this.offset) {
      let pending = ''
      const stream = createReadStream(this.path, { start: this.offset, end: size - 1, encoding: 'utf8' })
      for await (const chunk of stream) {
        const lines = (pending + chunk).split('\n')
        pending = lines.pop()!
        for (const line of lines) {
          this.offset += Buffer.byteLength(line) + 1
          if (line.includes('token_count') || line.includes('token_usage_record') ||
              line.includes('task_complete') || line.includes('compacted')) this.metrics.ingest(line)
        }
      }
    }
    return this.metrics.snapshot()
  }
}
