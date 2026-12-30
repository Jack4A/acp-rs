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
    function visit(item,depth,parent){
      if(depth>60||out.length>=limit)abort('tooLarge');
      const role=val(item,'AXRole');
      if(!role)return;
      const css=role==='AXGroup'&&!stopAtWeb?get(item,'AXDOMClassList'):null;
      const n={el:item,role:role,parent:parent,
        classes:css?css.js.map(s=>String(ObjC.unwrap(s))):[]};
      out.push(n);
      if((role==='AXWebArea'&&stopAtWeb)||['AXImage','AXStaticText','AXTextArea','AXTextField','AXLink','AXButton','AXPopUpButton'].includes(role))return;
      for(const child of children(item))visit(child,depth+1,n);
    }
    visit(el,0);
    return out;
  }
  function within(node,ancestor){
    for(let n=node;n;n=n.parent)if(n===ancestor)return true;
    return false;
  }
  function has(node,re){return node.classes.some(s=>re.test(s));}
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
    const bars=rows.filter(n=>has(n,/^guidance-input-actions$/));
    const stopping=bars.length===1?rows.filter(n=>within(n,bars[0])&&
      (has(n,/^break-btn-/)||n.role==='AXButton'&&/^(停止|停止生成|停止任务|中止任务|Stop|Stop generating)$/i.test(label(n.el)))):[];
    const value=editor?val(editor,'AXValue'):null;
    const draft=typeof value==='string'&&value.length>0&&!/^发消息或创建任务\.\.\.\s*\/ 使用技能 @ 添加资料\s*$/.test(value);
    const ready=!!editor&&create.length===1;
    const status={pid:pid,signedIn:signedIn,trialLabel:!!signedIn&&/\s(免费体验|Trial)$/i.test(account[0].name),
      ready:ready,busy:!!stopping.length,draft:!!draft||!!send.length,
      blank:!chat.id,hasSend:!!send.length,dialogs:rows.some(n=>['AXDialog','AXSheet'].includes(n.role))};
    return {rows,chat,pid,editor,value,create,send,stopping,account,status,bars};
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
      if(m&&!/^(creation|workbench|skills|drive|cron-jobs|local_.*)$/.test(m[1]))
        found.push({id:m[1],el:n.el});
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
  // Only the virtual message list contains chat turns. Other lists on the
  // same screen include private titles, suggestions and navigation.
  function transcript(v){
    const lists=v.rows.filter(n=>has(n,/^message-list-/));
    if(lists.length!==1)return null;
    const boxes=v.rows.filter(n=>has(n,/^list_items$/)&&within(n,lists[0]));
    if(boxes.length!==1)return null;
    const rows=v.rows.filter(n=>n.parent===boxes[0]&&has(n,/^v_list_row$/));
    const items=[];
    let top=false,bottom=false,done=false,stopped=false;
    for(const row of rows){
      const parts=v.rows.filter(n=>n!==row&&within(n,row));
      const body=parts[0];
      // An interrupted turn can leave a childless slot pinned below the
      // virtual viewport, even while its user message is offscreen.
      if(!body)continue;
      if(has(body,/^v_list_top_indicator-/)){top=true;continue;}
      if(has(body,/^v_list_bottom_indicator-/)){bottom=true;continue;}
      const assistant=has(body,/^grid$/)&&has(body,/^grid-cols-/);
      if(!assistant&&!has(body,/^container-/))abort('incomplete');
      const chunks=[];
      done=false;
      stopped=false;
      for(const n of parts){
        if(n.role==='AXButton'){
          const name=label(n.el);
          if(/^(允许|拒绝|授权|同意|确认执行|Allow|Deny)$/.test(name))abort('approval');
          if(/^(朗读|复制回答|重新生成|消耗\s*\d|Read aloud|Regenerate)/.test(name))done=true;
        }
        if(n.role==='AXStaticText'){
          const part=text(n);
          if(assistant&&/^(已停止生成|已停止|已中断|任务已停止|已终止|内容生成已停止|Stopped)$/.test(part.trim()))stopped=true;
          if(within(n,body)&&part)chunks.push(part);
        }else if(n.role==='AXLink'&&within(n,body)){
          const name=label(n.el);
          if(name)chunks.push(name);
        }
      }
      const content=chunks.join('\n');
      if(!content&&!assistant)abort('incomplete');
      const lines=parts.filter(n=>n.role==='AXStaticText'&&within(n,body));
      items.push({role:assistant?'assistant':'user',text:content,
        first:lines.length?lines[0].el:row.el,last:lines.length?lines[lines.length-1].el:row.el});
    }
    return {items,top,bottom,done,stopped};
  }
  function page(v){
    idle(v);
    if(!op.target||v.chat.id!==op.target)abort('changed');
    const t=transcript(v);
    if(!t||!t.items.length)return {waiting:true};
    if(t.items.some(x=>!x.text))abort('incomplete');
    const items=t.items.map(x=>({role:x.role,text:x.text}));
    if(op.scroll){
      const direction=op.scroll==='up'?'up':'down';
      const first=direction==='up';
      // The virtual list mounts both indicators even when real rows are
      // missing. Always move the edge and verify the next snapshot.
      const edge=first?t.items[0]:t.items[t.items.length-1];
      if($.AXUIElementPerformAction(first?edge.first:edge.last,$('AXScrollToVisible'))!==0)abort('incomplete');
    }
    return {items,top:t.top,bottom:t.bottom};
  }
  function latest(v,t){
    const users=t.items.filter(x=>x.role==='user');
    if(!t.bottom||!users.length)return undefined;
    const match=users.filter(x=>x.text.trim()===op.text.trim());
    if(!match.length||t.top&&match.length<=op.prior)return undefined;
    if(users[users.length-1]!==match[match.length-1]||t.top&&match.length!==op.prior+1)abort('changed');
    const last=t.items[t.items.length-1];
    if(last.role==='user')return null;
    if(t.stopped)return null;
    return t.done&&!v.status.busy?last.text:null;
  }
  // Never infer a conversation from arbitrary static text outside this list.
  function run(){
    const v=view();
    if(op.action==='status')return Object.assign({},v.status,{stamp:stamp(v),current:v.chat.id});
    verify(v);
    if(op.action==='list')return {ids:links(v).map(r=>r.id),current:v.chat.id};
    if(op.action==='history')return page(v);
    if(op.action==='open'){
      idle(v);
      if(v.chat.id!==op.before)abort('changed');
      if(v.chat.id!==op.target)press(op.target===null?v.create:links(v).filter(r=>r.id===op.target));
      return {ok:true};
    }
    if(op.action==='prepare'){
      idle(v);
      if(v.chat.id!==op.target)abort('changed');
      const t=transcript(v);
      if(v.chat.id&&(!t||!t.bottom))abort('incomplete');
      const prior=t?t.items.filter(x=>x.role==='user'&&x.text.trim()===op.text.trim()).length:0;
      setDraft(v,op.text);
      return {prior:prior};
    }
    if(op.action==='submit'||op.action==='clear'){
      if(v.status.busy||v.chat.id!==op.target||v.value!==op.text)abort('changed');
      if(op.action==='submit'&&v.bars.length&&
        (v.bars.length!==1||v.send.length!==1||!v.rows.some(n=>n.el===v.send[0].el&&within(n,v.bars[0]))))abort('changed');
      if(op.action==='clear')setDraft(v,'');else press(v.send);
      return {ok:true};
    }
    if(op.action==='reply'||op.action==='stop'){
      if(op.target!==null&&v.chat.id!==op.target)abort('changed');
      if(!v.chat.id||/^local_/.test(v.chat.id))return {waiting:true};
      const t=transcript(v);
      if(!t)return {waiting:true};
      const answer=latest(v,t);
      if(answer===undefined)return {waiting:true};
      if(op.action==='stop'){
        if(!t.bottom||v.status.draft||v.bars.length!==1)abort('changed');
        if(v.status.busy){
          if(v.stopping.length!==1)abort('ambiguous');
          press(v.stopping);
          return {id:v.chat.id,pressed:true};
        }
      }
      return {id:v.chat.id,answer:v.status.busy?null:answer,busy:v.status.busy,stopped:t.stopped};
    }
    abort('unsupported');
  }
  try{return JSON.stringify(run());}
  catch(e){return JSON.stringify({reason:e.reason||'uiUnavailable'});}
}
