// Local SDK integration peer. Use the actual ACP stream parser and session
// adapter, replacing only the transport library. No credentials or network.
import assert from 'node:assert/strict';
import {createWorkBuddy} from '../../bridge/workbuddy.mjs';
const {HOME:cwd,ACP_LOCAL_FIXTURE,ACP_WB_CWD,ACP_WB_CONFIG}=process.env;
assert.equal(ACP_LOCAL_FIXTURE,'1');
assert.equal(ACP_WB_CWD,cwd);
assert.equal(ACP_WB_CONFIG,cwd+'/.workbuddy');
globalThis.fetch=()=>{throw Error('offline only');};
globalThis.createWorkBuddy=createWorkBuddy;
globalThis.workBuddyLibrary=()=>({
  readWorkBuddyLocalDeviceId:()=> 'local',
  WbipcClient:{connect:async()=>({close(){},httpFetch:async(_,p)=>p==='/console/accounts'
    ?{accounts:[{uid:'offline'}]}:{devices:[{deviceId:'local',onlineFlag:1,remoteViewFlag:1}]}})},
  WorkBuddyChannel:{async connect(){
    const row={cwd,state:'idle',title:'offline-workbuddy-fixture',id:'fixture'};
    let sent=false,denied=false;
    return {target:{uid:'offline',isLocalMachine:true,targetDeviceId:'local'},close(){},
      async invoke(method,[id,option]){
        assert.ok(['fixture','copy'].includes(id));
        switch(method){
          case 'wb:conversations:get':return {info:{...row,id}};
          case 'wb:conversations:requests':
            if(sent)return {items:[{id:'mine',state:denied?'completed':'waiting_approval',assistantMessage:'offline ok'}]};
            if(option.beforeRequestId)return {items:[{id:'a',userMessage:'first'}]};
            return {items:[{id:'b',assistantMessage:'last'}],hasOlder:true};
          case 'wb:conversations:sendPrompt':assert.equal(option[0].text,'local');sent=true;return {id:'mine'};
          case 'wb:conversations:getPendingInfo':return {id:'permission',requestId:'mine',toolName:'mock'};
          case 'wb:conversations:rejectPending':denied=true;return {};
          case 'wb:conversations:rename':row.title=option;return {};
          case 'wb:conversations:fork':return {info:{...row,id:'copy'}};
          case 'wb:conversations:delete':return {};
          default:throw Error('unexpected method');
        }
      }};
  }}
});
await import('../../bridge/desktop.mjs');
