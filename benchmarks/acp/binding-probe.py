"""Count native event awaits, outside timing samples."""
import asyncio
import json
from pathlib import Path
from acp_rs import Agent


async def main():
    reads = events = size = 0

    class CountReads:
        def __init__(self, native):
            self.native = native

        def __getattr__(self, name):
            method = getattr(self.native, name)
            if name not in ('next_event', 'next_events'):
                return method
            def counted():
                nonlocal reads
                reads += 1
                return method()
            return counted

    async with await Agent.command(str(Path('target/release/examples/bench_peer').resolve())) as agent:
        session = await agent.session('/private/tmp')
        for _ in range(500):
            turn = await session.start('128')
            turn._native = CountReads(turn._native)
            count = 0
            async for event in turn:
                if event.text is not None:
                    count += 1
                    events += 1
                    size += len(event.text.encode())
            assert count == 128 and (await turn.result()).stop_reason == 'end_turn'
        assert size == events * 64
    print(json.dumps(dict(native_event_awaits=reads, events=events, bytes=size, rounds=500)))


asyncio.run(main())
