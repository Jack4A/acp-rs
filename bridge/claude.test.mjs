import { test } from 'node:test';
import assert from 'node:assert/strict';
import { Input, Session, negotiateHooks } from './claude.mjs';
function fixture() {
  const messages = [];
  const session = new Session({ id: 'session', cwd: '.', query: null,
    send: async v => messages.push(v), ask: null });
  session.q = {}; session.input = new Input();
  return { session, messages };
}
const result = text => ({ type: 'result', is_error: false, result: text });
const idle = { type: 'system', subtype: 'session_state_changed', state: 'idle' };
const blocks = text => [{ type: 'text', text }];
test('tool_use and out-of-order tool_result blocks retain IDs, inputs and errors', async () => {
  const { session, messages } = fixture();
  await session.event({ type: 'assistant', message: { content: [
    { type: 'tool_use', id: 'r', name: 'Read', input: { file_path: '项目.md' } },
    { type: 'tool_use', id: 'w', name: 'Edit', input: { file_path: 'other.md' } },
  ] } });
  await session.event({ type: 'user', message: { content: [
    { type: 'tool_result', tool_use_id: 'w', is_error: true, content: 'denied' },
    { type: 'tool_result', tool_use_id: 'r', content: blocks('ok') },
  ] } });
  const updates = messages.map(m => m.params.update);
  assert.deepEqual(updates.map(u => [u.sessionUpdate, u.toolCallId, u.status]), [
    ['tool_call', 'r', 'in_progress'], ['tool_call', 'w', 'in_progress'],
    ['tool_call_update', 'w', 'failed'], ['tool_call_update', 'r', 'completed'],
  ]);
  assert.equal(updates[0].name, 'Read');
  assert.deepEqual(updates[0].rawInput, { file_path: '项目.md' });
  assert.equal(updates[2].rawOutput, 'denied');
  assert.deepEqual(updates[3].rawOutput, blocks('ok'));
});
test('intermediate result and idle cannot finish a steer before echo and its result', async () => {
  const { session: s } = fixture();
  const done = s.prompt(blocks('initial'));
  await Promise.resolve();
  await s.input.next();
  const response = s.steer(blocks('new instruction'));
  assert.equal(response.priority, 'now');
  const { value: injected } = await s.input.next();
  assert.equal(response.messageId, injected.uuid);
  await s.event(result('old execution cycle')); await s.event(idle);
  assert.ok(s.active);
  await s.event({ type: 'user', uuid: injected.uuid, message: { content: [] } });
  await s.event(idle); assert.ok(s.active, 'old candidate must not answer a newly echoed input');
  await s.event(result('new instruction done')); assert.ok(s.active);
  await s.event(idle);
  assert.equal((await done).native.result, 'new instruction done');
});
test('stamped result can confirm consumption without a replay; every queued echo must be covered', async () => {
  const { session: s } = fixture();
  const done = s.prompt(blocks('initial')); await Promise.resolve();
  const first = s.steer(blocks('one')); const second = s.steer(blocks('two'));
  await s.event({ ...result('only one'), user_message_uuids: [first.messageId] });
  assert.ok(s.active);
  await s.event({ ...result('both done'), user_message_uuids: [first.messageId, second.messageId] });
  assert.equal((await done).native.result, 'both done');
  assert.equal(s.steer(blocks('idle')).outcome, 'promptRequired');
});
test('pending permission chooses later priority without answering or cancelling the permission', async () => {
  const { session: s } = fixture();
  let answer;
  s.ask = () => new Promise(resolve => { answer = resolve; });
  const done = s.prompt(blocks('initial')); await Promise.resolve();
  const permission = s.permission('Write', { file_path: 'test' }, { signal: new AbortController().signal });
  assert.equal(s.openInputs, 1);
  assert.equal(s.steer(blocks('add context')).priority, 'later');
  assert.equal(s.openInputs, 1);
  answer({ outcome: { optionId: 'allow' } });
  assert.equal((await permission).behavior, 'allow'); assert.equal(s.openInputs, 0);
  s.fail(new Error('test cleanup')); await assert.rejects(done, /cleanup/);
});
test('late idle from a previous ordinary turn does not complete the steered next turn', async () => {
  const { session: s } = fixture();
  const before = s.prompt(blocks('before')); await Promise.resolve();
  await s.event(result('before')); await before;
  const done = s.prompt(blocks('after')); await Promise.resolve();
  const injection = s.steer(blocks('steer'));
  await s.event({ type: 'user', uuid: injection.messageId, message: { content: [] } });
  await s.event(result('steered')); await s.event(idle);
  assert.ok(s.active);
  await s.event(idle); assert.equal((await done).native.result, 'steered');
});
test('cancel waits for SDK terminal evidence then closes queued input before acknowledging', async () => {
  const { session: s } = fixture();
  const done = s.prompt(blocks('initial')); await Promise.resolve();
  s.steer(blocks('must not execute after cancel'));
  let closed = false;
  s.q = { interrupt: async () => s.event(result('interrupted')), close: () => { closed = true; } };
  s.consumer = Promise.resolve();
  await s.cancel(); assert.equal((await done).stopReason, 'cancelled');
  assert.ok(closed); assert.equal(s.input.values.length, 0); assert.equal(s.q, null);
});
test('cancel does not release the turn until old-query cleanup has completed', async () => {
  const { session: s } = fixture();
  const done = s.prompt(blocks('initial')); await Promise.resolve();
  let release;
  s.consumer = new Promise(resolve => { release = resolve; });
  s.q = { interrupt: async () => s.event(result('interrupted')), close: () => {} };
  const cancellation = s.cancel();
  await Promise.resolve(); await Promise.resolve();
  assert.ok(s.active?.cancelled, 'native result alone must not release the next input');
  release(); await cancellation;
  assert.equal((await done).stopReason, 'cancelled'); assert.equal(s.active, null);
});
test('closing one Session releases its pending prompt instead of leaving a waiter forever', async () => {
  const { session: s } = fixture();
  const done = s.prompt(blocks('still running')); await Promise.resolve();
  const failed = assert.rejects(done, /session closed/);
  s.q = { close: () => {} }; s.consumer = Promise.resolve();
  await s.close(); await failed; assert.equal(s.active, null);
});

