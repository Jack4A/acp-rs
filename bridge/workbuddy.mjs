// ACP mapping for WorkBuddy. The vendored client owns the desktop consent
// handshake and encrypted transport. No account, device or channel secrets in ACP.
import { randomUUID as requestId } from 'node:crypto';
import { realpathSync as canonical } from 'node:fs';
import { isAbsolute as absolute } from 'node:path';

const wbError = (message, code = -32603) => Object.assign(new Error(message), {code, diagnostic:true});
const wbDenied = () => wbError('WorkBuddy Desktop login or consent required', -32000);
const wbInvalid = () => wbError('WorkBuddy session or workspace mismatch', -32602);
const wbBusy = () => wbError('WorkBuddy session is busy or awaiting approval', -32009);
const wbRows = raw => {
  for (const rows of [raw,raw?.items,raw?.list]) if (Array.isArray(rows)) return rows;
  throw wbError('Unsupported WorkBuddy list response');
};
function wbText(value) {
  for (let depth=0; depth<4 && value?.content !== undefined; ++depth) value=value.content;
  return (Array.isArray(value) ? value : [value]).flatMap(p=>{
    if (typeof p==='string') return p ? [p] : [];
    return ['text','input_text','output_text'].includes(p?.type) && typeof p.text==='string' && p.text ? [p.text] : [];
  });
}
const validId=x=>typeof x==='string' && x.length>0;
const wbIdle=new Set(['idle','ready','completed','finished','done','success','stopped','interrupted','failed','cancelled','canceled','error']);
const wbRequestId=r=>r?.request?.id??r?.requestId??r?.id;
function wbQuestion(p){
  const questions=p.questions??p.metadata?.questions;
  if(!Array.isArray(questions)||!questions.length)return;
  const properties=Object.create(null),required=[];
  for(const [i,q] of questions.entries()){
    const key=q.id||q.header||'q_'+i;
    if(!validId(key) || Object.hasOwn(properties,key) || ['__proto__','constructor','prototype'].includes(key)) throw wbInvalid();
    const values=(q.options??[]).map(o=>typeof o==='string'?o:o.value??o.label).filter(validId);
    const scalar={type:'string'};
    if(values.length && (q.allowCustom===false || q.multiSelect || q.multi_select))scalar.enum=values;
    const field=q.multiSelect||q.multi_select?{type:'array',items:scalar}:scalar;
    field.title=q.question||q.title||q.label||key;
    if(values.length)field.description=values.join(', ');
    properties[key]=field;
    if(q.required!==false)required.push(key);
  }
  return {type:'object',properties,required};
}
function wbAnswers(schema,answers) {
  if(!answers||typeof answers!=='object'||Array.isArray(answers))return false;
  const valid=(v,s)=>typeof v==='string' && (!s.enum||s.enum.includes(v));
  return schema.required.every(k=>Object.hasOwn(answers,k)) && Object.entries(answers).every(([k,v])=>{
    const f=schema.properties[k];
    return f && (f.type==='array'?Array.isArray(v)&&v.every(x=>valid(x,f.items)):valid(v,f));
  });
}
function wbRecord(r) {
  const updates=[];
  function collect(value,role) {
    for(let depth=0;depth<4 && value?.content!==undefined;++depth)value=value.content;
    for(const block of Array.isArray(value)?value:[value]){
      if(!block)continue;
      const kind=block.type;
      if(typeof block==='string'||['text','input_text','output_text'].includes(kind)){
        const text=typeof block==='string'?block:block.text;
        if(validId(text))updates.push({sessionUpdate:role+'_message_chunk',content:{type:'text',text}});
      } else if(role==='agent' && ['tool','tool_call','tool_call_update','tool_use','tool_result','function_call'].includes(kind)){
        const state=block.status??block.state;
        const status=['failed','error'].includes(state)?'failed':wbIdle.has(state??r.state)?'completed':'in_progress';
        updates.push({sessionUpdate:'tool_call',toolCallId:String(block.toolCallId??block.callId??block.id??r.id+'-'+updates.length),
          title:String(block.toolName??block.name??block.function?.name??'Tool'),status,rawInput:block.input??block.rawInput,rawOutput:block.output??block.rawOutput});
      }
    }
  }
  collect(r.userMessage,'user');collect(r.assistantMessage,'agent');
  return {id:r.id,state:r.state,updates};
}
function wbWorkspace(row,archived=false) {
  if (!row || typeof row.id !== 'string' || !row.id || (row.lifecycle === 'archived')!==archived ||
      row.transport === 'cloud' || row.kind === 'assistant' || row.space?.type === 'assistant' ||
      row.projectId || row.isBackgroundAutomation) return;
  for (const dir of [row.space?.cwd,row.space?.path,row.cwd,row.space?.name]) {
    if (typeof dir !== 'string' || !absolute(dir)) continue;
    try { return canonical(dir); } catch { return; }
  }
}

