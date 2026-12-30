import assert from 'node:assert/strict';
const base = 'https://www.workbuddy.cn/openapi/v2/localassistant';
let sent = 0;
let last;
const ok = data => Response.json({code:0, data});
globalThis.fetch = async (url, req) => {
  assert.equal(req.headers.Authorization,'Bearer local-fixture');
  assert.equal(req.redirect,'error');
  if (url === base && req.method === 'GET') return ok({online:true});
  if (url === base + '/message' && req.method === 'POST') {
    last = JSON.parse(req.body);
    assert.equal(last.msg_type,'text');
    return ok({message_id:'u/' + ++sent});
  }
  assert.equal(req.method, 'GET');
  assert.equal(url, base + '/message?message_id=u%2F' + sent);
  const reply = {message_id:'a'+sent,role:'assistant',msg_type:'text',content:['fixture answer']};
  return ok({messages:last.content==='mixed' ? [{role:'user'},reply] : [reply]});
};
