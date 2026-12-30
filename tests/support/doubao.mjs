// Pure data fixture. Every fetch terminates here. No network or real credentials.
import assert from 'node:assert/strict';
const seen = new Set();
const session = { id: '900001', status: 'idle' };
const user = { role: 'user', id: 'u1', session_id: session.id };
const reply = { role: 'assistant', id: 'a1', reply_id: user.id, session_id: session.id,
  items: [{ seq: 2, type: 'text', text: 'answer' }, { seq: 1, type: 'text', text: 'fixture ' }] };
const respond = data => Response.json({ code: 0, data });
globalThis.fetch = async (url, opts) => {
  assert.equal(opts.redirect, 'error');
  assert.equal(opts.headers.Authorization, 'Bearer fixture-only');
  const parsed = new URL(url);
  assert.equal(parsed.origin, 'https://open.doubao.com');
  const body = opts.body ? JSON.parse(opts.body) : null;
  if (body) {
    assert(!seen.has(body.uuid));
    seen.add(body.uuid);
  }
  switch (parsed.pathname) {
    case '/open-apis/agent/v1/sessions':
      assert.deepEqual(Object.keys(body), ['uuid']);
      return respond(session);
    case '/open-apis/agent/v1/sessions/900001':
      return respond({ session });
    case '/open-apis/agent/v1/sessions/900001/events': {
      assert.equal(body.events.length, 1);
      const event = body.events[0];
      if (event.type === 'user.interrupt') {
        assert.equal(event.message_id, 'a1');
        reply.status = 'cancelled';
        return respond({});
      }
      assert.equal(event.type, 'user.message');
      assert.deepEqual(body.agent_config.model_config, { model: 'fixture', reasoning_effort: 'low' });
      assert.equal(event.contents[0].type, 'text');
      reply.status = event.contents[0].text === 'wait' ? 'in_progress' : 'completed';
      if (event.contents[0].text === 'invalid') return respond({ messages: [{ ...user, session_id: 'different' }] });
      return respond({ messages: [user] });
    }
    case '/open-apis/agent/v1/sessions/900001/messages':
      return respond({ messages: [{ ...reply, reply_id: 'foreign', items: [] }, reply] });
    case '/open-apis/agent/v1/sessions/900001/messages/a1':
      return respond({ message: reply });
    default: throw new Error('unexpected request');
  }
};
