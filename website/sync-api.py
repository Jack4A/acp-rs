"""Extract the application-facing API from a local acp-rs checkout."""
import argparse
import ast
import json
from pathlib import Path
import re

parser=argparse.ArgumentParser()
parser.add_argument('--sdk',type=Path,required=True,help='acp-rs checkout')
parser.add_argument('--ts',type=Path,help='acp-ts checkout (default: sibling acp-ts)')
parser.add_argument('--py',type=Path,help='acp-py checkout (default: sibling acp-py)')
args=parser.parse_args()
root=args.sdk.resolve()
ts_root=(args.ts or root.parent/'acp-ts').resolve()
py_root=(args.py or root.parent/'acp-py').resolve()
languages={'rust':[],'node':[],'python':[]}

def topic(cls,name):
    n=name.replace('_','').lower()
    if cls=='Turn' and n=='control': return 'rust-advanced'
    if cls=='TurnControl' and n in ('id','state','isfinished','result'): return 'rust-advanced'
    if cls=='Command': return 'rust-advanced'
    if cls in ('Model','Provider'): return 'providers'
    if cls=='AgentKind': return 'install' if n in ('install','installoffline','builder','id','name') else 'rust-advanced'
    if cls=='InteractionKind' or cls=='InteractionEvent' or cls=='InteractionEvents': return 'interactions'
    if cls=='LifecycleEvents' or n=='lifecycle': return 'lifecycle'
    if cls in ('Hooks','ToolHooks') or n in (
        'beforeprompt','beforetool','aftertool','toolhooks','workerhook','toollimits','redacttools','ontool','ontoolfallible',
        'toolhooklimits','hookstats','promptwithtools','startblockswithtools',
        'enqueueblockswithtools','startwithtools','enqueuewithtools','toolcalls',
    ): return 'streaming'
    if cls=='Event' or cls=='Events': return 'streaming'
    if cls=='TurnOutcome' or cls=='SdkError': return 'errors'
    if n in ('onpermission',): return 'permissions'
    if n in ('onelicitation','onquestion','allowurlelicitation'): return 'questions'
    if n in ('oninteraction','interactions','pendinginteractions','state'): return 'interactions'
    if n in ('authmethods','authentication','watchauthentication','authenticate'): return 'auth'
    if n in ('close','shutdown','closed','isclosed','aenter','aexit','asyncdispose'): return 'lifecycle'
    if n in ('resume','resumewith','resumewithoptions','listsessions'): return 'resume'
    if n in ('startblocks','promptblocks','enqueueblocks','promptwith'): return 'input'
    if n in ('enqueue','queue','clearqueue'): return 'queue'
    if n in ('cancel','cancelall','return'): return 'cancel'
    if n in ('start','next','nextevent','trynextevent','aiter','anext','isfinished','result'): return 'streaming'
    if n=='steer': return 'steer'
    if n in ('compact',) or (cls=='Session' and n=='command'): return 'compact'
    if n in ('model','models','setmodel'): return 'models'
    if n in ('provider','addmodel'): return 'providers'
    if n in ('settings','config','modes','setconfig','setmode','setthinkingeffort','setapprovalmode','thinkingeffort','mode','approvalmode'): return 'settings'
    if n in ('events','plan','usage','commands'): return 'streaming'
    if n in ('offline','prepare','install','installoffline','available'): return 'install'
    if n in ('session','sessionwith','prompt','id'): return 'sessions' if cls!='Turn' else 'streaming'
    if n=='capabilities': return 'capabilities'
    if n=='stderr': return 'auth'
    if n in ('new','spawn','codex','claude','opencode','gemini','qwen','kimi','copilot','cursor','command','args','arg','env','executable','info'): return 'agents'
    raise ValueError(f'Unmapped public API {cls}.{name}')

def add(lang,cls,name,signature,path,line):
    item={'class':cls,'name':name,'signature':signature,'page':topic(cls,name),'source':path,'line':line}
    if not any(x['class']==cls and x['name']==name for x in languages[lang]): languages[lang].append(item)

source=(ts_root/'npm/index.d.ts').read_text(); cls=None
for line,text in enumerate(source.splitlines(),1):
    function=re.match(r'export function (\w+)\(',text)
    if function:
        add('node','@jack4a/acp-ts',function[1],text.removeprefix('export function ').rstrip(';'),'npm/index.d.ts',line)
        continue
    m=re.match(r'export class (\w+)',text)
    if text=='export interface Hooks {': cls='Hooks';continue
    if m: cls=m[1];continue
    if text=='}': cls=None
    if not cls or 'private constructor' in text: continue
    m=re.match(r'  (?:static |readonly )?(\w+)\??\s*[:(]',text)
    if m: add('node',cls,m[1],text.strip().rstrip(';'),'npm/index.d.ts',line)
    if '[Symbol.asyncDispose]' in text: add('node',cls,'asyncDispose',text.strip().rstrip(';'),'npm/index.d.ts',line)

for path, public in [('python/acp_py/__init__.py', ('Agent','Session','Turn','SdkError')),
                     ('python/acp_py/_types.py', ('Hooks',))]:
    tree=ast.parse((py_root/path).read_text())
    for node in tree.body:
        if not isinstance(node,ast.ClassDef) or node.name not in public: continue
        for method in node.body:
            if not isinstance(method,(ast.FunctionDef,ast.AsyncFunctionDef)): continue
            if method.name.startswith('_') and method.name not in ('__aenter__','__aexit__','__aiter__','__anext__'): continue
            name=method.name; prop=any(isinstance(d,ast.Name) and d.id=='property' for d in method.decorator_list)
            signature=name if prop else ('async ' if isinstance(method,ast.AsyncFunctionDef) else '')+name+'('+ast.unparse(method.args)+')'
            if len(signature)>170: signature=signature[:167]+'…'
            add('python',node.name,name,signature,path,method.lineno)

classes={'ToolHooks','LifecycleEvents','Command','AgentBuilder','Agent','SessionOptions','Session','Turn','TurnControl','Event','TurnOutcome','Events','AgentKind','Model','Provider','InteractionKind','InteractionEvent','InteractionEvents'}
for path in ['src/lib.rs','src/tools.rs','src/tool_control.rs','src/setup.rs','src/models.rs','src/settings.rs','src/presets.rs','src/authentication.rs','src/interaction.rs','src/lifecycle.rs']:
    original=(root/path).read_text()
    clean=re.sub(r'"(?:\\.|[^"\\])*"|//[^\n]*|/\*[\s\S]*?\*/',lambda m:' '*len(m[0]),original)
    for impl in re.finditer(r'impl\s+(\w+)\s*\{',clean):
        cls=impl[1]
        if cls not in classes: continue
        start=impl.end();depth=1;end=start
        while depth:
            depth+=(clean[end]=='{')-(clean[end]=='}');end+=1
        body=clean[start:end-1]
        for method in re.finditer(r'pub\s+(async\s+)?fn\s+(\w+)',body):
            position=start+method.start();line=original.count('\n',0,position)+1
            name=method[2];signature=('async ' if method[1] else '')+name+'(...)'
            add('rust',cls,name,signature,path,line)
for lang in languages: languages[lang].sort(key=lambda x:(x['class'],x['line']))
Path(__file__).with_name('api-index.json').write_text(json.dumps(languages,ensure_ascii=False,indent=2)+'\n')
print({lang:len(items) for lang,items in languages.items()})
