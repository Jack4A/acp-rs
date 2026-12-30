// Optional, dependency-free Node bridge. The Rust connection owns this process.
// KAP is an external service. Only the QwenWork children belong to this bridge.
import { spawn } from 'node:child_process';
import { realpathSync } from 'node:fs';
import { randomUUID } from 'node:crypto';
import { isAbsolute } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';

const env = process.env;
const doubao = env.ACP_DESKTOP_PROTOCOL === 'doubao-work';
const assistant = env.ACP_DESKTOP_PROTOCOL === 'workbuddy-assistant';
const kap = env.ACP_DESKTOP_PROTOCOL === 'kap';
const sessions = new Map();
const permissions = new Map();
const send = msg => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...msg }) + '\n');
const fail = (message, code = -32603) => Object.assign(new Error(message), { code, diagnostic: true });
const invalid = () => fail('Unverified session ID or workspace', -32602);
const busy = () => fail('Session busy or controlled by another client', -32009);
const unsupported = () => fail('Unsupported desktop operation', -32601);
const workspace = dir => {
  if (!dir || !isAbsolute(dir)) throw invalid();
  return realpathSync(dir);
};
function output(sid, text) {
  if (text) send({ method: 'session/update', params: { sessionId: sid,
    update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text } } } });
}
function textOnly(blocks) {
  if (!Array.isArray(blocks) || !blocks.length || blocks.some(b => b.type !== 'text' || typeof b.text !== 'string')) throw unsupported();
  return blocks.map(b => b.text).join('\n');
}

// Kimi Agent Protocol. A caller supplies a loopback origin and workspace.
// No probing ports, credential-file lookup, automatic takeover, or session-wide cancel.
const origin = assistant ? 'https://www.workbuddy.cn/openapi/v2/localassistant'
  : doubao ? 'https://open.doubao.com/open-apis/agent/v1' : env.ACP_KAP_ORIGIN;
if (kap && !/^http:\/\/127\.0\.0\.1:[1-9]\d{0,4}$/.test(origin)) throw invalid();
const root = kap ? workspace(env.ACP_KAP_CWD) : null;
const db = env.ACP_DESKTOP_PROTOCOL === 'doubao-desktop'
  ? createDoubaoDesktop(macDoubaoDriver(doubaoMac,env.ACP_DB_BUNDLE,env.ACP_DB_START==='1'),
      workspace(env.ACP_DB_CWD),{workspace,textOnly,output,send,fail,invalid,unsupported,busy,randomUUID,delay})
  : null;
const oc = env.ACP_DESKTOP_PROTOCOL === 'opencode-server'
  ? openCodeService(env.ACP_OPENCODE_CLI,workspace(env.ACP_OPENCODE_CWD),{send,fail,invalid,busy,unsupported,workspace,textOnly,output})
  : null;
const wb = env.ACP_DESKTOP_PROTOCOL === 'wbipc'
  ? createWorkBuddy(workBuddyLibrary(env.ACP_WB_EDITION === 'workbuddy-ai'),
    workspace(env.ACP_WB_CONFIG), workspace(env.ACP_WB_CWD), output, send)
  : null;
