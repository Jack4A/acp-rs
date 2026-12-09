// Direct official SDK reference. Same fixture, data and one persistent Session.
import { pathToFileURL } from 'node:url';
import { spawn } from 'node:child_process';
import { performance } from 'node:perf_hooks';
import { Input } from './claude.mjs';
const [sdk, fixture, roundsValue = '1000', chunksValue = '1'] = process.argv.slice(2);
const { query } = await import(pathToFileURL(`${sdk}/node_modules/@anthropic-ai/claude-agent-sdk/sdk.mjs`));
const rounds = Number(roundsValue), chunks = Number(chunksValue);
const input = new Input();
const q = query({ prompt: input, options: {
  permissionMode: 'default', includePartialMessages: true,
  extraArgs: { 'replay-user-messages': null },
  env: { ...process.env, CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS: '1' },
  pathToClaudeCodeExecutable: fixture,
  spawnClaudeCodeProcess: opts => spawn(fixture, opts.args, { cwd: opts.cwd, env: opts.env, signal: opts.signal, stdio: ['pipe','pipe','pipe'] }),
}});
let pending, events = 0, bytes = 0;
const consume = (async () => {
  for await (const message of q) {
    if (message.type === 'stream_event' && message.event.delta?.type === 'text_delta') {
      events++; bytes += Buffer.byteLength(message.event.delta.text);
    }
    if (message.type === 'result') { const resolve = pending; pending = null; resolve?.(); }
  }
})();
await q.initializationResult();
const start = performance.now();
for (let i = 0; i < rounds; i++) {
  const done = new Promise(resolve => { pending = resolve; });
  input.push({ type:'user', session_id:'bench', parent_tool_use_id:null, message:{role:'user',content:[{type:'text',text:String(chunks)}]} });
  await done;
}
const prompt_wall_ms = performance.now()-start;
input.close(); q.close(); await consume.catch(() => {});
if (events !== rounds*chunks || bytes !== events*64) throw Error(`event loss: ${events} / ${bytes}`);
console.log(JSON.stringify({client:'direct-sdk',rounds,chunks_per_round:chunks,events,bytes,prompt_wall_ms,events_per_second:events*1000/prompt_wall_ms}));
