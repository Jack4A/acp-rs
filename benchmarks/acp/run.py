"""Paired ACP SDK measurements. The product SDK never depends on reference SDKs."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import random
import signal
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
from market.run import TS_ROOT, PY_ROOT, artifact_name
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--real', action='store_true', help='Explicitly invoke the configured real OpenCode provider')
parser.add_argument('--samples', type=int, default=8)
parser.add_argument('--warmups', type=int, default=2)
parser.add_argument('--output', type=Path)
parser.add_argument('--smoke', action='store_true')
args = parser.parse_args()
assert args.samples > 0 and args.warmups >= 0
base = ROOT / 'test-results/sdk-performance'
python = base / 'python/bin/python'
commands = {
    'ours-rust': [str(ROOT / 'target/release/examples/bench_languages')],
    'official-rust': [str(base / 'official-target/release/acp-official-bench')],
    'ours-node': ['node', str(ROOT / 'benchmarks/acp/client.mjs'), 'ours-node'],
    'official-node': ['node', str(ROOT / 'benchmarks/acp/client.mjs'), 'official-node'],
    'ours-python': [str(python), str(ROOT / 'benchmarks/acp/client.py'), 'ours-python'],
    'official-python': [str(python), str(ROOT / 'benchmarks/acp/client.py'), 'official-python'],
}
output = args.output or base / ('real.json' if args.real else 'protocol.json')
output.parent.mkdir(parents=True, exist_ok=True)
scenarios = [('roundtrip', 5000, 1, 1), ('streaming', 500, 128, 1), ('concurrent10', 100, 16, 10)]
if args.smoke:
    scenarios = [('smoke', 5, 4, 2)]
if args.real:
    assert not args.smoke
    scenarios = [('opencode-real', 2, 0, 1)]
    executable = os.environ.get('OPENCODE_PATH', str(Path.home() / '.opencode/bin/opencode'))
else:
    executable = str(ROOT / 'target/release/examples/bench_peer')
environment = dict(os.environ, TOKIO_WORKER_THREADS='2', BENCH_AGENT_ARGS=json.dumps(['acp'] if args.real else []),
                   BENCH_NODE_SDK_URL=(TS_ROOT / 'npm/index.mjs').as_uri())
if args.real:
    environment['BENCH_REAL'] = '1'
    # Keep authentication/provider configuration native. Do not copy credentials.
    environment['OPENCODE_CONFIG_CONTENT'] = json.dumps({'permission': {'*': 'deny'}})
else:
    environment.pop('BENCH_REAL', None)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def percentile(values, p):
    values = sorted(values)
    return values[max(0, math.ceil(len(values) * p) - 1)]


def tree(root, known):
    data = subprocess.check_output(['ps', '-axo', 'pid=,ppid=,rss='], text=True)
    rows = [tuple(map(int, line.split())) for line in data.splitlines()]
    selected = {root} | known
    while True:
        expanded = selected | {pid for pid, parent, rss in rows if parent in selected}
        if selected == expanded:
            break
        selected = expanded
    live = [(pid, rss) for pid, parent, rss in rows if pid in selected]
    return selected, sum(rss for pid, rss in live) / 1024, len(live)


report = {
    'status': 'running', 'client_date': '2026-11-16', 'started_at': datetime.now(timezone.utc).isoformat(),
    'git_commit': subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip(),
    'versions': {'ours': '0.1.0', 'official_rust': '5.3.0', 'official_node': '2.7.0', 'official_python': '1.0.0'},
    'machine': {'platform': platform.platform(), 'cpu': subprocess.check_output(['sysctl', '-n', 'machdep.cpu.brand_string'], text=True).strip(),
                'cores': os.cpu_count(), 'memory_bytes': int(subprocess.check_output(['sysctl', '-n', 'hw.memsize'], text=True)),
                'node': subprocess.check_output(['node', '--version'], text=True).strip(),
                'python': subprocess.check_output([str(python), '--version'], text=True).strip(),
                'rust': subprocess.check_output(['rustc', '--version'], text=True).strip(), 'load_at_start': os.getloadavg()},
    'method': {'real_agent': args.real, 'same_executable': executable,
               'tokio_workers': 2, 'samples': args.samples, 'warmup_groups': args.warmups,
               'order': 'seeded shuffled, rotated/reversed by group; tests run sequentially, never against each other',
               'reference_api': 'official typed notification callbacks + prompt requests; no artificial polling or added application event queue',
               'metrics': 'prompt-only monotonic wall and self CPU; process-lifetime client peak RSS; import and agent/session initialization separate; output serialization outside timed prompt interval',
               'real_process_tree': 'sampled aggregate RSS every ~100ms; includes runtime, shared pages may be double counted; no PSS or hardware limit claim',
               'validation': 'every text event and byte count per session/turn; real tests check unique memory code and nontrivial second answer',
               'limits': 'fixed-source protocol throughput is not model speed/quality; real LLM timing includes remote jitter and output-length variation; RSS includes interpreter and excludes descendants except explicit tree metric'},
    'source_sha256': {artifact_name(p): digest(p) for p in [
        *sorted((ROOT / 'src').rglob('*.rs')), *sorted((ROOT / 'bindings').rglob('*.rs')),
        TS_ROOT / 'src/lib.rs', TS_ROOT / 'npm/index.cjs',
        PY_ROOT / 'src/lib.rs', PY_ROOT / 'python/acp_rs/__init__.py', PY_ROOT / 'python/acp_rs/_types.py',
        ROOT / 'benchmarks/acp/requirements.txt', ROOT / 'Cargo.lock', ROOT / 'examples/bench_languages.rs', ROOT / 'examples/support/benchmark.rs', ROOT / 'examples/bench_peer.rs',
        *sorted((ROOT / 'benchmarks/acp').glob('client.*')), ROOT / 'benchmarks/acp/run.py',
        ROOT / 'benchmarks/acp/official-rust/src/main.rs', ROOT / 'benchmarks/acp/official-rust/Cargo.lock', ROOT / 'benchmarks/acp/package-lock.json']},
    'binary_sha256': {k: digest(Path(cmd[0])) for k, cmd in commands.items() if k.endswith('rust')},
    'runtime_libraries_sha256': {artifact_name(p): digest(p) for p in [*sorted((TS_ROOT / 'npm/native').rglob('*.node')), *sorted((base / 'python/lib').rglob('_native*.so'))]},
    'runs': [], 'summary': {},
}
if args.real:
    report['opencode_version'] = subprocess.check_output([executable, '--version'], text=True).strip()
    report['real_request_budget'] = (args.samples + args.warmups) * len(commands) * 2
else:
    report['peer_sha256'] = digest(Path(executable))


def save():
    output.write_text(json.dumps(report, indent=2) + '\n')


def run(client, rounds, chunks, sessions, env):
    command = commands[client] + list(map(str, [rounds, chunks, sessions, executable]))
    start = time.perf_counter()
    timeout = 150 if args.real else 60
    # File outputs avoid pipe backpressure distorting process-lifetime timing.
    with tempfile.TemporaryFile(mode='w+') as stdout, tempfile.TemporaryFile(mode='w+') as stderr:
        p = subprocess.Popen(command, cwd=ROOT, env=env, stdout=stdout, stderr=stderr, start_new_session=True)
        owned, peak_rss, peak_processes, samples = set(), 0, 0, 0
        try:
            if args.real:
                while p.poll() is None:
                    owned, rss, processes = tree(p.pid, owned)
                    peak_rss, peak_processes = max(peak_rss, rss), max(peak_processes, processes)
                    samples += 1
                    if time.perf_counter() - start > timeout:
                        raise TimeoutError(f'{client} exceeded {timeout}s')
                    time.sleep(.1)
            else:
                p.wait(timeout=timeout)
        except BaseException:
            # Only the dedicated benchmark process group and observed descendants.
            for pid in owned:
                try:
                    os.kill(pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            p.wait()
            raise
        elapsed = (time.perf_counter() - start) * 1000
        stdout.seek(0); stderr.seek(0)
        raw, errors = stdout.read(), stderr.read()
    if p.returncode:
        raise RuntimeError(f'{client} exited {p.returncode}: {errors[-2000:]}')
    row = json.loads(raw)
    assert row['client'] == client and len(row['turns']) == rounds * sessions
    assert all(turn['passed'] and turn['first_text_ms'] is not None for turn in row['turns'])
    if not args.real:
        assert row['events'] == rounds * sessions * chunks and row['bytes'] == row['events'] * 64
    row.update(process_wall_ms=elapsed, stderr_bytes=len(errors.encode()))
    if args.real:
        row.update(tree_peak_rss_mib=peak_rss, tree_peak_processes=peak_processes, tree_samples=samples)
    row['turn_p50_ms'] = statistics.median(t['elapsed_ms'] for t in row['turns'])
    row['turn_p95_ms'] = percentile([t['elapsed_ms'] for t in row['turns']], .95)
    row['ttft_p50_ms'] = statistics.median(t['first_text_ms'] for t in row['turns'])
    row['events_per_second'] = row['events'] * 1000 / row['prompt_wall_ms']
    return row


save()  # Persist versions/metric definitions/budget before starting any workload.
try:
    for scenario, rounds, chunks, sessions in scenarios:
        order = list(commands)
        random.Random(816).shuffle(order)
        for group in range(args.warmups + args.samples):
            rotated = order[group % len(order):] + order[:group % len(order)]
            if group % 2:
                rotated = list(reversed(rotated))
            for client in rotated:
                env = dict(environment, BENCH_NONCE=f'SDKPERF{group}')
                with tempfile.TemporaryDirectory(prefix='acp-sdk-bench-') as workspace:
                    env['BENCH_CWD'] = workspace
                    row = run(client, rounds, chunks, sessions, env)
                row.update(scenario=scenario, group=group, warmup=group < args.warmups)
                report['runs'].append(row)
                save()
                print(json.dumps({k: row[k] for k in ['scenario', 'group', 'client', 'prompt_wall_ms', 'prompt_cpu_ms', 'peak_client_rss_mib']}), flush=True)
        report['summary'][scenario] = {}
        for client in commands:
            rows = [r for r in report['runs'] if r['scenario'] == scenario and r['client'] == client and not r['warmup']]
            keys = ['initialization_ms', 'import_ms', 'prompt_wall_ms', 'prompt_cpu_ms', 'peak_client_rss_mib', 'turn_p50_ms', 'turn_p95_ms', 'ttft_p50_ms', 'events_per_second', 'process_wall_ms']
            if args.real:
                keys += ['tree_peak_rss_mib', 'bytes']
            summary = {k: statistics.median(r[k] for r in rows) for k in keys}
            summary['samples'] = len(rows)
            summary['prompt_wall_range_ms'] = [min(r['prompt_wall_ms'] for r in rows), max(r['prompt_wall_ms'] for r in rows)]
            if args.real:
                summary['by_round'] = {str(n): {k: statistics.median(t[k] for r in rows for t in r['turns'] if t['round'] == n)
                                               for k in ['elapsed_ms', 'first_text_ms', 'bytes']} for n in range(rounds)}
            report['summary'][scenario][client] = summary
        save()
    report['status'] = 'passed'
except BaseException as error:
    report['status'] = 'failed'
    report['error'] = str(error)
    raise
finally:
    report['finished_at'] = datetime.now(timezone.utc).isoformat()
    report['machine']['load_at_end'] = os.getloadavg()
    save()
    print('REPORT=' + str(output), flush=True)