export function createWorkBuddy({WbipcClient, WorkBuddyChannel, readWorkBuddyLocalDeviceId}, configDir, root, output, sendFrame=()=>{throw wbError('ACP client unavailable');}) {
  const pending=new Map();
  const sessions = new Map();
  let identity, device, channel, connecting, closed = false;
  const uncertain = new Set();
  const open = signal => WbipcClient.connect({
    configDir, clientId:'acp-rs',clientVersion:'0.1.0',clientKind:'tool',signal,handshakeTimeoutMs:5000,
  });
  async function inspect() {
    let ipc;
    try {
      const signal=AbortSignal.timeout(20000);
      ipc = await open(signal);
      const get = path => ipc.httpFetch('GET', path, undefined, {timeoutMs:9000,signal});
      const { accounts } = await get('/console/accounts');
      if (!accounts?.length || !accounts[0]?.uid) throw wbDenied();
      if (accounts.length !== 1) throw wbError('Select one WorkBuddy desktop account', -32602);
      const uid = accounts[0].uid;
      const local = await readWorkBuddyLocalDeviceId(configDir);
      if (identity && (identity !== uid || device !== local)) throw wbDenied();
      identity = uid;
      device = local;
      if (!device) return 'deviceUnavailable';
      // A slow synchronization service is not evidence of a logout.
      let devices;
      try {
        ({devices}=await get('/console/as/conversation-sync/devices/online'));
      } catch(e) {
        if (e?.code==='E_TIMEOUT' || signal.aborted) return 'unavailable';
        throw e;
      }
      const current = devices?.find(item => item.deviceId === device);
      if (!current || ![true,1].includes(current.onlineFlag)) return 'deviceOffline';
      return Number(current.remoteViewFlag) === 1 ? 'enabled' : 'disabled';
    } catch(e) {
      if (e?.diagnostic) throw e;
      if (['E_CONSENT_REQUIRED','E_REVOKED','E_TICKET_INVALID'].includes(e?.code)) throw wbDenied();
      throw wbError('WorkBuddy desktop connection unavailable',-32011);
    } finally { ipc?.close(); }
  }
  async function connect(signal) {
    const client = await open(signal);
    // Upstream may reconnect. Every negotiation must stay on the account
    // and device selected during initialization, including after a logout.
    return {
      close:()=>client.close(),
      async httpFetch(method,path,body,opts) {
        if (method === 'GET' && path === '/console/accounts') {
          const account = await client.httpFetch(method,path,body,opts);
          if (account?.accounts?.length !== 1 || account.accounts[0].uid !== identity) throw wbDenied();
          return account;
        }
        if (method === 'GET' && path === '/console/as/conversation-sync/devices/online') {
          const data = await client.httpFetch(method,path,body,opts);
          const local = data.devices?.find(d => d.deviceId === device);
          if (!local || Number(local.remoteViewFlag)!==1 || ![1,true].includes(local.onlineFlag)) throw wbDenied();
          return {devices:[local]};
        }
        if (method === 'POST' && path === '/edge-cloud/credentials' && body?.userId === identity &&
            body.scopes?.length === 1 && body.scopes[0] === 'executor:'+device &&
            await readWorkBuddyLocalDeviceId(configDir) === device) return client.httpFetch(method,path,body,opts);
        throw wbDenied();
      }
    };
  }
  async function ensure() {
    if (closed) throw wbError('WorkBuddy connection closed');
    const status = await inspect();
    if (status === 'unavailable') throw wbError('WorkBuddy device sync timed out', -32011);
    if (status !== 'enabled') throw wbError('WorkBuddy device sync: '+status, -32010);
    if (!channel) {
      connecting ??= WorkBuddyChannel.connect({
        configDir, targetDeviceId:device, connectWbipc:connect, autoStart:false, deviceName:'ACP SDK',
        fetchImpl:(url,init)=>fetch(url,{...init,redirect:'error'}),
      }, AbortSignal.timeout(18000)).then(async established => {
        const t=established.target;
        if (closed || !t.isLocalMachine || t.uid !== identity || t.targetDeviceId !== device) {
          await established.close();
          throw wbDenied();
        }
        channel=established;
      }).finally(()=>{connecting=undefined;});
      await connecting;
    }
  }
  async function call(action,args,readonly=true) {
    if (closed || !channel) throw wbError('WorkBuddy channel unavailable');
    return channel.invoke('wb:conversations:'+action,args,{readonly, timeoutMs:18000});
  }
  // WorkBuddy's list and request cursors are independent. Walk history from
  // the tail, then deliver validated records in chronological order.
  async function page(id,before) {
    const options={byteLength:262144,resultScope:'page'};
    if (before!==undefined && before!==null) {
      if (typeof before!=='string'||!before) throw wbInvalid();
      options.beforeRequestId=before;
    }
    const raw=await call('requests',[id,options]);
    const records=new Map();
    for(const r of wbRows(raw)){
      if (!r || !validId(r.id) || (r.conversationId && r.conversationId!==id)) throw wbInvalid();
      records.set(r.id,r);
    }
    const items=[...records.values()];
    if(items.every(r=>Number.isSafeInteger(r.requestSeq))) items.sort((a,b)=>a.requestSeq-b.requestSeq);
    else if(items.every(r=>Number.isFinite(Number(r.timestamp)))) items.sort((a,b)=>Number(a.timestamp)-Number(b.timestamp));
    else if(items.every(r=>Number.isFinite(Date.parse(r.timestamp)))) items.sort((a,b)=>Date.parse(a.timestamp)-Date.parse(b.timestamp));
    const next=raw.hasOlder && !(raw.total===0 && !items.length);
    if(next && (!items.length || items[0].id===before)) throw wbError('WorkBuddy history cursor did not advance');
    return {items:items.map(wbRecord),nextCursor:next?items[0].id:null};
  }
  async function replay(id) {
    const seen=new Set(),pages=[],cursors=new Set();
    let cursor,bytes=0;
    do{
      const result=await page(id,cursor);
      bytes+=Buffer.byteLength(JSON.stringify(result));
      if (bytes>32*1024*1024 || pages.length>=256) throw wbError('History exceeds replay limit. Use paged history instead.');
      pages.push(result.items.filter(r=>{
        if(seen.has(r.id)) return false;
        seen.add(r.id);return true;
      }));
      cursor=result.nextCursor;
      if(cursor && cursors.has(cursor))throw wbError('Repeated WorkBuddy history cursor');
      cursors.add(cursor);
    }while(cursor);
    for(const records of pages.reverse()) for(const rec of records){
      for(const update of rec.updates) sendFrame({method:'session/update',params:{sessionId:id,update}});
    }
  }
  async function check(id,idle=true,archived=false) {
    const raw = await call('get',[id]);
    const row = raw?.info ?? raw;
    if (row?.id!==id || wbWorkspace(row,archived)!==root) throw wbInvalid();
    if (idle && !wbIdle.has(row.state)) throw wbBusy();
    return {row,cfg:raw?.configManager??{}};
  }
  function ask(turn,method,params) {
    if(turn.cancelled || closed) return Promise.resolve(null);
    const key=requestId();
    return new Promise((resolve,reject)=>{
      const finish=(msg,err)=>{
        clearTimeout(timer);pending.delete(key);turn.abortAsk=undefined;
        if(err) reject(err);else resolve(msg?.result??null);
      };
      const timer=setTimeout(()=>finish(null,wbError('WorkBuddy interaction expired')),120000);
      pending.set(key,finish);
      turn.abortAsk=()=>finish(null);
      try {sendFrame({id:key,method,params});} catch(e){finish(null,e);}
    });
  }
  async function interact(id,turn) {
    const read=()=>call('getPendingInfo',[id]);
    const p=await read();
    if(!p) return;
    const key=p.id??p.pendingId??p.requestId;
    if(!validId(key) || (p.conversationId && p.conversationId!==id) ||
       (p.requestId && p.requestId!==turn.rid) || p.inputType==='plugin_recommendation' ||
       p.metadata?.pluginRecommendation?.operation==='reconnect') {
      throw wbError('Complete this interaction on WorkBuddy Desktop');
    }
    if(turn.answered.has(key)) return;
    const question=wbQuestion(p);
    const title=[p.toolName,p.title,p.message??p.prompt,p.description??p.reason].filter(x=>typeof x==='string').join(' — ');
    const opt=p.options?.find?.(o=>['allow_once','allow','approve'].includes(o.optionId??o.id??o.value));
    const allow=opt?.optionId??opt?.id??opt?.value??'allow';
    if(!question && p.options?.length && !opt) throw wbError('Review nonstandard options in WorkBuddy Desktop');
    const result=question
      ? await ask(turn,'elicitation/create',{sessionId:id,mode:'form',message:title||'WorkBuddy question',requestedSchema:question})
      : await ask(turn,'session/request_permission',{sessionId:id,
          toolCall:{toolCallId:key,title:title||'WorkBuddy permission',rawInput:p.input??p.rawInput??{}},
          options:[{optionId:'allow',kind:'allow_once',name:'Allow once'},{optionId:'reject',kind:'reject_once',name:'Reject once'}]});
    if(turn.cancelled || closed) return;
    // Approval can also be handled in the GUI. Never apply a stale response.
    await ensure();
    await check(id,false);
    const current=await read();
    if(turn.cancelled || !current) return;
    if(JSON.stringify(current)!==JSON.stringify(p)) throw wbError('WorkBuddy interaction changed');
    let consent;
    if(question && result?.action==='accept'){
      const answers=result.content;
      if(!wbAnswers(question,answers)) throw wbError('Invalid WorkBuddy question response');
      consent={optionId:'allow',answers};
    } else if(!question && result?.outcome?.outcome==='selected' && result.outcome.optionId==='allow'){
      consent={optionId:allow};
    }
    turn.answered.add(key);
    await call(consent?'resolvePending':'rejectPending',consent?[id,key,consent]:[id,key],false);
  }
  async function queue(id) {
    const raw=await call('queueItems',[id]);
    return wbRows(raw).filter(r=>validId(r?.id)&&(!r.conversationId||r.conversationId===id))
      .map(r=>({id:r.id,text:wbText(r.content??r.text??r.prompt??r.summary).join('')}));
  }
  async function catalog(id,section) {
    const filter={conversationId:id};
    const sections={
      models:['models:list',[]],customs:['models:customs',[]],experts:['experts:list',[]],
      skills:['skills:installed',[{}]],connectors:['connectors:list',[{}]],
      files:['artifacts:list',[filter]],changes:['changes:manifests',[filter]],
      automations:['automations:list',[{}]],spaces:['workspaces:list',[{}]],
    };
    if(!Object.hasOwn(sections,section))throw wbInvalid();
    const [method,args]=sections[section];
    const raw=await channel.invoke('wb:'+method,args,{readonly:true,timeoutMs:18000});
    const rows=wbRows(raw?.[section]??raw?.artifacts??raw?.manifests??raw?.workspaces??raw?.models??raw);
    const items=new Map();
    for(const r of rows) {
      if(!r || (r.conversationId && r.conversationId!==id))continue;
      const key=[r.id,r.expertId,r.artifactId,r.manifestId,r.changeId,r.automationId,r.model,r.key,r.skillName,r.name,r.fileName,r.path].find(validId);
      if(!key)continue;
      const label=[r.displayName,r.label,r.title,r.name,r.fileName,r.skillName,r.profession,key].find(validId);
      items.set(key,{id:key,label,disabled:r.disabled===true});
    }
    return {items:[...items.values()]};
  }
  async function document(id,cmd){
    const {section,id:key}=cmd;
    if(!['files','changes'].includes(section)||!validId(key))throw wbInvalid();
    const items=(await catalog(id,section)).items;
    if(!items.some(x=>x.id===key))throw wbInvalid();
    const artifact=section==='files';
    const path=artifact?'wb:artifacts:get':'wb:changes:detail';
    const args=artifact?{artifactId:key}:{conversationId:id,path:key};
    const raw=await channel.invoke(path,[args],{readonly:true,timeoutMs:18000});
    if(raw?.conversationId && raw.conversationId!==id)throw wbInvalid();
    const content=artifact?raw?.content:raw?.diff??raw?.patch??raw?.content;
    if(typeof content!=='string'||Buffer.byteLength(content)>524288)throw wbError('Open this document in WorkBuddy Desktop');
    return {content};
  }
  async function select(id,setting,value){
    if(typeof value!=='string'||value.length>512)throw wbInvalid();
    if(setting==='mode' && ['craft','plan','ask'].includes(value))await call('configSetMode',[id,value],false);
    else if(setting==='thoughtLevel' && ['low','medium','high'].includes(value))await call('configSetThoughtLevel',[id,value],false);
    else if(setting==='model'||setting==='expert'){
      const expert=setting==='expert';
      if(value || !expert){
        const items=(await catalog(id,expert?'experts':value.startsWith('custom:')||value.startsWith('custom-local:')?'customs':'models')).items;
        if(!items.some(x=>x.id===value&&!x.disabled))throw wbInvalid();
      }
      await call(expert?'configSetExpert':'configSetModel',[id,expert?(value?{id:value}:null):value],false);
    }else throw wbInvalid();
    return {ok:true};
  }
  async function control(id,session,cmd) {
    const {action}=cmd;
    if(session.busy || session.deleted || closed) throw wbBusy();
    const active=session.turn;
    const during=['document','status','catalog','history','queue','enqueue','steer','cancelQueued','promoteQueued'].includes(action);
    if((active||uncertain.has(id))&&!during)throw wbBusy();
    session.busy=true;
    try {
      await ensure();
      const {row,cfg}=await check(id,!during,action==='unarchive');
      if(action==='status'){
        const result={};
        for(const [key,v] of Object.entries({state:row.state,title:row.title,mode:cfg.mode,model:cfg.model,
            thoughtLevel:cfg.thoughtLevel,permissionMode:cfg.permissionMode,expertId:cfg.expertId??cfg.expert?.id})){
          if(typeof v==='string')result[key]=v;
        }
        return result;
      }
      if(action==='document')return await document(id,cmd);
      if(action==='catalog')return await catalog(id,cmd.section);
      if(action==='select')return await select(id,cmd.setting,cmd.value);
      if(action==='history')return await page(id,cmd.beforeRequestId);
      if(action==='queue')return {items:await queue(id)};
      if(action==='steer'||action==='enqueue'){
        if(!validId(cmd.text) || !cmd.text.trim()) throw wbInvalid();
        if(!active?.rid || active.cancelled || active!==session.turn) {
          if(action==='steer')return {outcome:'promptRequired'};
          throw wbBusy();
        }
        const sent=await call('sendPrompt',[id,[{type:'text',text:cmd.text}],
          {clientRequestId:requestId(),queueDelivery:action==='steer'?'steer':'queue'}],false);
        const rid=wbRequestId(sent);
        if(!validId(rid))throw wbError('No confirmed WorkBuddy request ID');
        if(action==='enqueue') {
          session.queued.add(rid);
          return {queueId:rid};
        }
        if(sent?.queued)throw wbError('WorkBuddy queued the steering message');
        return {outcome:'injected',requestId:rid};
      }
      if(action==='cancelQueued'||action==='promoteQueued'){
        if(!session.queued.has(cmd.queueId)||!(await queue(id)).some(q=>q.id===cmd.queueId))throw wbInvalid();
        await call(action==='cancelQueued'?'queueDelete':'queueSendNow',[id,cmd.queueId],false);
        session.queued.delete(cmd.queueId);
        return {ok:true};
      }
      if(action==='rename'){
        if(!validId(cmd.title)||!cmd.title.trim()||cmd.title.length>512) throw wbInvalid();
        await call('rename',[id,cmd.title.trim()],false);
      } else if(action==='fork'){
        const raw=await call('fork',[id],false);
        const fork=(raw?.info??raw)?.id;
        if(!validId(fork)||fork===id)throw wbInvalid();
        await check(fork);
        return {sessionId:fork};
      } else if(['delete','pin','unpin','markRead','archive','unarchive'].includes(action)){
        await call(action,[id],false);
        if(action==='delete')session.deleted=true;
      } else throw wbInvalid();
      return {ok:true};
    } finally {session.busy=false;}
  }
  async function cancelTurn(id,turn) {
    if(!turn || turn.cancelled) return;
    turn.cancelled=true;
    turn.abortAsk?.();
    turn.wake?.();
  }
  async function interrupt(id,turn){
    if(!turn.submitted) return {stopReason:'cancelled'};
    uncertain.add(id);
    if(!validId(turn.rid))throw wbError('No confirmed WorkBuddy request to stop');
    await ensure();
    await check(id,false);
    // Never fall back to cancelling an entire desktop session.
    await call('cancelByUser',[id,turn.rid],false);
    uncertain.delete(id);
    return {stopReason:'cancelled'};
  }
  async function prompt(id,params,turn) {
    if (!Array.isArray(params.prompt) || !params.prompt.length ||
        params.prompt.some(p=>p.type!=='text'||typeof p.text !== 'string')) throw wbInvalid();
    const blocks=params.prompt.map(p=>({type:'text',text:p.text}));
    await ensure();
    await check(id);
    if(turn.cancelled) return {stopReason:'cancelled'};
    turn.submitted=true;
    const sent=await call('sendPrompt',[id,blocks,{clientRequestId:requestId()}],false);
    const rid=turn.rid=wbRequestId(sent);
    if (sent?.queued || !rid || typeof rid!=='string') throw wbError('No confirmed WorkBuddy request ID');
    const until=Date.now()+120000;
    while (!turn.cancelled && Date.now()<until) {
      await new Promise(resolve=>{const t=setTimeout(resolve,700);turn.wake=()=>{clearTimeout(t);resolve();};});
      turn.wake=undefined;
      if (turn.cancelled) break;
      const page = await call('requests',[id,{byteLength:262144,resultScope:'page'}]);
      if(turn.cancelled) break;
      const matches=wbRows(page).filter(r=>r?.id===rid);
      if (matches.length>1) throw wbInvalid();
      const reply=matches[0];
      if (!reply) continue;
      if (reply.conversationId && reply.conversationId!==id) throw wbInvalid();
      if (['cancelled','canceled','interrupted','stopped'].includes(reply.state)) return {stopReason:'cancelled'};
      const content=wbText(reply.assistantMessage).join('');
      if(content && !content.startsWith(turn.text))throw wbError('WorkBuddy rewrote a streamed reply. Refresh history.');
      if(content.length>turn.text.length){
        output(id,content.slice(turn.text.length));turn.text=content;
      }
      for(const update of wbRecord(reply).updates){
        if(update.sessionUpdate!=='tool_call')continue;
        const known=turn.tools.get(update.toolCallId);
        const snapshot=JSON.stringify(update);
        if(known===snapshot)continue;
        turn.tools.set(update.toolCallId,snapshot);
        if(known)update.sessionUpdate='tool_call_update';
        sendFrame({method:'session/update',params:{sessionId:id,update}});
      }
      if (['waiting','requires_action','waiting_interaction','waiting_approval','pending'].includes(reply.state)) {
        await interact(id,turn);
        continue;
      }
      if (['running','working','processing','generating','streaming','queued'].includes(reply.state)) {
        if (++turn.polls%3===0) await interact(id,turn);
        continue;
      }
      if (!['completed','finished','done','success','idle','ready'].includes(reply.state)) throw wbError('Check WorkBuddy for an approval or failed turn');
      if(!turn.text.length && !turn.tools.size) throw wbError('No text in WorkBuddy reply');
      return {stopReason:'end_turn'};
    }
    if (turn.cancelled) return interrupt(id,turn);
    throw wbError('Detached from WorkBuddy. Check the desktop before sending again.');
  }
  return {
    reply(msg){pending.get(msg.id)?.(msg);},
    async close(){
      closed=true;
      for(const s of sessions.values()) if(s.turn) await cancelTurn(null,s.turn);
      for(const finish of pending.values())finish(null);
      await channel?.close();
    },
    async request(method,params) {
      try {
        if (method==='initialize') {
          const sync=await inspect();
          return {protocolVersion:1,agentInfo:{name:'workbuddy-desktop',version:'1'},
            _meta:{desktop:{signedIn:true,sync},steering:{supported:true}},
            agentCapabilities:{loadSession:true,sessionCapabilities:{list:{},resume:{},close:{}}}};
        }
        const sid=params.sessionId;
        if (method==='session/list') {
          if (params.cwd && (!absolute(params.cwd) || canonical(params.cwd)!==root)) throw wbInvalid();
          const cursor=params.cursor ?? '1';
          if (!/^[1-9][0-9]{0,5}$/.test(cursor)) throw wbInvalid();
          await ensure();
          const page=Number(cursor),size=50;
          const raw=await call('list',[{page,size}]);
          const rows=wbRows(raw);
          return {sessions:rows.filter(row=>wbWorkspace(row)===root).map(row=>({
            sessionId:row.id,cwd:root,...(typeof row.title==='string'?{title:row.title}:{})
          })),nextCursor:rows.length===size && (raw.total==null || page*size<raw.total)?String(page+1):undefined};
        }
        if (['session/new','session/resume','session/load'].includes(method)) {
          const resume=method!=='session/new';
          if (!absolute(params.cwd) || canonical(params.cwd)!==root || params.mcpServers?.length ||
              Object.keys(params._meta??{}).length || (resume && !sid)) throw wbInvalid();
          await ensure();
          let id=sid;
          if(!resume){
            const result=await call('create',[{cwd:root}],false);
            id=(result?.info??result)?.id;
          }
          if(typeof id!=='string'||!id) throw wbInvalid();
          await check(id);
          if(sessions.has(id)) throw wbBusy();
          const session={queued:new Set(),busy:true};
          sessions.set(id,session);
          try { if(method==='session/load')await replay(id); }
          catch(e){sessions.delete(id);throw e;}
          finally{session.busy=false;}
          return resume?{}:{sessionId:id};
        }
        const session=sessions.get(sid);
        if (!session) throw wbInvalid();
        if (method==='session/cancel') return cancelTurn(sid,session.turn);
        if (method==='_session/workbuddy') return control(sid,session,params.command);
        if (method==='_session/steering') {
          if(params.prompt?.length!==1 || params.prompt[0].type!=='text')throw wbInvalid();
          return control(sid,session,{action:'steer',text:params.prompt[0].text});
        }
        if (session.turn || session.busy) throw wbBusy();
        if (method==='session/close') {sessions.delete(sid);return {};}
        if (method!=='session/prompt') throw wbError('Unsupported WorkBuddy method',-32601);
        if(session.deleted || uncertain.has(sid)) throw wbBusy();
        const turn=session.turn={cancelled:false,submitted:false,polls:0,text:'',tools:new Map(),answered:new Set()};
        try{return await prompt(sid,params,turn);}
        catch(err){if(turn.submitted) uncertain.add(sid);throw err;}
        finally{session.turn=undefined;}
      } catch(err) {
        if(err?.diagnostic) throw err;
        if (/^Untrusted WorkBuddy channel host:/.test(err?.message)) {
          throw wbError('WorkBuddy sync origin does not match this edition',-32012);
        }
        if (/^(?:WEBSOCKET_FAILED|CONNECT_TIMEOUT|CHANNEL_CLOSED|RPC_TIMEOUT|PUBLISH_NETWORK_FAILED|PUBLISH_TIMEOUT)$/.test(err?.message)) {
          throw wbError('WorkBuddy sync unavailable: '+err.message,-32013);
        }
        if(['E_CONSENT_REQUIRED','E_REVOKED','unauthenticated'].includes(err?.code)) throw wbDenied();
        throw wbError('WorkBuddy sync request failed. No automatic resubmission.');
      }
    }
  };
}
