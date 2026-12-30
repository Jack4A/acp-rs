// Entirely offline. These tests never load the operating system's GUI driver.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {runInNewContext} from 'node:vm';
import {createDoubaoDesktop} from './doubao-desktop.mjs';

const root='/test';
const code=n=>e=>e.code===n;
function fixture() {
  const f={cmds:[],released:0,stdout:[],seq:0,lease:false,
    state:{pid:123,stamp:'synthetic',ready:true,blank:true,signedIn:true,busy:false,draft:false,current:null},
    listed:['a','b','a','../other',''],answers:[{waiting:true},{id:'one',answer:'a'},{id:'one',answer:'done'},{id:'one',answer:'done'}]};
  const fail=(message,code=-32603)=>Object.assign(new Error(message),{code});
  async function driver(msg) {
    f.cmds.push(msg.action);
    if(f.onCmd)await f.onCmd(msg);
    if(f.fault===msg.action)throw Error('private');
    if(msg.action==='status')return {...f.state};
    if(msg.stamp!==f.state.stamp)return {reason:'login'};
    switch(msg.action){
      case 'list':return {ids:f.listed,current:f.state.current};
      case 'open':f.state.current=msg.target;return {ok:true};
      case 'prepare':f.text=msg.text;return {prior:0};
      case 'submit':assert.equal(f.text,msg.text);return {ok:true};
      case 'clear':f.text=undefined;return {ok:true};
      case 'reply':return f.answers.shift()??{reason:'changed'};
      default:throw Error('unexpected operation');
    }
  }
  const db=createDoubaoDesktop(driver,root,{fail,workspace:x=>x,textOnly:blocks=>blocks.map(x=>x.text).join(''),
    output:(id,text)=>f.stdout.push([id,text]),invalid:()=>fail('workspace',-32602),busy:()=>fail('busy',-32009),
    unsupported:()=>fail('unsupported',-32601),randomUUID:()=>String(++f.seq),delay:async()=>{}},(_,busy)=>{
    if(f.lease)throw busy();
    f.lease=true;
    return ()=>{f.released++;f.lease=false;};
  });
  f.init=()=>db.request('initialize',{});
  f.call=(method,p={})=>db.request('session/'+method,{cwd:root,sessionId:f.id,...p});
  f.start=async()=>{f.id=(await f.call('new')).sessionId;};
  f.prompt=()=>f.call('prompt',{prompt:[{type:'text',text:'sample'}]});
  return f;
}
test('read-only attach, metadata minimization, list, empty handle and close',async()=>{
  const f=fixture();
  const info=await f.init();
  assert.equal(info._meta.desktop.signedIn,true);
  assert.equal(info.agentCapabilities.loadSession,false);
  assert.ok(!JSON.stringify(info).includes('synthetic'));
  const ids=(await f.call('list')).sessions.map(x=>x.sessionId);
  assert.deepEqual(ids,['doubao-work:a','doubao-work:b']);
  await f.start();
  await assert.rejects(f.start(),code(-32009));
  await f.call('close');
  assert.deepEqual(f.cmds,['status','status','list','status']);
});
test('refuses wrong workspace, MCP, unknown history or unlisted IDs',async()=>{
  const f=fixture();await f.init();
  await assert.rejects(f.call('list',{cwd:'/foreign'}),code(-32602));
  await assert.rejects(f.call('new',{mcpServers:[{}]}),code(-32601));
  await assert.rejects(f.call('resume',{sessionId:'doubao-work:other'}),code(-32602));
  assert.ok(!f.cmds.includes('open'));
});
test('visible sessions can be selected and closed without history replay',async()=>{
  const f=fixture();await f.init();
  f.id='doubao-work:b';await f.call('resume');
  assert.equal(f.state.current,'b');
  await f.call('close');
  await f.start();
  assert.equal(f.state.current,null);
  assert.deepEqual(f.cmds.filter(k=>k==='open'),['open','open']);
});
test('does not send with no verified login, a draft, active task, or dialog',async()=>{
  for(const [key,value,n] of [['signedIn',false,-32000],['signedIn',null,-32000],['draft',true,-32009],
    ['busy',true,-32009],['dialogs',true,-32016],['ready',false,-32016]]){
    const f=fixture();f.state[key]=value;await f.init();
    await assert.rejects(f.start(),code(n));
    assert.ok(f.cmds.every(k=>k==='status'));
  }
});
test('unknown status, changed account or changed window is never trusted',async()=>{
  for(const [key,value,n] of [['stamp','foreign',-32000],['pid',456,-32000],['current','b',-32602]]){
    const f=fixture();await f.init();await f.start();f.state[key]=value;
    await assert.rejects(f.prompt(),code(n));
    assert.equal(f.released,1);assert.ok(!f.cmds.includes('prepare'));
  }
});
test('one submission, match the same turn, wait for a stable answer',async()=>{
  const f=fixture();await f.init();await f.start();
  assert.equal((await f.prompt()).stopReason,'end_turn');
  assert.deepEqual(f.stdout,[[f.id,'done']]);assert.equal(f.released,1);
  assert.equal(f.cmds.filter(k=>k==='submit').length,1);
});
test('conflicting ownership never writes to the input',async()=>{
  const f=fixture();await f.init();await f.start();f.lease=true;
  await assert.rejects(f.prompt(),code(-32009));
  assert.ok(!f.cmds.includes('prepare'));
});
test('uncertain send is not replayed, and driver exceptions are redacted',async()=>{
  const f=fixture();await f.init();await f.start();f.fault='submit';
  await assert.rejects(f.prompt(),e=>!e.message.includes('private'));
  await assert.rejects(f.prompt(),code(-32019));
  assert.equal(f.cmds.filter(k=>k==='submit').length,1);assert.ok(!f.cmds.includes('clear'));
});
test('cancellation before submit cleans only the exact draft, after submit only detaches',async()=>{
  for(const step of ['prepare','submit']){
    const f=fixture();await f.init();await f.start();
    f.onCmd=async msg=>{if(msg.action===step)await f.call('cancel');};
    assert.equal((await f.prompt()).stopReason,'cancelled');
    assert.equal(f.cmds.includes('clear'),step==='prepare');
    assert.equal(f.cmds.includes('submit'),step==='submit');
    assert.deepEqual(f.stdout,[]);
    if(step==='submit')await assert.rejects(f.prompt(),code(-32019));
  }
});
test('mixed replies, user approval, and account changes stop without output',async()=>{
  for(const row of [{id:'other',answer:'private'},{reason:'approval'},{reason:'login'}]){
    const f=fixture();await f.init();await f.start();
    f.answers=[{id:'mine',answer:'held'},row];
    await assert.rejects(f.prompt());
    assert.deepEqual(f.stdout,[]);assert.equal(f.released,1);
    await assert.rejects(f.prompt(),code(-32019));
  }
});
test('unavailable desktop is distinct from login or Accessibility permission',async()=>{
  for(const [reason,n] of [['notRunning',-32014],['accessibilityRequired',-32015],['windowUnavailable',-32016],['ambiguous',-32009]]){
    const f=fixture();f.state.reason=reason;await assert.rejects(f.init(),code(n));
  }
});