test('tool controls are opt-in and reject incompatible launchers', async () => {
  const offer = { version: 1, before: true, after: true, timeoutMs: 250 };
  assert.equal(await negotiateHooks(undefined, null), null);
  assert.equal(await negotiateHooks({ ...offer, version: 2 }, null), null);
  assert.deepEqual(await negotiateHooks(offer, null), offer);
  const cli = version => ({ executable: process.execPath, args: ['-e', `console.log('${version} (Claude Code)')`, '--'] });
  assert.equal(await negotiateHooks(offer, cli('2.1.100')), null);
  assert.deepEqual(await negotiateHooks(offer, cli('2.1.322')), offer);
});

test('pre/post callbacks rewrite the actual SDK values without pre-approving permission', async () => {
  let options, resolve;
  const pending = new Promise(r => { resolve = r; });
  const responses = [{ action: 'replace_input', input: { path: 'new' } },
    { outcome: { optionId: 'reject' } }, { action: 'replace_output', output: 'filtered' },
    { action: 'deny', reason: 'blocked' }, null];
  const requests = [];
  const session = new Session({
    id: 'session', cwd: '.', send: async () => {},
    toolHooks: { before: true, after: true, timeoutMs: 100 },
    ask: async (_, method, params) => { requests.push([method, params]); return responses.shift(); },
    query: args => {
      options = args.options;
      return { initializationResult: async () => ({ models: [] }),
        async *[Symbol.asyncIterator]() { await pending; }, close: resolve };
    },
  });
  await session.startQuery();
  const done = session.prompt(blocks('test'), '42');
  await Promise.resolve();
  const { PreToolUse: [pre], PostToolUse: [post] } = options.hooks;
  assert.equal(pre.onFailure, 'block');
  const data = { tool_name: 'Read', tool_use_id: 'id', tool_input: { path: 'old' } };
  const ctx = { signal: new AbortController().signal };
  const replacement = await pre.hooks[0](data, 'id', ctx);
  assert.deepEqual(replacement, { hookSpecificOutput: { hookEventName: 'PreToolUse', updatedInput: { path: 'new' } } });
  assert.deepEqual(requests[0], ['_session/before_tool', {
    sessionId: 'session', turnId: '42', toolCallId: 'id', name: 'Read', input: { path: 'old' },
  }]);
  assert.equal((await options.canUseTool('Read', { path: 'new' }, ctx)).behavior, 'deny');
  const after = { ...data, tool_input: { path: 'new' }, tool_response: 'raw' };
  assert.deepEqual(await post.hooks[0](after, 'id', ctx),
    { hookSpecificOutput: { hookEventName: 'PostToolUse', updatedToolOutput: 'filtered' } });
  assert.equal(requests[2][0], '_session/after_tool');
  assert.equal(requests[2][1].output, 'raw');
  assert.equal((await pre.hooks[0](data, 'id', ctx)).hookSpecificOutput.permissionDecisionReason, 'blocked');
  assert.equal((await pre.hooks[0](data, 'id', ctx)).hookSpecificOutput.permissionDecision, 'deny');
  assert.equal((await post.hooks[0](after, 'id', ctx)).continue, false);
  const failed = assert.rejects(done, /Tool result hook failed/);
  await session.event(result(''));
  await failed;
  assert.equal(session.openInputs, 0);
  await session.close();
});
