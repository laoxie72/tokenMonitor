const vscode = require('vscode')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
exports.run = async function () {
  const root = process.env.TOKEN_MONITOR_TEST
  assert(root && root === process.env.CODEX_HOME && path.basename(root).startsWith('tm-test-'))
  const log = path.join(root,'sessions','rollout-host.jsonl')
  const now = Date.now()
  const event = n => JSON.stringify({type:'token_usage_record', timestamp:new Date(now - (n === 100 ? 10000 : 0)).toISOString(),
    payload:{thread_token_usage:{total_tokens:n,input_tokens:n*.8,cached_input_tokens:n*.4,output_tokens:n*.2}}})+'\n'
  try {
    const ext = vscode.extensions.getExtension('laoxie72.token-monitor')
    const api = await ext.activate()
    const run = name => vscode.commands.executeCommand('tokenMonitor.' + name)
    await run('refresh')
    assert.match(api.snapshot().text,/Codex —/)
    fs.mkdirSync(path.dirname(log),{recursive:true})
    fs.writeFileSync(log,JSON.stringify({payload:{cwd:root}})+'\n'+event(100))
    await run('refresh')
    assert.match(api.snapshot().text,/Σ 100.*Cache 50.0%/)
    assert.match(api.snapshot().text,/TTFT —/)
    await run('details')
    fs.appendFileSync(log,event(400) + JSON.stringify({type:'event_msg',
      payload:{type:'task_complete',time_to_first_token_ms:4291}})+'\n')
    await new Promise(resolve => setTimeout(resolve,1700))
    assert(api.snapshot().visible)
    assert.match(api.snapshot().text,/TTFT 4\.29s/)
    assert.match(api.snapshot().tooltip,/4291 ms/)
    assert.match(api.snapshot().text,/All 30\.0  Out 6\.0 t\/s.*Σ 400/)
    await vscode.workspace.getConfiguration('tokenMonitor').update('rate','output',true)
    await run('refresh')
    assert.match(api.snapshot().text,/Out 6\.0 t\/s/)
    fs.writeFileSync(path.join(root,'result.txt'),'PASS '+api.snapshot().text)
  } catch(e) {
    fs.writeFileSync(path.join(root,'result.txt'),e.stack)
    throw e
  }
}
