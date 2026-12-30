// One signed macOS Doubao Work app and its normal user-visible workspace.
// The native client retains its own login. No account files, debugger, HTTP
// requests, global keystrokes, clipboard, or programmatic permission grants.
import { execFile as dbExec } from 'node:child_process';
import { closeSync as dbClose, openSync as dbOpen, unlinkSync as dbUnlink } from 'node:fs';
import { tmpdir as dbTmp } from 'node:os';
import { join as dbJoin } from 'node:path';
import { randomUUID as dbNonce } from 'node:crypto';

export function macDoubaoDriver(helper,bundle,autoStart) {
  const source='('+helper.toString()+')()';
  const nonce=dbNonce();
  function exec(program,args,data) {
    return new Promise((resolve,reject)=>{
      const child=dbExec(program,args,{timeout:7500,maxBuffer:2097152,
        env:{PATH:'/usr/bin:/bin',HOME:process.env.HOME,LANG:'en_US.UTF-8'}},
        (err,stdout)=>err?reject(new Error('Doubao desktop helper failed')):resolve(stdout));
      child.stdin.on('error',()=>{});
      child.stdin.end(data);
    });
  }
  async function read(op){
    const raw=await exec('/usr/bin/osascript',['-l','JavaScript','-e',source],JSON.stringify({...op,bundle,nonce}));
    return JSON.parse(raw);
  }
  let attempted=false;
  return async op=>{
    let state=await read(op);
    if(op.action==='status' && autoStart && !attempted &&
        ['notRunning','windowUnavailable'].includes(state.reason)){
      attempted=true;
      await exec('/usr/bin/open',[bundle]);
      const until=Date.now()+12000;
      do{
        await new Promise(resolve=>setTimeout(resolve,350));
        state=await read(op);
      }while((['notRunning','windowUnavailable'].includes(state.reason)||(!state.reason&&!state.ready&&state.signedIn!==false))&&Date.now()<until);
    }
    return state;
  };
}

// Never let two SDK instances type into the same desktop window concurrently.
// A crashed writer leaves the app blocked until the user restarts the app.
function dbLease(pid,busy){
  const path=dbJoin(dbTmp(),'acp-doubao-'+process.getuid()+'-'+pid+'.lock');
  let fd;
  try{fd=dbOpen(path,'wx',0o600);}catch{throw busy();}
  function release(){
    process.removeListener('exit',release);
    try{dbClose(fd);}catch{}
    try{dbUnlink(path);}catch{}
  }
  process.once('exit',release);
  return release;
}

