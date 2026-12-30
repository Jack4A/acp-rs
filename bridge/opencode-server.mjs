// The installed v2 CLI handles its own service discovery and authentication.
// Ordinary "opencode acp" has a private server. Never try it as a fallback.
import { execFile as ocExec } from 'node:child_process';
export function openCodeService(cli,root,{send,fail,invalid,busy,unsupported,workspace,textOnly,output}){
  const live=new Map(), children=new Set(), cursors=new Set(), blocked=new Set();
  const valid=id=>typeof id==='string' && /^ses_[0-9A-Za-z_-]{1,160}$/.test(id);
  const local=row=>valid(row?.id) && !row.parentID && !row.time?.archived &&
    row.location?.directory===root;
  const error=()=>fail('OpenCode shared service operation failed. No automatic retry.');
  function run(args,turn,text){
    return new Promise((resolve,reject)=>{
      const proc=ocExec(cli,args,{cwd:root,timeout:turn?120000:15000,maxBuffer:16*1024*1024,windowsHide:true},
        (err,data,stderr)=>{
          children.delete(proc);
          if(turn)turn.child=null;
          if(err)return reject(/HTTP (401|403)\b/.test(stderr)?fail('OpenCode authorization required',-32000):error());
          resolve(data);
        });
      children.add(proc);
      if(turn)turn.child=proc;
      proc.stdin.on('error',()=>{});
      proc.stdin.end(text);
    });
  }
  async function api(path,create=false){
    const args=create?['POST',path,'--data',JSON.stringify({location:{directory:root}})]:['GET',path];
    try {return JSON.parse(await run(['api',...args]));}
    catch(e){throw e.diagnostic?e:error();}
  }
  async function verify(id){
    if(!valid(id))throw invalid();
    const {data}=await api('/api/session/'+id);
    if(!local(data)||data.id!==id)throw invalid();
    const active=await api('/api/session/active');
    if(!active.data || typeof active.data!=='object' || Array.isArray(active.data))throw error();
    if(Object.hasOwn(active.data,id))throw busy();
  }
  async function messages(id,full){
    let cursor,bytes=0;
    const rows=[],seen=new Set();
    do{
      const query=new URLSearchParams(cursor?{cursor,limit:'100'}:{order:'desc',limit:'100'});
      const page=await api('/api/session/'+id+'/message?'+query);
      if(!Array.isArray(page.data))throw error();
      rows.push(...page.data);
      bytes+=Buffer.byteLength(JSON.stringify(page.data));
      cursor=page.cursor?.next;
      if(seen.has(cursor)||seen.size>=256||bytes>32*1024*1024)throw fail('OpenCode history exceeds replay limit');
      seen.add(cursor);
    }while(full && cursor);
    return rows.reverse();
  }
  function emit(id,row){
    if(row.type==='user' && typeof row.text==='string'){
      send({method:'session/update',params:{sessionId:id,update:{sessionUpdate:'user_message_chunk',content:{type:'text',text:row.text}}}});
    }else if(row.type==='assistant'){
      for(const part of row.content??[])if(part.type==='text' && typeof part.text==='string')output(id,part.text);
    }
  }
  async function request(method,p){
    if(method==='initialize'){
      const info=await api('/api/info');
      if(!/^v?2\./.test(info.version)||!Number.isInteger(info.pid))throw unsupported();
      return {protocolVersion:1,agentInfo:{name:'opencode-server',version:info.version},
        agentCapabilities:{loadSession:true,sessionCapabilities:{list:{},resume:{},close:{}}}};
    }
    if(method==='session/list'){
      if(p.cwd && workspace(p.cwd)!==root)throw invalid();
      if(p.cursor!=null&&!cursors.has(p.cursor))throw invalid();
      const params=new URLSearchParams(p.cursor?{cursor:p.cursor,limit:'50'}:{directory:root,limit:'50'});
      const page=await api('/api/session?'+params);
      if(!Array.isArray(page.data))throw error();
      const next=page.cursor?.next;
      if(next && page.data.length && next!==p.cursor)cursors.add(next);
      return {sessions:page.data.filter(local).map(r=>({sessionId:r.id,cwd:root,title:r.title})),
        nextCursor:page.data.length && next && next!==p.cursor?next:undefined};
    }
    let id=p.sessionId;
    if(['session/new','session/resume','session/load'].includes(method)){
      if(workspace(p.cwd)!==root||p.mcpServers?.length||Object.keys(p._meta??{}).length)throw invalid();
      if(method==='session/new') id=(await api('/api/session',true)).data?.id;
      if(live.has(id))throw busy();
      await verify(id);
      if(live.has(id))throw busy();
      live.set(id,{});
      try {
        if(method==='session/load')for(const row of await messages(id,true))emit(id,row);
      }catch(e){live.delete(id);throw e;}
      return method==='session/new'?{sessionId:id}:{};
    }
    const session=live.get(id);
    if(!session)throw invalid();
    if(method==='session/cancel'){
      if(session.turn){session.turn.cancelled=true;session.turn.child?.kill();}
      return;
    }
    if(session.turn)throw busy();
    if(method==='session/close'){live.delete(id);return {};}
    if(method!=='session/prompt')throw unsupported();
    if(blocked.has(id))throw busy();
    const text=textOnly(p.prompt);
    if(!text.trim())throw invalid();
    const turn=session.turn={};
    try{
      await verify(id);
      const before=await messages(id,false);
      if(turn.cancelled)return {stopReason:'cancelled'};
      blocked.add(id);
      // Keep prompt data on stdin. Never pass --auto or abort a shared session.
      await run(['run','--session',id,'--format','json'],turn,text);
      if(turn.cancelled)return {stopReason:'cancelled'};
      const rows=await messages(id,false);
      const offset=before.length?rows.findIndex(r=>r.id===before.at(-1).id):-1;
      if(before.length && offset<0)throw error();
      const fresh=rows.slice(offset+1),users=fresh.filter(r=>r.type==='user');
      if(users.length!==1 || users[0].text?.trim()!==text.trim() || fresh.some(r=>r.error))throw error();
      const reply=fresh.slice(fresh.indexOf(users[0])+1).filter(r=>r.type==='assistant');
      if(!reply.length)throw error();
      if(turn.cancelled)return {stopReason:'cancelled'};
      for(const row of reply)emit(id,row);
      blocked.delete(id);
      return {stopReason:'end_turn'};
    }catch(e){if(turn.cancelled)return {stopReason:'cancelled'};throw e;}
    finally{session.turn=null;}
  }
  return {request,close(){for(const proc of children)proc.kill();}};
}
