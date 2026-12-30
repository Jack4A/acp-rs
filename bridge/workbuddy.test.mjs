// Local fakes only. No desktop, network access or model usage.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createWorkBuddy } from './workbuddy.mjs';
import {realpathSync} from 'node:fs';
const cwd = realpathSync(process.cwd());
const row = {id:'s',state:'idle',cwd};
const turn = {sessionId:'s',prompt:[{type:'text',text:'fixture'}]};
const code = n => e => e.diagnostic && e.code === n;
function fixture() {
  const f={accounts:[{uid:'account'}], local:'self', online:1, flag:1, connects:0, closed:0,
    target:{uid:'account',isLocalMachine:true,targetDeviceId:'self'}, calls:[], output:[],frames:[],
    reply:{
      list:{items:[row]}, get:{info:row}, create:{id:'s'}, sendPrompt:{request:{id:'mine'}},
      requests:{items:[
        {id:'other',state:'completed',assistantMessage:'foreign'},
        {id:'mine',state:'completed',conversationId:'s',assistantMessage:{content:[
          {type:'reasoning',text:'private'}, {type:'output_text',text:'ok'}]}}
      ]}
    }
  };
  const WbipcClient={async connect(options) {
    assert.equal(options.clientId,'acp-rs');
    return {close(){}, async httpFetch(method,path){
      assert.equal(method,'GET');
      if (path==='/console/accounts') return {accounts:f.accounts};
      assert.equal(path,'/console/as/conversation-sync/devices/online');
      if(f.timeout) throw Object.assign(new Error('slow sync'),{code:'E_TIMEOUT'});
      return {devices:[{deviceId:'self',onlineFlag:f.online,remoteViewFlag:f.flag},
                       {deviceId:'foreign',onlineFlag:1,remoteViewFlag:1}]};
    }};
  }};
  const WorkBuddyChannel={async connect(opts) {
    f.connects++;
    assert.equal(opts.autoStart,false);
    assert.equal(opts.targetDeviceId,'self');
    const ipc=await opts.connectWbipc();
    await ipc.httpFetch('GET','/console/accounts');
    const {devices}=await ipc.httpFetch('GET','/console/as/conversation-sync/devices/online');
    assert.deepEqual(devices.map(d=>d.deviceId),['self']);
    await assert.rejects(ipc.httpFetch('POST','/unexpected'),code(-32000));
    return {target:f.target,async close(){f.closed++;},async invoke(method,args,{readonly}){
      if(method==='wb:artifacts:list'){
        assert.ok(readonly);assert.deepEqual(args,[{conversationId:'s'}]);
        return {items:[{id:'doc',conversationId:'s'},{id:'away',conversationId:'foreign'}]};
      }
      if(method==='wb:artifacts:get'){
        assert.ok(readonly);assert.deepEqual(args,[{artifactId:'doc'}]);
        return {content:f.docBody};
      }
      if(method==='wb:models:list'){
        assert.ok(readonly);
        return {models:[{id:'m',name:'demo',private:'ignored'},{id:'x',disabled:true}]};
      }
      const action=method.split(':').at(-1);
      assert.equal(method,'wb:conversations:'+action);
      f.calls.push({action,args,readonly});
      const value=f.reply[action];
      if (value instanceof Error) throw value;
      return typeof value==='function'?value(...args):value;
    }};
  }};
  const {request,close,reply}=createWorkBuddy({WbipcClient,WorkBuddyChannel,readWorkBuddyLocalDeviceId:()=>f.local},
    '/fixture',cwd,(...args)=>f.output.push(args),msg=>{
      f.frames.push(msg);
      if(msg.id && f.respond) queueMicrotask(()=>reply({id:msg.id,result:f.respond(msg)}));
    });
  return Object.assign(f,{request,close,cmd:(action,extra)=>request('_session/workbuddy',{sessionId:'s',command:{action,...extra}}),open:()=>request('session/new',{cwd}),list:()=>request('session/list',{cwd}),
    init:()=>request('initialize',{}),prompt:()=>request('session/prompt',turn)});
}
test('login is independent of sync permission and device availability',async()=>{
  for (const [field,value,sync] of [['flag',0,'disabled'],['online',0,'deviceOffline'],['local',null,'deviceUnavailable']]) {
    const f=fixture(); f[field]=value;
    assert.deepEqual((await f.init())._meta.desktop,{signedIn:true,sync});
    await assert.rejects(f.list(),code(-32010));
    assert.equal(f.connects,0);
  }
});
test('one open SDK connection honors disabled, enabled and revoked sync in order',async()=>{
  const f=fixture();
  f.flag=0;
  assert.deepEqual((await f.init())._meta.desktop,{signedIn:true,sync:'disabled'});
  await assert.rejects(f.list(),code(-32010));
  assert.equal(f.connects,0);
  f.flag=1;
  assert.deepEqual((await f.list()).sessions,[{sessionId:'s',cwd}]);
  f.flag=0;
  await assert.rejects(f.list(),code(-32010));
  assert.equal(f.connects,1);
  assert.deepEqual(f.calls.map(c=>[c.action,c.readonly]),[['list',true]]);
  await f.close();
  assert.equal(f.closed,1);
});
test('requires single user, refuses account changes and remote target',async()=>{
  const f=fixture();
  f.accounts=[]; await assert.rejects(f.init(),code(-32000));
  f.accounts=[{uid:'a'},{uid:'b'}]; await assert.rejects(f.init(),code(-32602));
  f.accounts.pop(); await f.init();
  f.accounts=[{uid:'b'}]; await assert.rejects(f.list(),code(-32000));
  const g=fixture(); g.target.isLocalMachine=false;
  await assert.rejects(g.list(),code(-32000));
  assert.equal(g.closed,1);
  assert.equal(g.calls.length,0);
});
test('sync timeout preserves verified login and never creates a channel',async()=>{
  const f=fixture(); f.timeout=true;
  assert.deepEqual((await f.init())._meta.desktop,{signedIn:true,sync:'unavailable'});
  await assert.rejects(f.list(),code(-32011));
  assert.equal(f.connects,0);
});
test('list only returns ordinary workspace rows, paginates, rechecks consent',async()=>{
  const f=fixture();
  f.reply.list={list:[row,{...row,cwd:'/'},{...row,kind:'assistant'},{...row,isBackgroundAutomation:true},
    {...row,transport:'cloud'},{...row,lifecycle:'archived'},...Array(44).fill(null)],total:51};
  assert.deepEqual(await f.list(),{sessions:[{sessionId:'s',cwd}],nextCursor:'2'});
  assert.deepEqual(f.calls,[{action:'list',args:[{page:1,size:50}],readonly:true}]);
  await assert.rejects(f.request('session/list',{cursor:'0'}),code(-32602));
  f.flag=0;
  await assert.rejects(f.list(),code(-32010));
  assert.equal(f.calls.length,1);
  await f.close();
  assert.equal(f.closed,1);
});
test('cannot attach another workspace, background task, or busy session',async()=>{
  const f=fixture();
  for(const [extra,n] of [[{cwd:'/'},-32602],[{projectId:'p'},-32602],[{state:'waiting_approval'},-32009]]) {
    f.reply.get={...row,...extra};
    await assert.rejects(f.request('session/resume',{cwd,sessionId:'s'}),code(n));
  }
  assert.ok(f.calls.every(c=>c.readonly));
});
test('create, prompt and resume correlate only the requested reply and emit text only',async()=>{
  const f=fixture();
  assert.deepEqual(await f.open(),{sessionId:'s'});
  assert.deepEqual(await f.prompt(),{stopReason:'end_turn'});
  assert.deepEqual(f.output,[['s','ok']]);
  assert.deepEqual(f.calls.filter(x=>!x.readonly).map(c=>c.action),['create','sendPrompt']);
  assert.ok(f.calls.find(c=>c.action==='sendPrompt').args[2].clientRequestId);
  await f.request('session/close',{sessionId:'s'});
  await f.request('session/resume',{cwd,sessionId:'s'});
  assert.equal(f.connects,1);
});
test('ambiguous writes are never retried, transport errors are redacted',async()=>{
  const f=fixture(); await f.open();
  f.reply.sendPrompt=new Error('sensitive');
  await assert.rejects(f.prompt(),e=>code(-32603)(e)&&!e.message.includes('sensitive'));
  await assert.rejects(f.prompt(),code(-32009));
  assert.equal(f.calls.filter(c=>c.action==='sendPrompt').length,1);
});
test('cancel only the confirmed turn, never a whole session or a second time',async()=>{
  for(const failure of [false,true]){
    const f=fixture();await f.open();
    f.reply.sendPrompt=async()=>{
      await f.request('session/cancel',{sessionId:'s'});
      await f.request('session/cancel',{sessionId:'s'});
      return {requestId:'mine'};
    };
    if(failure){
      f.reply.cancelByUser=new Error('failed');
      await assert.rejects(f.prompt(),code(-32603));
      await assert.rejects(f.prompt(),code(-32009));
    } else assert.deepEqual(await f.prompt(),{stopReason:'cancelled'});
    assert.deepEqual(f.calls.filter(c=>!c.readonly).map(c=>c.action),['create','sendPrompt','cancelByUser']);
    assert.deepEqual(f.calls.at(-1).args,['s','mine']);
    assert.deepEqual(f.output,[]);
  }
});
test('paged load replays oldest first once, with tools but without reasoning', async()=>{
  const f=fixture();
  const older={id:'a',requestSeq:1,userMessage:'first',assistantMessage:[{type:'tool_use',id:'t',name:'read'}]};
  const b={id:'b',requestSeq:2,userMessage:'second'};
  const c={id:'c',requestSeq:3,assistantMessage:[{type:'reasoning',text:'private'},{type:'text',text:'last'}]};
  f.reply.requests=(_,opts)=>opts.beforeRequestId?{items:[b,older]}:{hasOlder:true,items:[c,b]};
  await f.request('session/load',{cwd,sessionId:'s'});
  assert.deepEqual(f.frames.map(x=>x.params.update.content?.text??x.params.update.title),['first','read','second','last']);
  assert.equal((await f.cmd('history')).nextCursor,'b');
  f.reply.requests={hasOlder:true,items:[c]};
  await assert.rejects(f.cmd('history',{beforeRequestId:'c'}),code(-32603));
  f.reply.requests={items:[{...c,conversationId:'foreign'}]};
  await assert.rejects(f.cmd('history'),code(-32602));
  await f.request('session/close',{sessionId:'s'});
  await f.request('session/resume',{cwd,sessionId:'s'});
  assert.equal(f.frames.length,4);
});
test('management requires local workspace, idle session and a live handle', async()=>{
  const f=fixture();await f.open();
  await assert.rejects(f.cmd('rename',{title:' '}),code(-32602));
  await f.cmd('rename',{title:' new '});
  assert.deepEqual(f.calls.at(-1).args,['s','new']);
  f.reply.get=id=>({...row,id});
  f.reply.fork={info:{id:'child'}};
  assert.deepEqual(await f.cmd('fork'),{sessionId:'child'});
  for(const action of ['markRead','pin','unpin','archive'])await f.cmd(action);
  f.reply.get={...row,lifecycle:'archived'};
  await f.cmd('unarchive');
  f.reply.get={...row,state:'running'};
  await assert.rejects(f.cmd('delete'),code(-32009));
  f.reply.get=row;
  await f.cmd('delete');
  await assert.rejects(f.prompt(),code(-32009));
  assert.equal(f.calls.at(-1).action,'delete');
});
for(const mode of ['allow','reject','form','changed','plugin']){
  test('pending handling '+mode,async()=>{
    const f=fixture();await f.open();
    const p={id:'ask',requestId:'mine',toolName:'tool'};
    if(mode==='form')p.questions=[{id:'field',question:'Which?',allowCustom:false,options:['one','two']}];
    if(mode==='plugin')p.inputType='plugin_recommendation';
    f.reply.getPendingInfo=p;
    let count=0;
    f.reply.requests=()=>({items:[{id:'mine',state:count++?'completed':'waiting_approval',assistantMessage:'ok'}]});
    f.respond=msg=>{
      if(mode==='changed')f.reply.getPendingInfo={...p,id:'other'};
      return msg.method==='elicitation/create'?{action:'accept',content:{field:'one'}}:
        {outcome:{outcome:'selected',optionId:mode}};
    };
    if(['changed','plugin'].includes(mode)){
      await assert.rejects(f.prompt(),code(-32603));
      assert.ok(!f.calls.some(c=>/Pending$/.test(c.action)));
      return;
    }
    await f.prompt();
    const writes=f.calls.filter(c=>/Pending$/.test(c.action));
    assert.equal(writes.length,1);
    assert.equal(writes[0].action,mode==='reject'?'rejectPending':'resolvePending');
    assert.deepEqual(writes[0].args.slice(0,2),['s','ask']);
    if(mode==='form')assert.deepEqual(writes[0].args[2],{optionId:'allow',answers:{field:'one'}});
  });
}
test('queue controls are scoped to SDK submissions and steering requires an active turn',async()=>{
  const f=fixture();await f.open();
  const steer=()=>f.request('_session/steering',turn);
  assert.deepEqual(await steer(),{outcome:'promptRequired'});
  let started;
  const ready=new Promise(r=>{started=r;});
  let i=0;
  f.reply.sendPrompt=(_,__,opts)=>{
    if(!opts.queueDelivery) {setImmediate(started);return {id:'mine'};}
    return {id:'q'+ ++i,queued:opts.queueDelivery==='queue'};
  };
  f.reply.queueItems={items:[{id:'foreign'},{id:'q1'},{id:'q2'}]};
  const prompt=f.prompt();await ready;
  await assert.rejects(f.cmd('cancelQueued',{queueId:'foreign'}),code(-32602));
  for(const action of ['cancelQueued','promoteQueued']){
    const q=await f.cmd('enqueue',{text:'test'});
    await f.cmd(action,q);
    await assert.rejects(f.cmd(action,q),code(-32602));
  }
  assert.equal((await steer()).outcome,'injected');
  assert.deepEqual(f.calls.filter(c=>c.action==='sendPrompt').map(c=>c.args[2].queueDelivery),
    [undefined,'queue','queue','steer']);
  assert.equal((await prompt).stopReason,'end_turn');
});
test('settings are allowlisted, model must be available, and visibility is limited',async()=>{
  const f=fixture();await f.open();
  f.reply.get={info:row,configManager:{model:'m',private:'ignore',expert:{id:'e'}}};
  assert.deepEqual(await f.cmd('status'),{state:'idle',model:'m',expertId:'e'});
  assert.deepEqual((await f.cmd('catalog',{section:'models'})).items[0],{id:'m',label:'demo',disabled:false});
  await assert.rejects(f.cmd('catalog',{section:'unknown'}),code(-32602));
  await assert.rejects(f.cmd('select',{setting:'permission',value:'fullAccess'}),code(-32602));
  await assert.rejects(f.cmd('select',{setting:'model',value:'x'}),code(-32602));
  await f.cmd('select',{setting:'model',value:'m'});
  await f.cmd('select',{setting:'thoughtLevel',value:'medium'});
  await f.cmd('select',{setting:'mode',value:'plan'});
  assert.deepEqual(f.calls.filter(c=>!c.readonly).map(c=>c.action),
    ['create','configSetModel','configSetThoughtLevel','configSetMode']);
});
test('previews accept only scoped, bounded text documents',async()=>{
  const f=fixture();await f.open();
  f.docBody='hi';
  assert.deepEqual(await f.cmd('document',{section:'files',id:'doc'}),{content:'hi'});
  await assert.rejects(f.cmd('document',{section:'files',id:'away'}),code(-32602));
  f.docBody='x'.repeat(524289);
  await assert.rejects(f.cmd('document',{section:'files',id:'doc'}),code(-32603));
});
test('cumulative snapshots emit text deltas and correlated tool updates once',async()=>{
  const f=fixture();await f.open();
  let i=0;
  f.reply.requests=()=>{
    const state=i++===0?'running':'completed';
    return {items:[{id:'mine',state,assistantMessage:[
      {type:'text',text:state==='running'?'on':'one'},
      {type:'tool_call',toolCallId:'abc',name:'test',state}
    ]}]};
  };
  await f.prompt();
  assert.deepEqual(f.output,[['s','on'],['s','e']]);
  assert.deepEqual(f.frames.map(x=>x.params.update.sessionUpdate),['tool_call','tool_call_update']);
});
