"""Same protocol workload; import only the selected Python SDK."""
import asyncio
import json
import os
import resource
import sys
import time

mode, rounds, chunks, count, executable = sys.argv[1:]
rounds, chunks, count = map(int, (rounds, chunks, count))
args = json.loads(os.environ.get('BENCH_AGENT_ARGS', '[]'))
real = os.environ.get('BENCH_REAL') == '1'
nonce = os.environ.get('BENCH_NONCE', 'SDKPERF')
cwd = os.environ.get('BENCH_CWD', os.getcwd())
import_start = time.perf_counter()
if mode == 'ours-python':
    from acp_rs import Agent
else:
    import acp
    from acp.schema import TextContentBlock, RequestPermissionResponse
import_ms = (time.perf_counter() - import_start) * 1000


def prompt(index, round):
    if not real:
        return str(chunks)
    if round == 0:
        return f'Remember exactly {nonce}-{index} for this conversation. Reply exactly ACK {nonce}-{index}. Do not use tools.'
    return 'Recall the exact code I asked you to remember. Start with that code, then explain connection pooling in 60 English words. Do not use tools.'


class Sample:
    def __init__(self):
        self.start, self.first = time.perf_counter(), None
        self.events, self.bytes, self.text = 0, 0, ''

    def observe(self, text):
        if not text:
            return
        if self.first is None:
            self.first = (time.perf_counter() - self.start) * 1000
        self.events += 1
        self.bytes += len(text.encode())
        if real:
            self.text += text

    def finish(self, index, round):
        valid = (f'{nonce}-{index}' in self.text and (round == 0 or self.bytes >= 128)) if real else (self.events == chunks and self.bytes == chunks * 64)
        assert valid, f'invalid output: {self.events}/{self.bytes}'
        return {'session': index, 'round': round, 'elapsed_ms': (time.perf_counter() - self.start) * 1000,
                'first_text_ms': self.first, 'events': self.events, 'bytes': self.bytes, 'passed': valid}


def cpu():
    r = resource.getrusage(resource.RUSAGE_SELF)
    return (r.ru_utime + r.ru_stime) * 1000


def report(initialization, started, cpu_start, rows):
    usage = resource.getrusage(resource.RUSAGE_SELF)
    return {'client': mode, 'rounds': rounds, 'chunks': chunks, 'sessions': count, 'import_ms': import_ms,
            'initialization_ms': initialization, 'prompt_wall_ms': (time.perf_counter() - started) * 1000,
            'prompt_cpu_ms': cpu() - cpu_start,
            'peak_client_rss_mib': usage.ru_maxrss / (1048576 if sys.platform == 'darwin' else 1024),
            'events': sum(t['events'] for t in rows), 'bytes': sum(t['bytes'] for t in rows), 'turns': rows}


async def main():
    init = time.perf_counter()
    if mode == 'ours-python':
        async with await Agent.command(executable, args=args) as agent:
            sessions = [await agent.session(cwd) for _ in range(count)]
            initialization = (time.perf_counter() - init) * 1000
            started, cpu_start = time.perf_counter(), cpu()
            async def work(index, session):
                rows = []
                for round in range(rounds):
                    s = Sample()
                    turn = await session.start(prompt(index, round))
                    async for event in turn:
                        if event.text is not None:
                            s.observe(event.text)
                    assert (await turn.result()).stop_reason == 'end_turn'
                    rows.append(s.finish(index, round))
                return rows
            rows = [t for batch in await asyncio.gather(*(work(i, s) for i, s in enumerate(sessions))) for t in batch]
            result = report(initialization, started, cpu_start, rows)
    else:
        samples = {}
        class Client:
            async def session_update(self, session_id, update, **kwargs):
                s = samples.get(session_id)
                if s is not None and update.session_update == 'agent_message_chunk' and update.content.type == 'text':
                    s.observe(update.content.text)

            async def request_permission(self, **kwargs):
                return RequestPermissionResponse(outcome={'outcome': 'cancelled'})
        async with acp.spawn_agent_process(Client(), executable, *args, cwd=cwd, env=os.environ) as (conn, process):
            await conn.initialize(protocol_version=1)
            sessions = [(await conn.new_session(cwd=cwd)).session_id for _ in range(count)]
            initialization = (time.perf_counter() - init) * 1000
            started, cpu_start = time.perf_counter(), cpu()
            async def work(index, id):
                rows = []
                for round in range(rounds):
                    s = Sample()
                    samples[id] = s
                    result = await conn.prompt(session_id=id, prompt=[TextContentBlock(type='text', text=prompt(index, round))])
                    assert result.stop_reason == 'end_turn'
                    rows.append(s.finish(index, round))
                    del samples[id]
                return rows
            rows = [t for batch in await asyncio.gather(*(work(i, s) for i, s in enumerate(sessions))) for t in batch]
            result = report(initialization, started, cpu_start, rows)
    print(json.dumps(result))


if __name__ == '__main__':
    asyncio.run(main())
