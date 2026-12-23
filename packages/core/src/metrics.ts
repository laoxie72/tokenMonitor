type Usage = {
  total_tokens: number
  input_tokens: number
  cached_input_tokens: number
  output_tokens: number
}

function valid(u: any): u is Usage {
  return u && [u.total_tokens, u.input_tokens, u.cached_input_tokens, u.output_tokens]
    .every(n => Number.isSafeInteger(n) && n >= 0) && u.cached_input_tokens <= u.input_tokens
}

// One instance per session. Both formats report cumulative counters.
export class Metrics {
  private current?: Usage
  private windowSize?: number
  private context?: number
  private lastTtftMs: number | null = null
  private updated?: number
  private interval?: { seconds: number, total: number, output: number }

  ingest(line: string) {
    let event
    try { event = JSON.parse(line) } catch { return }
    const p = event?.payload
    if (event?.type === 'event_msg' && p?.type === 'task_complete') {
      const ms = p.time_to_first_token_ms
      this.lastTtftMs = Number.isFinite(ms) && ms >= 0 ? ms : null
      return
    }
    if (event?.type === 'compacted' || (event?.type === 'event_msg' && p?.type === 'context_compacted')) {
      this.context = undefined
      return
    }
    const legacy = event?.type === 'event_msg' && p?.type === 'token_count'
    if (!legacy && event?.type !== 'token_usage_record') return
    const info = legacy ? p.info : p
    const total = legacy ? info?.total_token_usage : info?.thread_token_usage
    const last = legacy ? info?.last_token_usage : info?.usage
    const time = Date.parse(event.timestamp)
    if (!valid(total) || !Number.isFinite(time)) return
    const previous = this.current
    if (previous && total.total_tokens < previous.total_tokens) return
    const size = info.model_context_window
    if (Number.isSafeInteger(size) && size > 0) this.windowSize = size
    if (total.total_tokens === previous?.total_tokens) return
    this.context = valid(last) ? last.total_tokens : undefined
    this.current = total
    const seconds = this.updated === undefined ? 0 : (time - this.updated) / 1000
    this.updated = time
    this.interval = previous && seconds > 0 ? {
      seconds,
      total: (total.total_tokens - previous.total_tokens) / seconds,
      output: Math.max(0, total.output_tokens - previous.output_tokens) / seconds
    } : undefined
  }

  snapshot(now = Date.now()) {
    const u = this.current
    if (!u || this.updated === undefined) return null
    const ageSeconds = Math.max(0, Math.floor((now - this.updated) / 1000))
    // A stale sample gives no evidence of the current speed.
    const rate = ageSeconds < 30 ? this.interval : undefined
    return {
      lastTtftMs: this.lastTtftMs,
      totalTokens: u.total_tokens,
      inputTokens: u.input_tokens,
      outputTokens: u.output_tokens,
      cachedTokens: u.cached_input_tokens,
      cacheRatio: u.input_tokens ? u.cached_input_tokens / u.input_tokens : null,
      estimatedContextRatio: this.windowSize && this.context !== undefined
        ? this.context / this.windowSize : null,
      ageSeconds,
      intervalSeconds: rate?.seconds ?? null,
      tokensPerSecond: rate?.total ?? null,
      outputPerSecond: rate?.output ?? null
    }
  }
}