const sessionPath = id => {
  if (!id || typeof id !== 'string' || id === '.' || id === '..' || /[\\/]/.test(id)) throw invalid();
  return '/sessions/' + encodeURIComponent(id);
};
async function api(path, body, schema = false) {
  const headers = { 'Content-Type': 'application/json; charset=utf-8' };
  const bearer = assistant ? env.ACP_WORKBUDDY_USER_ACCESS_TOKEN :
    doubao ? env.ACP_DOUBAO_USER_ACCESS_TOKEN : env.ACP_KAP_BEARER;
  if (bearer) headers.Authorization = 'Bearer ' + bearer;
  const response = await fetch(origin + (kap && !schema ? '/api/v1' : '') + path, {
    method: body ? 'POST' : 'GET', headers, redirect: 'error', signal: AbortSignal.timeout(15000),
    body: body ? JSON.stringify(body) : undefined,
  });
  if ([401, 403].includes(response.status)) throw fail('Desktop authorization required', -32000);
  if (response.status === 409) throw busy();
  if (!response.ok) throw fail('Desktop request rejected');
  let size = 0;
  const chunks = [];
  for await (const chunk of response.body) {
    if ((size += chunk.length) > 16 * 1024 * 1024) throw fail('Desktop payload exceeds limit');
    chunks.push(chunk);
  }
  const reply = JSON.parse(Buffer.concat(chunks).toString());
  if (schema) return reply;
  if (kap && [40110, 40111, 40112].includes(reply.code)) throw fail('Kimi authorization required', -32000);
  if (kap && reply.code === 40113) throw fail('Kimi model not configured', -32602);
  if (reply.code === 40931) throw busy();
  if (reply.code !== 0 || !reply.data) throw fail('Desktop request failed');
  return reply.data;
}
function inWorkspace(item) {
  try { return !item.archived && workspace(item.cwd) === root; } catch { return false; }
}
// Kimi Code Desktop 1.8.1 ships KAP 2.11.1. Its published Session type
// predates session_access. Check the server's schema, not just a missing flag.
async function legacyKimiAccess(item) {
  if (Object.hasOwn(item, 'session_access') || item.pending_interaction !== 'none') return false;
  const spec = await api('/openapi.json', undefined, true);
  const props = spec.components?.schemas?.Session?.properties;
  return spec.info?.title === 'Kimi Code Server API' && spec.info.version === '2.11.1' &&
    !!props?.activity && !!props?.pending_interaction && !Object.hasOwn(props, 'session_access') &&
    !!spec.paths?.['/api/v1/sessions/{session_id}/prompts']?.post;
}
async function verifyKimi(id) {
  const item = await api(sessionPath(id));
  if (item.id !== id || !inWorkspace(item)) throw invalid();
  if (item.activity !== 'idle' ||
      (item.pending_interaction && item.pending_interaction !== 'none')) throw busy();
  if (item.session_access?.writable !== true && !await legacyKimiAccess(item)) throw busy();
}
function promptOwners(turn) {
  // Some KAP releases populate prompt_ids on the user item only. Never use
  // "latest reply" as a substitute for identity, even on a new session.
  const owners = new Set();
  for (const part of [turn, ...(turn.items ?? [])]) {
    if (part.prompt_ids == null) continue;
    if (!Array.isArray(part.prompt_ids)) throw invalid();
    for (const id of part.prompt_ids) owners.add(id);
  }
  return owners;
}
async function kimiPrompt(session, text, turn) {
  const sid = session.id;
  await verifyKimi(sid);
  if (turn.cancelled) return { stopReason: 'cancelled' };
  const promptId = randomUUID();
  const path = sessionPath(sid);
  const accepted = await api(path + '/prompts', { prompt_id: promptId, content: [{ type: 'text', text }], permission_mode: 'manual' });
  if (accepted.prompt_id !== promptId) throw invalid();
  for (;;) {
    if (turn.cancelled) throw fail('Detached from KAP. Remote execution status is unknown.');
    const result = await api(path + ':wait', { timeout_ms: 3000 });
    if (result.session?.id !== sid || !inWorkspace(result.session)) throw invalid();
    if (result.pending_interactions?.length) throw fail('Interaction requires the Kimi desktop client');
    const page = await api(path + '/agents/main/turns?page_size=20');
    const own = page.turns?.find(t => promptOwners(t).has(promptId));
    if (own?.status === 'ended') {
      if (promptOwners(own).size !== 1) throw fail('Mixed prompt ownership');
      if (own.outcome === 'interrupted') return { stopReason: 'cancelled' };
      if (own.outcome !== 'completed') throw fail('Native KAP turn failed');
      for (const item of own.items) if (item.type === 'assistant_message') output(sid, item.text);
      return { stopReason: 'end_turn' };
    }
    if (!result.timed_out && result.session.activity === 'idle') throw fail('No matching KAP turn. Outcome unknown.');
    await delay(150);
  }
}

