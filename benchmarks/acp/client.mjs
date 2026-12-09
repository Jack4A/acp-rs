// Six-client comparison: Node drivers. Only the selected SDK is imported.
import { performance } from 'node:perf_hooks';
import { spawn } from 'node:child_process';
import { Readable, Writable } from 'node:stream';
import { once } from 'node:events';
import assert from 'node:assert/strict';
const [mode, roundsArg, chunksArg, sessionsArg, executable] = process.argv.slice(2);
const rounds = Number(roundsArg), chunks = Number(chunksArg), count = Number(sessionsArg);
const args = JSON.parse(process.env.BENCH_AGENT_ARGS ?? '[]');
const real = process.env.BENCH_REAL === '1', nonce = process.env.BENCH_NONCE ?? 'SDKPERF';
const cwd = process.env.BENCH_CWD ?? process.cwd();
const imported = performance.now();
const sdk = await import(mode === 'ours-node'
  ? (process.env.BENCH_NODE_SDK_URL ?? new URL('../../../acp-ts/npm/index.mjs', import.meta.url).href) : '@agentclientprotocol/sdk');
const importMs = performance.now() - imported;
const prompt = (session, round) => !real ? String(chunks) : round === 0
  ? `Remember exactly ${nonce}-${session} for this conversation. Reply exactly ACK ${nonce}-${session}. Do not use tools.`
  : 'Recall the exact code I asked you to remember. Start with that code, then explain connection pooling in 60 English words. Do not use tools.';
function sample() { return { start: performance.now(), first: null, events: 0, bytes: 0, text: '' }; }
function observe(s, text) {
  if (!text) return;
  s.first ??= performance.now() - s.start;
  s.events++; s.bytes += Buffer.byteLength(text);
  if (real) s.text += text;
}
function finish(s, session, round) {
  assert.ok(real ? s.text.includes(`${nonce}-${session}`) && (round === 0 || s.bytes >= 128)
    : s.events === chunks && s.bytes === chunks * 64, `invalid output: ${s.events}/${s.bytes}`);
  return { session, round, elapsed_ms: performance.now() - s.start, first_text_ms: s.first,
    events: s.events, bytes: s.bytes, passed: true };
}
const init = performance.now();
let initialization, start, cpuStart, turns, child, agent, promptWall, promptCpu;
try {
  if (mode === 'ours-node') {
    agent = await sdk.Agent.command(executable, { args });
    const sessions = [];
    for (let i = 0; i < count; i++) sessions.push(await agent.session(cwd));
    initialization = performance.now() - init;
    start = performance.now(); cpuStart = process.cpuUsage();
    turns = (await Promise.all(sessions.map(async (session, index) => {
      const rows = [];
      for (let round = 0; round < rounds; round++) {
        const s = sample(); const turn = await session.start(prompt(index, round));
        for await (const e of turn) if (e.text != null) observe(s, e.text);
        assert.equal((await turn.result()).stopReason, 'end_turn');
        rows.push(finish(s, index, round));
      }
      return rows;
    }))).flat();
  } else {
    const samples = new Map();
    child = spawn(executable, args, { env: process.env, cwd, stdio: ['pipe', 'pipe', 'pipe'] });
    child.stderr.on('data', () => {});
    const app = sdk.client()
      .onNotification('session/update', ({ params }) => {
        const s = samples.get(params.sessionId), u = params.update;
        if (s && u.sessionUpdate === 'agent_message_chunk' && u.content.type === 'text') observe(s, u.content.text);
      })
      .onRequest('session/request_permission', () => ({ outcome: { outcome: 'cancelled' } }));
    const stream = sdk.ndJsonStream(Writable.toWeb(child.stdin), Readable.toWeb(child.stdout));
    const connection = app.connect(stream);
    try {
      const cx = connection.agent;
      await cx.request('initialize', { protocolVersion: 1, clientCapabilities: {} });
      const sessions = [];
      for (let i = 0; i < count; i++) sessions.push((await cx.request('session/new', { cwd, mcpServers: [] })).sessionId);
      initialization = performance.now() - init;
      start = performance.now(); cpuStart = process.cpuUsage();
      turns = (await Promise.all(sessions.map(async (id, index) => {
        const rows = [];
        for (let round = 0; round < rounds; round++) {
          const s = sample(); samples.set(id, s);
          const r = await cx.request('session/prompt', { sessionId: id, prompt: [{ type: 'text', text: prompt(index, round) }] });
          assert.equal(r.stopReason, 'end_turn');
          rows.push(finish(s, index, round)); samples.delete(id);
        }
        return rows;
      }))).flat();
      promptWall = performance.now() - start;
      promptCpu = process.cpuUsage(cpuStart);
    } finally { connection.close(); }
  }
  const usage = promptCpu ?? process.cpuUsage(cpuStart);
  const result = { client: mode, rounds, chunks, sessions: count, import_ms: importMs,
    initialization_ms: initialization, prompt_wall_ms: promptWall ?? performance.now() - start,
    prompt_cpu_ms: (usage.user + usage.system) / 1000,
    peak_client_rss_mib: process.resourceUsage().maxRSS / 1024,
    events: turns.reduce((n, t) => n + t.events, 0), bytes: turns.reduce((n, t) => n + t.bytes, 0), turns };
  console.log(JSON.stringify(result));
} finally {
  if (agent) await agent.shutdown();
  if (child && child.exitCode == null) {
    child.stdin.end(); child.kill('SIGTERM');
    await Promise.race([once(child, 'exit'), new Promise(r => setTimeout(r, 1000).unref())]);
    if (child.exitCode == null && child.signalCode == null) child.kill('SIGKILL');
  }
}
