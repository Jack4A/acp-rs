// Count native event awaits using the public stream; not a timing benchmark.
import assert from 'node:assert/strict';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
const { Agent } = await import(pathToFileURL(path.resolve(process.argv[2])));
const agent = await Agent.command(path.resolve('target/release/examples/bench_peer'));
let reads = 0, events = 0, bytes = 0;
try {
  const session = await agent.session('/private/tmp');
  for (let round = 0; round < 500; round++) {
    const turn = await session.start('128');
    turn._native = new Proxy(turn._native, { get(target, key) {
      const method = Reflect.get(target, key);
      if (key === 'nextEvent' || key === 'nextEvents') return (...args) => { reads++; return method.apply(target, args); };
      return typeof method === 'function' ? method.bind(target) : method;
    } });
    let count = 0;
    for await (const event of turn) if (event.text != null) {
      count++; events++; bytes += Buffer.byteLength(event.text);
    }
    assert.equal(count, 128);
    assert.equal((await turn.result()).stopReason, 'end_turn');
  }
  assert.equal(bytes, events * 64);
  console.log(JSON.stringify({ native_event_awaits: reads, events, bytes, rounds: 500 }));
} finally { await agent.shutdown(); }
