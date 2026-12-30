// Local opt-in integration test for the production desktop bridge. The host
// must already have Accessibility permission. Never submit or switch tasks.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {randomUUID} from 'node:crypto';
import {readFileSync} from 'node:fs';
import {setTimeout as delay} from 'node:timers/promises';
import {runInNewContext} from 'node:vm';
import {macDoubaoDriver, createDoubaoDesktop} from '../bridge/doubao-desktop.mjs';

assert.equal(process.argv[2], '--check-empty-draft');
const bundle = '/Applications/DoubaoWork.app';
execFileSync('/usr/bin/codesign', ['--verify',
  '-R=anchor apple generic and identifier "com.work.pc.doubao" and certificate leaf[subject.OU] = "96L78H6LMH"', bundle]);
const source = readFileSync(new URL('../bridge/doubao-mac.js', import.meta.url), 'utf8');
const driver = macDoubaoDriver(runInNewContext(source + '\ndoubaoMac'), bundle, false);
const draft = 'ACP_LOCAL_DRAFT_' + randomUUID();
let id, seenSend = false, cleared = false;
const fail = (message,code) => Object.assign(new Error(message), {code});
const acp = createDoubaoDesktop(async op => {
  if (op.action === 'status') return driver(op);
  if (!['prepare','clear'].includes(op.action) || op.target !== null || op.text !== draft) {
    throw Error('Only an empty view and a reversible draft are allowed');
  }
  const result = await driver(op);
  if (op.action === 'prepare') {
    // Cancel even if checking the Send button fails.
    await acp.request('session/cancel', {sessionId:id});
    for (let n=0; n<5; n++) {
      await delay(150);
      const s = await driver({action:'status'}).catch(()=>({}));
      if (s.blank && s.hasSend && s.draft) {seenSend=true;break;}
    }
  }
  if (op.action === 'clear') cleared = result.ok === true;
  return result;
}, process.cwd(), {
  workspace:x=>x, textOnly:blocks=>blocks[0].text, output:()=>assert.fail(),
  fail, invalid:()=>fail('Invalid input'), unsupported:()=>fail('Unsupported'),
  busy:()=>fail('Desktop busy'), randomUUID, delay,
});
const {desktop} = (await acp.request('initialize',{}))._meta;
assert.ok(desktop.ready && desktop.signedIn && desktop.blank && !desktop.hasDraft && !desktop.busy);
id = (await acp.request('session/new',{cwd:process.cwd()})).sessionId;
const result = await acp.request('session/prompt', {sessionId:id, prompt:[{type:'text',text:draft}]});
assert.equal(result.stopReason,'cancelled');
await acp.request('session/close',{sessionId:id});
await delay(250);
const after = await driver({action:'status'});
assert.ok(cleared && after.blank && !after.draft && !after.hasSend, 'Check the unsent test draft');
assert.ok(seenSend, 'The desktop did not offer to send the draft');
console.log('Native draft, send control, pre-submit cancellation and cleanup OK. Submissions: 0.');
