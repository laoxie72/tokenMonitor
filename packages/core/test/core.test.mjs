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

test('deduplicates formats and expires stale rates', () => {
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
  assert.equal(m.snapshot(160000).tokensPerSecond, null)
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

test('uses elapsed time between distinct records, not the poll interval', () => {
  const m = new Metrics()
  const add = (n, time) => m.ingest(JSON.stringify({
    ...JSON.parse(record(n)), timestamp: new Date(time).toISOString()
  }))
  add(100, 1000)
  assert.equal(m.snapshot(1000).tokensPerSecond, null)
  add(100, 2500)
  add(400, 3500)
  const s = m.snapshot(4500)
  assert.equal(s.ageSeconds, 1)
  assert.equal(s.tokensPerSecond, 120)
  assert.equal(s.outputPerSecond, 24)
  add(450, 3500)
  assert.equal(m.snapshot(3500).tokensPerSecond, null)
})

test('TTFT reflects only the latest completed turn and accepts zero', () => {
  const m = new Metrics()
  m.ingest(record(100))
  const send = (type, ms) => m.ingest(JSON.stringify({
    type: 'event_msg', payload: {type, time_to_first_token_ms: ms}
  }))
  assert.equal(m.snapshot().lastTtftMs, null)
  send('task_complete', 4291)
  send('task_started')
  m.ingest(record(130))
  assert.equal(m.snapshot().lastTtftMs, 4291)
  for (const invalid of [undefined, -1, '123', null]) {
    send('task_complete', 0)
    assert.equal(m.snapshot().lastTtftMs, 0)
    send('task_complete', invalid)
    assert.equal(m.snapshot().lastTtftMs, null)
  }
})