// Doubao Work OpenAPI is server-side. Keep the origin fixed and use only the
// authorization supplied to this bridge by the caller. Never transmit local cwd.
function dbId(id) {
  if (typeof id !== 'string' || !id || id.length > 256 || id === '.' || id === '..' || /[\\/]/.test(id)) throw invalid();
  return encodeURIComponent(id);
}
async function doubaoSession(params, resume) {
  const path = '/sessions';
  if (resume) {
    const id = params.sessionId;
    const { session } = await api(path + '/' + dbId(id));
    if (session?.id !== id) throw invalid();
    if (session.status !== 'idle') throw busy();
    return id;
  }
  const created = await api(path, { uuid: randomUUID() });
  dbId(created.id);
  return created.id;
}
async function doubaoPrompt(session, text, turn) {
  const path = '/sessions/' + dbId(session.id);
  const current = (await api(path)).session;
  if (current?.id !== session.id) throw invalid();
  if (current.status !== 'idle') throw busy();
  if (turn.cancelled) return { stopReason: 'cancelled' };
  const receipt = await api(path + '/events', {
    uuid: randomUUID(), events: [{ type: 'user.message', contents: [{ type: 'text', text }] }],
    agent_config: { model_config: { model: env.ACP_DOUBAO_MODEL, reasoning_effort: 'low' } },
  });
  const entries = receipt.messages ?? [];
  if (entries.some(m => m.session_id !== session.id)) throw invalid();
  const userId = entries.find(m => m.role === 'user')?.id ?? entries.find(m => m.role === 'assistant')?.reply_id;
  dbId(userId);
  const matches = m => m.role === 'assistant' && m.session_id === session.id && m.reply_id === userId;
  let reply = entries.find(matches);
  const deadline = Date.now() + 300000;
  let interrupt = false;
  for (;;) {
    if (Date.now() > deadline) throw fail('Doubao reply timed out. Outcome unknown.');
    if (reply) {
      const responseId = dbId(reply.id);
      if (!matches(reply)) throw invalid();
      if (reply.status === 'completed') {
        const items = [...(reply.items ?? [])].sort((a, b) => a.seq - b.seq);
        for (const item of items) if (item.type === 'text') output(session.id, item.text);
        return { stopReason: 'end_turn' };
      }
      if (reply.status === 'cancelled') return { stopReason: 'cancelled' };
      if (reply.status === 'failed') throw fail('Doubao reply failed');
      if (turn.cancelled && !interrupt) {
        interrupt = true;
        await api(path + '/events', { uuid: randomUUID(), events: [{ type: 'user.interrupt', message_id: reply.id }] });
      }
      await delay(500);
      const next = (await api(path + '/messages/' + responseId)).message;
      if (next?.id !== reply.id) throw invalid();
      reply = next;
    } else {
      await delay(500);
      const page = await api(path + '/messages?order=desc&page_size=20');
      reply = page.messages.find(matches);
    }
  }
}

