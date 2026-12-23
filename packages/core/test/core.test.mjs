import test from 'node:test'
import assert from 'node:assert/strict'
import { mkdtemp, writeFile, appendFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { Metrics, SessionReader, discover } from '../dist/index.js'

const usage = n => ({ total_tokens: n, input_tokens: n * .8, cached_input_tokens: n * .4, output_tokens: n * .2 })
const record = (n, legacy = false) => JSON.stringify({
  timestamp: new Date(1000 * n).toISOString(),
  type: legacy ? 'event_msg' : 'token_usage_record',
  payload: legacy ? { type: 'token_count', info: { model_context_window: 200,
    total_token_usage: usage(n), last_token_usage: usage(30) } }
    : { thread_token_usage: usage(n), usage: usage(30) }
})

test('deduplicates formats and expires rolling rates', () => {
  const m = new Metrics()
  m.ingest(record(100))
  m.ingest(record(130))
  m.ingest(record(130, true))
  m.ingest('broken')
  const s = m.snapshot(130000)
  assert.equal(s.totalTokens, 130)
  assert.equal(s.cacheRatio, .5)
  assert.equal(s.estimatedContextRatio, .15)
  assert.equal(s.tokensPerSecond, 1)
  assert.equal(s.outputPerSecond, .2)
  assert.equal(m.snapshot(160000).tokensPerSecond, 0)
  m.ingest('{"type":"compacted"}')
  assert.equal(m.snapshot().estimatedContextRatio, null)
})

test('discovers logs, waits for newlines and resets on truncation', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'token-monitor-'))
  t.after(() => rm(dir, {recursive:true}))
  const path = join(dir, 'rollout-test.jsonl')
  await writeFile(path, record(100, true) + '\n' + record(130))
  assert.deepEqual(await discover(dir), [path])
  const reader = new SessionReader(path)
  assert.equal((await reader.poll()).totalTokens, 100)
  await appendFile(path, '\n')
  assert.equal((await reader.poll()).totalTokens, 130)
  await writeFile(path, record(50) + '\n')
  assert.equal((await reader.poll()).totalTokens, 50)
})
