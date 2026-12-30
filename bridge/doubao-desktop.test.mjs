// Entirely offline. These tests never load the operating system's GUI driver.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {runInNewContext} from 'node:vm';
import {createDoubaoDesktop} from './doubao-desktop.mjs';

const root='/test';
const code=n=>e=>e.code===n;
function fixture() {
  const f={cmds:[],released:0,stdout:[],notifications:[],seq:0,lease:false,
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
      case 'stop':return {id:'one',pressed:true};
      case 'history':return f.frames.shift()??{reason:'incomplete'};
      default:throw Error('unexpected operation');
    }
  }
  const db=createDoubaoDesktop(driver,root,{fail,workspace:x=>x,textOnly:blocks=>blocks.map(x=>x.text).join(''),
    output:(id,text)=>f.stdout.push([id,text]),send:m=>f.notifications.push(m.params),
    invalid:()=>fail('workspace',-32602),busy:()=>fail('busy',-32009),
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
  assert.equal(info.agentCapabilities.loadSession,true);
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
test('cancel clears our own draft or stops exactly one native turn and confirms idle twice',async()=>{
  for(const step of ['prepare','submit']){
    const f=fixture();await f.init();await f.start();
    f.onCmd=async msg=>{if(msg.action===step)await f.call('cancel');};
    f.answers=[{id:'one',busy:true},{id:'one',busy:false},{id:'one',busy:false}];
    const end=await f.prompt();
    assert.equal(end.stopReason,'cancelled');
    assert.equal(f.cmds.includes('clear'),step==='prepare');
    assert.equal(f.cmds.includes('submit'),step==='submit');
    assert.deepEqual(f.stdout,[]);
    assert.equal(f.cmds.filter(x=>x==='stop').length,Number(step==='submit'));
    if(step==='submit'){
      assert.equal(end._meta.desktop.interrupted,true);
      assert.equal(f.answers.length,0);
      await f.call('close');
    }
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
  const group=(classes,...children)=>({AXRole:'AXGroup',AXDOMClassList:{js:classes.split(' ')},AXChildren:{js:children}});
  const row=(...children)=>group('v_list_row',...children);
  const user=s=>row(group('container-xyz',text(s)));
  const assistant=(s,...actions)=>row(group('grid grid-cols-layout',text(s)),...actions);
  const messages=group('list_items',row(group('v_list_top_indicator-a')),row(group('v_list_bottom_indicator-b')));
  const append=(...turns)=>messages.AXChildren.js.splice(-1,0,...turns);
  const controls=group('guidance-input-actions');
  const rows=[button('新工作任务 ⌘ N'),account,
    {AXRole:'AXLink',AXURL:base+'/abc',AXTitle:'Confidential'},
    {AXRole:'AXLink',AXURL:base+'/creation'},
    {AXRole:'AXLink',AXURL:'https://example.org/chat/foreign'},
    group('message-list-x',messages),controls,editor];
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
    windows,pressed,text,button,base,append,user,assistant,controls:controls.AXChildren.js,group};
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
  const {call,controls,editor,send,pressed,button,web,base,user,assistant,append}=simulatedWindow();
  assert.deepEqual(call('prepare'),{prior:0});
  editor.AXValue='human draft';
  assert.equal(call('clear').reason,'changed');
  assert.equal(call('submit').reason,'changed');
  assert.equal(editor.AXValue,'human draft');
  editor.AXValue='sample';
  controls.push(send,send);
  assert.equal(call('submit').reason,'changed');
  assert.equal(pressed.length,0);
  web.AXURL=base+'/abc';
  append(user('sample'),assistant('pending',button('授权')));
  assert.equal(call('reply',{prior:0}).reason,'approval');
  assert.equal(pressed.length,0);
});
test('AX matches only a new turn and waits for explicit completion controls',()=>{
  const {call,controls,editor,send,pressed,button,web,base,user,assistant,append}=simulatedWindow();
  append(user('sample'),assistant('old',button('朗读')));
  const {prior}=call('prepare');
  assert.equal(prior,1);
  controls.push(send);
  assert.deepEqual(call('submit'),{ok:true});
  assert.deepEqual(pressed,[[send,'AXPress']]);
  controls.pop();
  editor.AXValue='';
  web.AXURL=base+'/new';
  assert.deepEqual(call('reply',{prior}),{waiting:true});
  const answer=assistant('fresh');
  append(user('sample'),answer);
  assert.equal(call('reply',{prior}).answer,null);
  answer.AXChildren.js.push(button('朗读'));
  assert.deepEqual(call('reply',{prior}),{id:'new',answer:'fresh',busy:false,stopped:false});
  assert.equal(call('reply',{prior,target:'other'}).reason,'changed');
});

test('the native stop action requires the latest matching user turn and the input toolbar',()=>{
  const {call,web,base,group,controls,append,user,assistant,pressed}=simulatedWindow();
  web.AXURL=base+'/local_123';
  const trigger=group('break-btn-xyz');
  controls.push(trigger);
  append(user('sample'),assistant('in flight'));
  const args={prior:0,target:'abc'};
  assert.equal(call('stop',{prior:0}).waiting,true);
  web.AXURL=base+'/abc';
  assert.equal(call('stop',{...args,target:'other'}).reason,'changed');
  assert.equal(call('stop',{...args,text:'unrelated'}).waiting,true);
  controls.push(group('break-btn-copy'));
  assert.equal(call('stop',args).reason,'ambiguous');
  controls.pop();
  assert.equal(pressed.length,0);
  assert.deepEqual(call('stop',args),{id:'abc',pressed:true});
  assert.deepEqual(pressed,[[trigger,'AXPress']]);
  append(user('human'));
  assert.equal(call('stop',args).reason,'changed');
  assert.equal(pressed.length,1);
});
test('outside UI text and a pinned empty interruption slot never enter replay',()=>{
  const {call,web,base,append,user,assistant,group,rows,text}=simulatedWindow();
  web.AXURL=base+'/abc';
  rows.push(text('unrelated'));
  append(user('question'),assistant('reply'),user('stopped'),group('v_list_row'));
  const page=call('history',{target:'abc'});
  assert.deepEqual(page.items.map(x=>x.text),['question','reply','stopped']);
  assert.equal(call('history',{target:'different'}).reason,'changed');
});
test('a lost stop acknowledgement never retries the stop or reports success',async()=>{
  const f=fixture();await f.init();await f.start();
  f.onCmd=async msg=>{if(msg.action==='submit')await f.call('cancel');};
  f.fault='stop';
  await assert.rejects(f.prompt());
  assert.equal(f.cmds.filter(k=>k==='stop').length,1);
  await assert.rejects(f.prompt(),code(-32019));
});
function frame(...ids){
  return {top:true,bottom:true,items:ids.map(id=>({role:id[0]==='u'?'user':'assistant',text:id}))};
}
test('replay walks up, joins overlapping rows and a pinned tail, and restores the bottom',async()=>{
  const f=fixture();await f.init();f.id='doubao-work:a';
  const tail=frame('a3','u4'), middle=frame('a2','u3','a3','u4'),head=frame('u1','a1','u2','a2','u4');
  f.frames=[tail,tail,tail,middle,head,head,head,head,tail,tail];
  await f.call('load');
  assert.deepEqual(f.notifications.map(x=>x.update.content.text),['u1','a1','u2','a2','u3','a3','u4']);
  assert.ok(f.notifications.every(x=>x.sessionId===f.id));
  assert.equal(f.notifications[0].update.sessionUpdate,'user_message_chunk');
  assert.equal(f.notifications[1].update.sessionUpdate,'agent_message_chunk');
  await f.call('close');
});
test('replay never exposes a partial history on gaps, repeated overlaps or a changed tail',async()=>{
  const tail=frame('u2','a2'), head=frame('u1','a1','u2');
  for(const pages of [
    [frame('u1','a1')],
    [frame('u2','a2','u2')],
    [head,head,head,head,frame('u3'),frame('u3')],
  ]){
    const f=fixture();await f.init();f.id='doubao-work:a';
    f.frames=[tail,tail,tail,...pages];
    await assert.rejects(f.call('load'),code(-32020));
    assert.equal(f.notifications.length,0);
    assert.equal(f.lease,false);
  }
});