// QwenWork CN. The first process allocates the native ID during initialize.
// Every subsequent turn gets a new process resuming exactly the same ID.
function startNative(dir, expected) {
  const args = ['--print', '--output-format', 'stream-json', '--input-format', 'stream-json',
    '--permission-prompt-tool', 'stdio', '--cwd', dir, '--permission-mode', 'default',
    '--max-model-request-retries', '0'];
  if (env.ACP_QWENWORK_CONFIG_DIR) args.push('--config-dir', workspace(env.ACP_QWENWORK_CONFIG_DIR));
  if (expected) args.push('--resume', expected);
  const child = spawn(env.ACP_QWENWORK_CLI, args, { cwd: dir, stdio: ['pipe', 'pipe', 'ignore'] });
  const lines = createInterface({ input: child.stdout, crlfDelay: Infinity });
  const client = { child, id: expected, cwd: dir, initialized: false, closed: false };
  const initId = randomUUID();
  const ready = new Promise((resolve, reject) => {
    client.resolve = resolve;
    client.reject = reject;
  });
  const deadline = setTimeout(() => abort(fail('QwenWork initialization timed out')), 30000);
  function write(msg) {
    if (!child.stdin.destroyed) child.stdin.write(JSON.stringify(msg) + '\n');
  }
  client.write = write;
  function abort(error) {
    client.reject(error);
    client.turn?.reject(error);
    child.kill('SIGKILL');
  }
  client.exit = new Promise(resolve => child.once('close', () => {
    clearTimeout(deadline);
    client.closed = true;
    const error = fail('QwenWork exited before completion');
    client.reject(error);
    client.turn?.reject(error);
    for (const [key, p] of permissions) if (p.client === client) permissions.delete(key);
    resolve();
  }));
  child.on('error', () => abort(fail('Unable to start QwenWork')));
  child.stdin.on('error', () => abort(fail('QwenWork channel closed')));
  lines.on('line', line => {
    try {
      if (line.length > 16 * 1024 * 1024) throw fail('Native frame exceeds limit');
      const data = JSON.parse(line);
      if (data.session_id && client.id && data.session_id !== client.id) throw invalid();
      if ((data.type === 'assistant' && data.error === 'authentication_failed') ||
          (data.type === 'result' && data.is_error === true && typeof data.result === 'string' &&
            /^Not logged in\b/i.test(data.result))) {
        throw fail('QwenWork authorization required', -32000);
      }
      if (data.type === 'system' && data.subtype === 'init') {
        if (typeof data.session_id !== 'string' || !data.session_id || workspace(data.cwd) !== dir) throw invalid();
        client.id = data.session_id;
      } else if (data.type === 'control_response' && data.response?.request_id === initId) {
        if (!client.id || !client.observed || data.response.subtype !== 'success') throw invalid();
        clearTimeout(deadline);
        client.initialized = true;
        client.resolve(client);
      } else if (data.type === 'control_request') {
        const r = data.request;
        if (!client.turn || client.turn.cancelled || r?.subtype !== 'can_use_tool' || !data.request_id) throw unsupported();
        const id = randomUUID();
        permissions.set(id, { client, request: data.request_id, tool: r.tool_use_id, input: r.input });
        send({ id, method: 'session/request_permission', params: { sessionId: client.id,
          toolCall: { toolCallId: r.tool_use_id || id, title: r.tool_name, rawInput: r.input },
          options: [{ optionId: 'allow', kind: 'allow_once', name: 'Allow once' },
                    { optionId: 'reject', kind: 'reject_once', name: 'Reject once' }] } });
      } else if (['control_cancel_request','control_cancel'].includes(data.type)) {
        for (const [key, p] of permissions) if (p.client === client && p.request === data.request_id) permissions.delete(key);
      } else if (client.turn && data.type === 'assistant') {
        for (const part of data.message?.content ?? []) if (part.type === 'text') {
          output(client.id, part.text); client.turn.emitted = true;
        }
      } else if (client.turn && data.type === 'result' && !['compact','compaction'].includes(data.subtype)) {
        const turn = client.turn;
        client.turn = null;
        if (turn.cancelled) turn.resolve({ stopReason: 'cancelled' });
        else if (data.is_error) turn.reject(fail('QwenWork turn failed'));
        else {
          if (!turn.emitted && typeof data.result === 'string') output(client.id, data.result);
          turn.resolve({ stopReason: 'end_turn' });
        }
      }
      if (data.type === 'system' && data.subtype === 'init') client.observed = true;
    } catch (err) { abort(err.diagnostic ? err : fail('Invalid QwenWork response')); }
  });
  write({ type: 'control_request', request_id: initId, request: { subtype: 'initialize' } });
  return ready;
}
async function release(client) {
  if (!client || client.closed) return;
  clearTimeout(client.idle);
  client.child.stdin.end();
  const kill = setTimeout(() => client.child.kill('SIGKILL'), 900);
  await client.exit;
  clearTimeout(kill);
}
async function nativePrompt(session, text, turn) {
  let client = session.client;
  clearTimeout(client?.idle);
  if (!client || client.closed) client = await startNative(session.cwd, session.id);
  session.client = client;
  try {
    if (turn.cancelled) return { stopReason: 'cancelled' };
    return await new Promise((resolve, reject) => {
      Object.assign(turn, { resolve, reject });
      client.turn = turn;
      client.write({ type: 'user', message: { role: 'user', content: [{ type: 'text', text }] } });
    });
  } finally {
    await release(client);
    session.client = null;
  }
}
function permissionReply(msg) {
  const p = permissions.get(msg.id);
  if (!p) return;
  permissions.delete(msg.id);
  const { client } = p;
  if (!client.turn || client.turn.cancelled || client.closed) return;
  const answer = msg.result?.outcome;
  const allow = answer?.outcome === 'selected' && answer.optionId === 'allow';
  client.write({ type: 'control_response', response: { subtype: 'success', request_id: p.request,
    response: { behavior: allow ? 'allow' : 'deny', toolUseID: p.tool,
      ...(allow ? { updatedInput: p.input } : { message: 'Denied' }) } } });
}

