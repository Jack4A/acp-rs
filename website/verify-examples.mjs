// Compile examples against the current SDK. Never launch an Agent or model here.
import { mkdir, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { createRequire } from 'node:module';
import { spawnSync } from 'node:child_process';
import { pages } from './content.mjs';
const sdk=path.resolve(process.argv[2]||'.');
const tsSdk=path.resolve(process.argv[3]||'../acp-ts');
const output=path.resolve('website/.local/examples');await mkdir(output,{recursive:true});
const ts=createRequire(import.meta.url)(path.join(tsSdk,'node_modules/typescript'));
const rust=['#![allow(dead_code, unused_imports, unused_variables)]','use acp_rs::{Agent, Session};','use std::path::Path;'];
const nodeFiles=[], python=[];let count=0;
for(const page of pages) for(const section of page.sections) for(const block of section.blocks){
  if(block.type!=='code'||/^# 终端|^# 先在|^# 在你的/.test(block.samples.rust))continue;
  const id=page.id+'-'+section.id;
  if(block.full){ rust.push(`mod full_${count} {\n${block.samples.rust}\n}`); python.push(block.samples.python); }
  else {
    rust.push(`// ${id}\nasync fn example_${count}(agent: &Agent, session: &Session, cwd: &Path) -> acp_rs::Result<()> {\n${block.samples.rust}\nOk(())\n}`);
    python.push(`from acp_py import Agent, Session, SdkError\nasync def example(agent: Agent, session: Session, cwd: str):\n${block.samples.python.split('\n').map(line=>'    '+line).join('\n')}`);
  }
  const file=path.join(output,id+'.mts');
  const code=block.full?block.samples.node:`import { Agent, Session, SdkError } from "@jack4a/acp-ts";\nasync function example(agent: Agent, session: Session, cwd: string) {\n${block.samples.node}\n}`;
  await writeFile(file,code);nodeFiles.push(file);
  await writeFile(path.join(output,id+'.py'),python.at(-1));count++;
}
const ambient=path.join(output,'environment.d.ts');
await writeFile(ambient,`declare const process: { cwd(): string; stdout: {write(text: string): void}; env: Record<string,string|undefined> };\ndeclare module "node:fs/promises" {export function writeFile(path:string,data:string):Promise<void>;export function readFile(path:string,encoding:string):Promise<string>;}`);
const program=ts.createProgram([...nodeFiles,ambient],{target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.NodeNext,moduleResolution:ts.ModuleResolutionKind.NodeNext,strict:true,noEmit:true,skipLibCheck:false,lib:['lib.es2022.d.ts','lib.esnext.disposable.d.ts','lib.dom.d.ts'],baseUrl:tsSdk,paths:{'@jack4a/acp-ts':['npm/index.d.ts']},types:[]});
const diagnostics=ts.getPreEmitDiagnostics(program);
if(diagnostics.length){console.error(ts.formatDiagnosticsWithColorAndContext(diagnostics,{getCanonicalFileName:f=>f,getCurrentDirectory:()=>tsSdk,getNewLine:()=> '\n'}));process.exitCode=1;}
const rustRoot=path.join(output,'rust');await mkdir(path.join(rustRoot,'src'),{recursive:true});
await writeFile(path.join(rustRoot,'Cargo.toml'),`[package]\nname="acp-guide-examples"\nversion="0.0.0"\nedition="2024"\n[workspace]\n[dependencies]\nacp-rs={path=${JSON.stringify(sdk)}}\nserde_json="1"\ntokio={version="1",features=["macros","rt-multi-thread"]}\n`);
await writeFile(path.join(rustRoot,'src/lib.rs'),rust.join('\n'));
const syntax=spawnSync('python3',['-c',`import ast,pathlib\nfiles=list(pathlib.Path(${JSON.stringify(output)}).glob('*.py'))\nfor f in files: ast.parse(f.read_text(),filename=str(f))\nprint(f"Python: {len(files)} examples parsed")`],{stdio:'inherit'});if(syntax.status)process.exitCode=1;
console.log(JSON.stringify({examplesPerLanguage:count,typeScriptErrors:diagnostics.length,rustManifest:path.join(rustRoot,'Cargo.toml')}));