export function createDoubaoDesktop(driver,root,{workspace,textOnly,output,send,fail,invalid,unsupported,busy,randomUUID,delay},lease=dbLease){
  const login=()=>fail('Sign in to Doubao Work on this Mac and reconnect',-32000);
  const valid=id=>typeof id==='string' && /^[a-zA-Z0-9_-]{1,128}$/.test(id);
  const publicId=id=>'doubao-work:'+id;
  const ambiguous=()=>fail('Check Doubao Work before retrying. The desktop task may still be running.',-32019);
  const incomplete=()=>fail('Cannot verify complete Doubao Work text history. No partial replay was sent.',-32020);
  const available=new Map();
  let owner,pid,active,changing=false,uncertain=false;
  async function invoke(action,params={}){
    let r;
    try{r=await driver({action,stamp:owner,...params});}
    catch{throw fail('Doubao Work helper failed. Check the desktop before retrying.');}
    switch(r?.reason){
      case 'notRunning':throw fail('Open Doubao Work or enable autoStart',-32014);
      case 'accessibilityRequired':throw fail('macOS Accessibility permission required for the SDK host',-32015);
      case 'login':throw login();
      case 'busy':case 'ambiguous':throw busy();
      case 'approval':throw fail('Review this action in Doubao Work',-32018);
      case 'changed':throw fail('The selected Doubao Work conversation changed',-32017);
      case 'incomplete':throw incomplete();
      case undefined:if(r)return r;break;
    }
    throw fail('Open one Doubao Work chat window and expand its sidebar',-32016);
  }
  async function status(){
    const s=await invoke('status');
    if(s.signedIn!==true||!s.stamp||owner!==s.stamp||s.pid!==pid)throw login();
    if(!s.ready||s.dialogs)throw fail('Doubao Work window is not ready',-32016);
    return s;
  }
  function idle(s){
    if(s.busy||s.draft||s.hasSend)throw busy();
  }
  async function list(){
    await status();
    const page=await invoke('list');
    if(!Array.isArray(page.ids))throw invalid();
    const ids=new Set(page.ids.filter(valid));
    if(valid(page.current))ids.add(page.current);
    const sessions=[];
    for(const id of ids){
      const key=publicId(id);
      available.set(key,id);
      sessions.push({sessionId:key,cwd:root,_meta:{scope:'desktop',active:id===page.current}});
    }
    return {sessions};
  }
  async function replay(target,id){
    if(typeof send!=='function')throw unsupported();
    const release=lease(pid,busy);
    const same=(a,b)=>a.role===b.role&&a.text===b.text;
    const equal=(a,b)=>a.length===b.length&&a.every((x,i)=>same(x,b[i]));
    const deadline=Date.now()+120000;
    let reads=0;
    async function snapshot(scroll){
      while(++reads<=160&&Date.now()<deadline){
        const frame=await invoke('history',{target,scroll});
        await delay(200);
        if(frame.waiting)continue;
        const rows=frame.items;
        if(!Array.isArray(rows)||!rows.length||rows.some(x=>!['user','assistant'].includes(x?.role)||
            typeof x.text!=='string'||!x.text.length))throw incomplete();
        return frame;
      }
      throw incomplete();
    }
    async function bottom(){
      let prev;
      for(;;){
        const {items,bottom}=await snapshot('down');
        if(prev&&equal(prev,items)){
          if(!bottom)throw incomplete();
          return items;
        }
        prev=items;
      }
    }
    // Older views can retain the last turn below a virtualized gap. Ignore
    // such pinned rows only when another overlap proves the join.
    function prepend(rows,history){
      let end=rows.length;
      for(;;){
        const hits=[];
        for(let n=1;n<=Math.min(history.length,end);n++){
          if(!same(rows[end-n],history[0]))continue;
          if(rows.slice(end-n,end).every((x,i)=>same(x,history[i])))hits.push(n);
        }
        if(hits.length>1)throw incomplete();
        if(hits.length===1)return [...rows.slice(0,end-hits[0]),...history];
        const pinned=rows.length-end;
        if(!end||pinned>=history.length||!same(rows[end-1],history[history.length-1-pinned]))throw incomplete();
        end--;
      }
    }
    try{
      const tail=await bottom();
      let history=tail,prev=tail,stable=0;
      for(;;){
        const {items,top}=await snapshot('up');
        if(equal(prev,items))stable++;
        else {
          history=prepend(items,history);
          prev=items;
          stable=0;
        }
        if(history.length>4096||history.reduce((n,x)=>n+Buffer.byteLength(x.text),0)>8*1024*1024)
          throw incomplete();
        if(stable>=2){
          if(!top||history[0].role!=='user')throw incomplete();
          break;
        }
      }
      const restored=await bottom();
      const shared=Math.min(restored.length,tail.length);
      if(!equal(restored.slice(-shared),tail.slice(-shared)))throw incomplete();
      for(const [i,row] of history.entries()){
        if(i&&i%64===0)await delay(1);
        send({method:'session/update',params:{sessionId:id,update:{
          sessionUpdate:row.role==='user'?'user_message_chunk':'agent_message_chunk',
          content:{type:'text',text:row.text}}}});
      }
    }finally{release();}
  }
  async function select(target){
    const before=await status();
    idle(before);
    if(before.current===target)return;
    const release=lease(pid,busy);
    try{
      await invoke('open',{target,before:before.current});
      for(let n=0;n<10;n++){
        await delay(260);
        const s=await status();
        if(s.current===target){idle(s);return;}
      }
      throw fail('Doubao Work did not select the requested conversation',-32017);
    }finally{release();}
  }
  async function prompt(session,turn,blocks){
    const text=textOnly(blocks);
    if(!text.trim()||text.includes('\0')||Buffer.byteLength(text)>65536)throw invalid();
    const release=lease(pid,busy);
    let prepared=false,submitted=false;
    const target=session.native;
    try{
      const s=await status();
      idle(s);
      if(s.current!==target)throw invalid();
      if(turn.cancel)return {stopReason:'cancelled'};
      const {prior}=await invoke('prepare',{target,text});
      prepared=true;
      if(!Number.isSafeInteger(prior)||prior<0)throw invalid();
      if(turn.cancel)return {stopReason:'cancelled'};
      submitted=true;
      await invoke('submit',{target,text});
      let candidate,stopAt=0,settled=0;
      const deadline=Date.now()+120000;
      let cancelUntil;
      while(Date.now()<deadline){
        if(!turn.cancel)await delay(350);
        else await delay(140);
        if(turn.cancel){
          cancelUntil??=Date.now()+10000;
          if(Date.now()>=cancelUntil)throw ambiguous();
        }
        const r=await invoke(turn.cancel&&!stopAt?'stop':'reply',{target:session.native,text,prior});
        if(r.waiting)continue;
        if(!valid(r.id)|| (session.native!==null && session.native!==r.id))throw ambiguous();
        if(session.native===null){
          session.native=r.id;
          available.set(session.id,r.id);
        }
        if(r.pressed){stopAt=Date.now();continue;}
        if(stopAt){
          settled=r.busy===false?settled+1:0;
          if(settled>=2)return {stopReason:'cancelled',_meta:{desktop:{interrupted:true}}};
          continue;
        }
        if(r.stopped&&!r.busy)return {stopReason:'cancelled'};
        if(typeof r.answer==='string'&&r.answer.trim()&&candidate===r.answer){
          output(session.id,r.answer);
          return {stopReason:'end_turn'};
        }
        candidate=r.answer;
      }
      uncertain=true;
      throw ambiguous();
    }catch(e){
      if(submitted)uncertain=true;
      throw e;
    }finally{
      if(prepared&&!submitted)await invoke('clear',{target,text}).catch(()=>{});
      release();
    }
  }
  async function request(method,p){
    if(method==='initialize'){
      const s=await invoke('status');
      if(!Number.isSafeInteger(s.pid)||s.pid<=0)throw invalid();
      pid=s.pid;owner=s.stamp;
      const signedIn=s.signedIn===false?false:s.signedIn===true&&!!owner?true:null;
      return {protocolVersion:1,agentInfo:{name:'doubao-work-desktop',version:'1'},
        agentCapabilities:{loadSession:true,sessionCapabilities:{list:{},resume:{},close:{}}},
        _meta:{desktop:{signedIn,trialLabel:s.trialLabel===true,ready:s.ready===true&&!s.dialogs,busy:!!s.busy,hasDraft:!!s.draft,
          blank:s.blank===true,scope:'visible-desktop',cancel:'native',history:'text',workspace:'desktop-selected'}}};
    }
    if(method==='session/list'){
      if(p.cursor!=null || (p.cwd && workspace(p.cwd)!==root))throw invalid();
      if(changing||active?.turn)throw busy();
      return list();
    }
    if(method==='session/new'||method==='session/resume'||method==='session/load'){
      if(changing||active||uncertain)throw busy();
      if(!p.cwd || workspace(p.cwd)!==root)throw invalid();
      if(p.mcpServers?.length||Object.keys(p._meta??{}).length)throw unsupported();
      changing=true;
      try{
        const resume=method!=='session/new';
        if(resume&&!available.has(p.sessionId))await list();
        if(resume&&!available.has(p.sessionId))throw invalid();
        const native=resume?available.get(p.sessionId):null;
        await select(native);
        if(method==='session/load')await replay(native,p.sessionId);
        active={native,id:resume?p.sessionId:'doubao-draft:'+randomUUID()};
        return resume?{}:{sessionId:active.id};
      }finally{changing=false;}
    }
    const session=active;
    if(!session||p.sessionId!==session.id)throw invalid();
    if(method==='session/cancel'){
      if(session.turn)session.turn.cancel=true;
      return;
    }
    if(session.turn)throw busy();
    if(method==='session/close'){active=null;return {};}
    if(method!=='session/prompt')throw unsupported();
    if(uncertain)throw ambiguous();
    const turn=session.turn={cancel:false};
    try{return await prompt(session,turn,p.prompt);}
    finally{session.turn=null;}
  }
  return {request};
}
