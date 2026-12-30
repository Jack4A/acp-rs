// Compiled into the macOS desktop transport. Evaluated by the system JXA
// interpreter. Requests arrive on stdin, never in command-line arguments.
// Only the signed Work app's own chat view is eligible. No browser or web tabs.
function doubaoMac() {
  ObjC.import('AppKit');
  ObjC.import('ApplicationServices');
  const input=$.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
  const op=JSON.parse(ObjC.unwrap($.NSString.alloc.initWithDataEncoding(input,$.NSUTF8StringEncoding)));
  function abort(reason){ throw {reason:reason}; }
  function get(el,name){
    const v=Ref();
    if($.AXUIElementCopyAttributeValue(el,$(name),v)!==0)return null;
    return ObjC.castRefToObject(v[0]);
  }
  function val(el,name){
    const v=get(el,name);
    if(!v)return null;
    return ObjC.unwrap(v);
  }
  function children(el,key){
    const v=get(el,key||'AXChildren');
    return v?v.js:[];
  }
  function href(el){
    const url=get(el,'AXURL');
    if(!url)return '';
    const raw=ObjC.unwrap(url);
    return typeof raw==='string'?raw:ObjC.unwrap(url.absoluteString)||'';
  }
  function nodes(el,limit,stopAtWeb){
    const out=[];
    function visit(item,depth){
      if(depth>38||out.length>=limit)abort('tooLarge');
      const role=val(item,'AXRole');
      if(!role)return;
      out.push({el:item,role:role});
      if((role==='AXWebArea'&&stopAtWeb)||['AXImage','AXStaticText','AXTextArea','AXTextField','AXLink','AXButton','AXPopUpButton'].includes(role))return;
      for(const n of children(item))visit(n,depth+1);
    }
    visit(el,0);
    return out;
  }
  function label(el){
    const s=val(el,'AXTitle')||val(el,'AXDescription');
    return typeof s==='string'?s.trim():'';
  }
  function view(){
    if(!$.AXIsProcessTrusted())abort('accessibilityRequired');
    const apps=$.NSRunningApplication.runningApplicationsWithBundleIdentifier('com.work.pc.doubao').js
      .filter(a=>ObjC.unwrap(a.bundleURL.path)===op.bundle);
    if(!apps.length)abort('notRunning');
    if(apps.length!==1)abort('ambiguous');
    const pid=apps[0].processIdentifier;
    const root=$.AXUIElementCreateApplication(pid);
    const windows=children(root,'AXWindows');
    if(!windows.length)abort('windowUnavailable');
    const chats=[];
    for(const w of windows){
      for(const n of nodes(w,300,true)){
        if(n.role!=='AXWebArea')continue;
        const match=/^chrome:\/\/doubaowork-chat\/chat(?:\/([a-zA-Z0-9_-]{1,128}))?\/?$/.exec(href(n.el));
        if(match)chats.push({web:n.el,id:match[1]||null,win:w});
      }
    }
    if(chats.length!==1)abort(chats.length?'ambiguous':'windowUnavailable');
    const chat=chats[0], rows=nodes(chat.web,5000,false);
    const buttons=rows.filter(n=>['AXPopUpButton','AXButton','AXMenuButton'].includes(n.role))
      .map(n=>({el:n.el,name:label(n.el),role:n.role}));
    const find=re=>buttons.filter(b=>re.test(b.name));
    const login=find(/^(登录|去登录|请登录|立即登录|登录[\/或]注册|登录豆包(工作)?|扫码登录|Log in|Sign in)$/i);
    const account=buttons.filter(b=>b.role==='AXPopUpButton' &&
      (/[\s](免费体验|免费版|基础版|个人版|专业版|团队版|企业版|会员版|标准版|Pro|Plus|Max|Free|Trial)$/i.test(b.name) ||
       /^(⇧⌘,|Shift\+Command\+,)$/.test(val(b.el,'AXHelp')||'')));
    // The opaque label comparison lives only in this helper. No name is returned.
    const signedIn=login.length?false:account.length===1&&!!account[0].name?true:null;
    const controls=rows.filter(n=>n.role==='AXTextArea');
    const editor=controls.length===1?controls[0].el:null;
    const create=find(/^(新工作任务|新建工作任务|新任务|新对话|New task)(\s|$)/i);
    const send=find(/^(发送|发送消息|Send)$/i);
    const stopping=find(/^(停止|停止生成|停止任务|中止任务|Stop|Stop generating)$/i);
    const value=editor?val(editor,'AXValue'):null;
    const draft=typeof value==='string'&&value.length>0&&!/^发消息或创建任务\.\.\.\s*\/ 使用技能 @ 添加资料\s*$/.test(value);
    const ready=!!editor&&create.length===1;
    const status={pid:pid,signedIn:signedIn,ready:ready,busy:!!stopping.length,draft:!!draft||!!send.length,
      blank:!chat.id,hasSend:!!send.length,dialogs:rows.some(n=>['AXDialog','AXSheet'].includes(n.role))};
    return {rows,chat,pid,editor,value,create,send,stopping,account,status};
  }

  function stamp(v){
    // An ephemeral change detector for the visible account menu. No persistent
    // identifiers, credentials or account names leave the app helper.
    if(!v.status.signedIn)return null;
    const h=$(op.nonce+'|'+v.account[0].name).hash;
    return String(v.pid)+'-'+String(h);
  }
  function verify(v){
    if(!v.status.signedIn||!op.stamp||stamp(v)!==op.stamp)abort('login');
    if(!v.status.ready||v.status.dialogs)abort('notReady');
  }
  function idle(v){
    verify(v);
    if(v.status.busy||v.status.draft||v.send.length)abort('busy');
  }
  function links(v){
    const found=[];
    for(const n of v.rows){
      if(n.role!=='AXLink')continue;
      const url=href(n.el)||val(n.el,'AXValue');
      const m=/^chrome:\/\/doubaowork-chat\/chat\/([a-zA-Z0-9_-]{1,128})\/?$/.exec(url||'');
      if(m)found.push({id:m[1],el:n.el});
    }
    return found;
  }
  function press(items){
    if(items.length!==1||val(items[0].el,'AXEnabled')===false)abort('notReady');
    if($.AXUIElementPerformAction(items[0].el,$('AXPress'))!==0)abort('notReady');
  }
  function setDraft(v,text){
    if($.AXUIElementSetAttributeValue(v.editor,$('AXValue'),$(text))!==0)abort('notReady');
  }
  function text(n){
    if(n.role!=='AXStaticText')return '';
    const t=val(n.el,'AXValue')||label(n.el);
    return typeof t==='string'?t:'';
  }
  function rowsAfterPrompt(v){
    const hits=[];
    for(let i=0;i<v.rows.length;i++){
      const n=v.rows[i];
      if(n.role==='AXTextArea')break;
      if(n.role==='AXStaticText'&&text(n).trim()===op.text.trim())hits.push(i);
    }
    if(hits.length<=op.prior)return undefined;
    if(hits.length!==op.prior+1)abort('changed');
    const rows=v.rows.slice(hits[hits.length-1]+1);
    // Only return a new, visibly completed answer. Ignore editor chrome,
    // navigation, account information and any content before this prompt.
    const answer=[];
    for(const n of rows){
      if(n.role==='AXTextArea'||n.role==='AXPopUpButton')break;
      if(n.role==='AXButton'){
        const action=label(n.el);
        if(/^(复制(回答|内容)?|重新生成|好评|差评|点赞|点踩|Copy|Regenerate)(\s|$)/i.test(action)&&answer.length)
          return answer.join('\n');
        if(/^(允许|拒绝|授权|同意|确认执行|Allow|Deny)$/.test(action))abort('approval');
      }
      if(n.role==='AXStaticText'){
        const part=text(n).trim();
        if(part)answer.push(part);
      }
    }
    return null;
  }
  function run(){
    const v=view();
    if(op.action==='status')return Object.assign({},v.status,{stamp:stamp(v),current:v.chat.id});
    verify(v);
    if(op.action==='list')return {ids:links(v).map(r=>r.id),current:v.chat.id};
    if(op.action==='open'){
      idle(v);
      if(v.chat.id!==op.before)abort('changed');
      if(v.chat.id!==op.target)press(op.target===null?v.create:links(v).filter(r=>r.id===op.target));
      return {ok:true};
    }
    if(op.action==='prepare'){
      idle(v);
      if(v.chat.id!==op.target)abort('changed');
      const prior=v.rows.filter(n=>n.role==='AXStaticText'&&text(n).trim()===op.text.trim()).length;
      setDraft(v,op.text);
      return {prior:prior};
    }
    if(op.action==='submit'||op.action==='clear'){
      if(v.status.busy||v.chat.id!==op.target||v.value!==op.text)abort('changed');
      if(op.action==='clear')setDraft(v,'');else press(v.send);
      return {ok:true};
    }
    if(op.action==='reply'){
      if(op.target!==null&&v.chat.id!==op.target)abort('changed');
      if(!v.chat.id)return {waiting:true};
      const answer=rowsAfterPrompt(v);
      if(answer===undefined)return {waiting:true};
      return {id:v.chat.id,answer:v.status.busy?null:answer};
    }
    abort('unsupported');
  }
  try{return JSON.stringify(run());}
  catch(e){return JSON.stringify({reason:e.reason||'uiUnavailable'});}
}