// The official API exposes a shared assistant, not a directory of ACP sessions.
// Allow one attachment, poll only after the returned message ID, and fail
// closed on interleaved senders, approvals or ambiguous multi-message results.
const assistantId = randomUUID();
async function assistantPrompt(session, text, turn) {
  const { message_id: id } = await api('/message', { msg_type: 'text', content: text });
  if (typeof id !== 'string' || !id) throw invalid();
  const until = Date.now() + 120000;
  while (Date.now() < until) {
    if (turn.cancelled) break;
    const { messages } = await api('/message?message_id=' + encodeURIComponent(id));
    if (turn.cancelled) break;
    if (!Array.isArray(messages)) throw invalid();
    if (!messages.length) { await delay(800); continue; }
    const [reply] = messages;
    if (messages.length !== 1 || !reply.message_id || reply.message_id === id ||
        reply.role !== 'assistant' || reply.msg_type !== 'text' ||
        !Array.isArray(reply.content) || !reply.content.length ||
        reply.content.some(v => typeof v !== 'string')) {
      throw fail('Check the WorkBuddy application for concurrent messages or an approval');
    }
    output(session.id, reply.content.join('\n'));
    return { stopReason: 'end_turn' };
  }
  throw fail('Detached from WorkBuddy. Remote execution status is unknown.');
}