// Exercise the exact JXA selectors against synthetic Accessibility nodes.
// The test process never opens a window or calls the macOS system APIs.
const helper=readFileSync(new URL('./doubao-mac.js',import.meta.url),'utf8');
function simulatedWindow(){
  const base='chrome://doubaowork-chat/chat';
  const button=name=>({AXRole:'AXButton',AXTitle:name});
  const text=value=>({AXRole:'AXStaticText',AXValue:value});
  const account={AXRole:'AXPopUpButton',AXTitle:'Synthetic Free'};
  const editor={AXRole:'AXTextArea',AXValue:''};
  const send=button('发送');
  const rows=[button('新工作任务 ⌘ N'),account,
    {AXRole:'AXLink',AXURL:base+'/abc',AXTitle:'Confidential'},
    {AXRole:'AXLink',AXURL:'https://example.org/chat/foreign'},editor];
  const web={AXRole:'AXWebArea',AXURL:base,AXChildren:{js:rows}};
  const windows=[{AXRole:'AXWindow',AXChildren:{js:[web]}}];
  const pressed=[];
  function run(action,params={}){
    const data={action,nonce:'test',bundle:'/app',target:null,text:'sample',...params};
    const dollar=Object.assign(x=>x.startsWith('test|')?{hash:x.length}:x,{
      NSFileHandle:{fileHandleWithStandardInput:{readDataToEndOfFile:JSON.stringify(data)}},
      NSString:{alloc:{initWithDataEncoding:x=>x}},
      AXIsProcessTrusted:()=>true,
      NSRunningApplication:{runningApplicationsWithBundleIdentifier:()=>({
        js:[{bundleURL:{path:'/app'},processIdentifier:123}]})},
      AXUIElementCreateApplication:()=>({AXWindows:{js:windows}}),
      AXUIElementCopyAttributeValue:(e,k,v)=>{if(!(k in e))return -1;v[0]=e[k];return 0;},
      AXUIElementSetAttributeValue:(e,k,v)=>{e[k]=v;return 0;},
      AXUIElementPerformAction:(e,k)=>{pressed.push([e,k]);return 0;},
    });
    return JSON.parse(runInNewContext(helper+'\ndoubaoMac()',{
      $:dollar,Ref:()=>({}),ObjC:{import(){},unwrap:x=>x,castRefToObject:x=>x},
    }));
  }
  const {stamp}=run('status');
  return {call:(action,args)=>run(action,{stamp,...args}),web,rows,editor,account,send,
    windows,pressed,text,button,base};
}
test('AX limits discovery to one Work chat window, omits titles, detects account changes',()=>{
  const {call,web,windows,account,base}=simulatedWindow();
  assert.deepEqual(call('list'),{ids:['abc'],current:null});
  assert.equal(JSON.stringify(call('status')).includes('Synthetic'),false);
  account.AXTitle='A different name Free';
  assert.equal(call('list').reason,'login');
  web.AXURL='https://example.org/chat';
  assert.equal(call('status').reason,'windowUnavailable');
  web.AXURL=base;
  windows.push(windows[0]);
  assert.equal(call('status').reason,'ambiguous');
});
test('AX refuses edits after user changes, duplicate send controls, and approval prompts',()=>{
  const {call,rows,editor,send,pressed,button,web,base,text}=simulatedWindow();
  assert.deepEqual(call('prepare'),{prior:0});
  editor.AXValue='human draft';
  assert.equal(call('clear').reason,'changed');
  assert.equal(call('submit').reason,'changed');
  assert.equal(editor.AXValue,'human draft');
  editor.AXValue='sample';
  rows.push(send,send);
  assert.equal(call('submit').reason,'notReady');
  assert.equal(pressed.length,0);
  web.AXURL=base+'/abc';
  rows.splice(rows.indexOf(editor),0,text('sample'),button('授权'));
  assert.equal(call('reply',{prior:0}).reason,'approval');
  assert.equal(pressed.length,0);
});
test('AX matches only a new turn and waits for explicit completion controls',()=>{
  const {call,rows,editor,send,pressed,button,web,base,text}=simulatedWindow();
  rows.splice(rows.indexOf(editor),0,text('sample'),text('old'),button('复制'));
  const {prior}=call('prepare');
  assert.equal(prior,1);
  rows.push(send);
  assert.deepEqual(call('submit'),{ok:true});
  assert.deepEqual(pressed,[[send,'AXPress']]);
  rows.pop();
  editor.AXValue='';
  web.AXURL=base+'/new';
  assert.deepEqual(call('reply',{prior}),{waiting:true});
  rows.splice(rows.indexOf(editor),0,text('sample'),text('fresh'));
  assert.equal(call('reply',{prior}).answer,null);
  rows.splice(rows.indexOf(editor),0,button('复制回答'));
  assert.deepEqual(call('reply',{prior}),{id:'new',answer:'fresh'});
  assert.equal(call('reply',{prior,target:'other'}).reason,'changed');
});