async function request(method, params) {
  if (db) return db.request(method,params);
  if (oc) return oc.request(method,params);
  if (wb) return wb.request(method, params);
  const sid = params.sessionId;
  if (method === 'initialize') {
    if (assistant) {
      if (!env.ACP_WORKBUDDY_USER_ACCESS_TOKEN) throw fail('WorkBuddy OAuth authorization required', -32000);
      if ((await api('')).online !== true) throw fail('WorkBuddy PC assistant is offline');
      return { protocolVersion: 1, agentInfo: { name: 'workbuddy-assistant', version: '1' },
        agentCapabilities: { sessionCapabilities: { close: {} } } };
    }
    if (doubao && !env.ACP_DOUBAO_USER_ACCESS_TOKEN) throw fail('Doubao Work authorization required', -32000);
    if (kap) {
      if (env.ACP_KAP_REGISTRY === '1') {
        const health = await fetch(origin + '/api/v1/healthz', {
          redirect: 'error', signal: AbortSignal.timeout(2000),
        });
        if (!health.ok || (await health.json()).data?.ok !== true) throw invalid();
      }
      // Kimi Code Desktop 1.8.1 returns code 40001 for fields=id even on HTTP 200.
      const list = await api('/sessions?page_size=1');
      if (!Array.isArray(list.items)) throw invalid();
    }
    return { protocolVersion: 1, agentInfo: { name: kap ? 'kimi-kap' : doubao ? 'doubao-work' : 'qwenwork-stream-json', version: '1' },
      agentCapabilities: { sessionCapabilities: { resume: {}, close: {}, ...(kap ? { list: {} } : {}) } } };
  }
  if (method === 'session/list' && kap) {
    if (params.cwd && workspace(params.cwd) !== root) throw invalid();
    const query = new URLSearchParams({ page_size: '50' });
    if (params.cursor) query.set('page_token', params.cursor);
    const page = await api('/sessions?' + query);
    return { sessions: page.items.filter(inWorkspace).map(s => ({ sessionId: s.id, cwd: s.cwd, title: s.title })),
      nextCursor: page.next_page_token };
  }
  if (method === 'session/new' || method === 'session/resume') {
    if (params.mcpServers?.length || params._meta && Object.keys(params._meta).length) throw unsupported();
    const cwd = workspace(params.cwd);
    const resume = method === 'session/resume';
    if (resume && !sid) throw invalid();
    let id, client;
    if (assistant) {
      if (resume) throw unsupported();
      if (sessions.size) throw busy();
      id = assistantId;
    } else if (doubao) {
      id = await doubaoSession(params, resume);
    } else if (kap) {
      if (cwd !== root) throw invalid();
      id = resume ? sid : (await api('/sessions', { cwd, agent_config: { permission_mode: 'manual' } })).id;
      await verifyKimi(id);
    } else {
      client = await startNative(cwd, resume ? sid : undefined);
      id = client.id;
      client.idle = setTimeout(() => { void release(client); }, 60000);
    }
    if (sessions.has(id)) { await release(client); throw busy(); }
    sessions.set(id, { id, cwd, client });
    return resume ? {} : { sessionId: id };
  }
  const session = sessions.get(sid);
  if (!session) throw invalid();
  if (method === 'session/cancel') {
    if (!session.turn) return;
    session.turn.cancelled = true;
    if (!kap && session.client?.turn) {
      const client = session.client;
      client.write({ type: 'control_request', request_id: randomUUID(), request: { subtype: 'interrupt' } });
      setTimeout(() => { if (!client.closed && client.turn) client.child.kill('SIGKILL'); }, 1200).unref();
    }
    return;
  }
  if (method === 'session/close') {
    if (session.turn) throw busy();
    sessions.delete(sid);
    await release(session.client);
    return {};
  }
  if (method !== 'session/prompt') throw unsupported();
  if (session.turn || session.uncertain) throw busy();
  const text = textOnly(params.prompt);
  const turn = { cancelled: false };
  session.turn = turn;
  try {
    if (assistant) return await assistantPrompt(session, text, turn);
    return await (kap ? kimiPrompt : doubao ? doubaoPrompt : nativePrompt)(session, text, turn);
  } catch (error) {
    session.uncertain = true;
    throw error;
  } finally { session.turn = null; }
}

const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });
lines.on('line', line => {
  let msg;
  try { msg = JSON.parse(line); } catch { return; }
  if (!msg.method) { if(wb) wb.reply(msg); else permissionReply(msg); return; }
  request(msg.method, msg.params ?? {}).then(result => {
    if (msg.id != null) send({ id: msg.id, result });
  }, err => {
    if (msg.id != null) send({ id: msg.id, error: err?.diagnostic
      ? { code: err.code, message: err.message }
      : { code: -32603, message: 'Desktop operation failed. No automatic retry.' } });
  });
});
lines.on('close', async () => {
  try { oc?.close(); await wb?.close(); } finally { process.exit(0); }
});
