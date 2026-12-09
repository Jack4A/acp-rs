"""Before/after/reference ACP bindings using the unchanged workload drivers."""
import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import platform
import random
import signal
import statistics
import subprocess
import tempfile
import threading

from market.run import ROOT, TS_ROOT, PY_ROOT, artifact_name, digest, percentile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--smoke', action='store_true')
    parser.add_argument('--samples', type=int, default=8)
    parser.add_argument('--warmups', type=int, default=2)
    parser.add_argument('--output', type=Path)
    args = parser.parse_args()
    assert args.samples > 0 and args.warmups >= 0
    base = ROOT / 'test-results/binding-optimization'
    before = base / 'before'
    python = ROOT / 'test-results/sdk-performance/python/bin/python'
    peer = ROOT / 'target/release/examples/bench_peer'
    output = (args.output or base / ('smoke.json' if args.smoke else 'paired.json')).resolve()
    output.parent.mkdir(parents=True, exist_ok=True)
    raw_dir = output.with_suffix('')
    raw_dir.mkdir(exist_ok=True)
    clients = {}
    for language in ['node', 'python']:
        for variant in ['before', 'after', 'official']:
            mode = f'official-{language}' if variant == 'official' else f'ours-{language}'
            command = (['node', str(ROOT / 'benchmarks/acp/client.mjs'), mode] if language == 'node' else
                       [str(python), str(ROOT / 'benchmarks/acp/client.py'), mode])
            extra = {}
            if language == 'node' and variant != 'official':
                extra['BENCH_NODE_SDK_URL'] = ((before / 'npm/index.mjs') if variant == 'before' else TS_ROOT / 'npm/index.mjs').as_uri()
            if language == 'python' and variant == 'before':
                extra['PYTHONPATH'] = str(before / 'python')
            clients[f'{variant}-{language}'] = (command, mode, extra)
    sources = [ROOT / 'src/lib.rs', ROOT / 'bindings/common/src/lib.rs', TS_ROOT / 'src/lib.rs',
               PY_ROOT / 'src/lib.rs', TS_ROOT / 'npm/index.cjs', PY_ROOT / 'python/acp_rs/__init__.py',
               ROOT / 'benchmarks/acp/client.mjs', ROOT / 'benchmarks/acp/client.py',
               ROOT / 'examples/bench_peer.rs', Path(__file__), ROOT / 'Cargo.lock',
               ROOT / 'benchmarks/acp/package-lock.json', ROOT / 'benchmarks/acp/requirements.txt']
    artifacts = [*before.rglob('*.node'), *before.rglob('*.so'), *before.rglob('*.py'), *before.rglob('*.cjs'), *before.rglob('*.mjs'),
                 * (TS_ROOT / 'npm/native').rglob('*.node'),
                 * (ROOT / 'test-results/sdk-performance/python/lib').rglob('acp_rs/*.so'),
                 ROOT / 'test-results/sdk-performance/python/lib/python3.12/site-packages/acp_rs/__init__.py', peer]
    report = {
        'status': 'running', 'started_at': datetime.now(timezone.utc).isoformat(), 'baseline_commit': '8003e69',
        'versions': {'ours': '0.1.0', 'official_node': '2.7.0', 'official_python': '1.0.0'},
        'machine': {'platform': platform.platform(), 'cpu': subprocess.check_output(['sysctl', '-n', 'machdep.cpu.brand_string'], text=True).strip(),
                    'cores': os.cpu_count(), 'memory_bytes': int(subprocess.check_output(['sysctl', '-n', 'hw.memsize'], text=True)),
                    'node': subprocess.check_output(['node', '--version'], text=True).strip(),
                    'python': subprocess.check_output([str(python), '--version'], text=True).strip(), 'load_at_start': os.getloadavg()},
        'method': {'samples': args.samples, 'warmup_groups': args.warmups, 'tokio_workers': 2,
                   'order': 'seed 816 shuffled, rotated/reversed each group; clients run sequentially',
                   'metrics': 'same drivers, 64-byte text notifications, exact per-turn count/byte/end_turn checks; prompt-only monotonic wall/self CPU; client peak RSS',
                   'workload': 'roundtrip 5000x1x1; streaming 500x128x1; concurrent10 100x16x10 (rounds/chunks/sessions)',
                   'limits': 'fixed local ACP peer, no model calls, not complete conformance or agent end-to-end speed; runtime/harness included; no CPU isolation'},
        'source_sha256': {artifact_name(p): digest(p) for p in sources},
        'artifact_sha256': {artifact_name(p): digest(p) for p in sorted(set(artifacts))},
        'runs': [], 'summary': {},
    }

    def save():
        output.write_text(json.dumps(report, indent=2) + '\n')

    save()  # Record all definitions and baseline/new artifact hashes before work.
    scenarios = [('roundtrip', 5000, 1, 1), ('streaming', 500, 128, 1), ('concurrent10', 100, 16, 10)]
    if args.smoke:
        scenarios = [('smoke', 5, 4, 2)]
    try:
        for scenario, rounds, chunks, sessions in scenarios:
            order = list(clients)
            random.Random(816).shuffle(order)
            for group in range(args.warmups + args.samples):
                rotated = order[group % len(order):] + order[:group % len(order)]
                if group % 2:
                    rotated.reverse()
                for label in rotated:
                    command, mode, extra = clients[label]
                    path = raw_dir / f'{scenario}-{group:02}-{label}.json'
                    errors = path.with_suffix('.stderr')
                    with tempfile.TemporaryDirectory(prefix='acp-bindings-') as cwd:
                        env = dict(os.environ, TOKIO_WORKER_THREADS='2', BENCH_CWD=cwd, BENCH_AGENT_ARGS='[]')
                        for key in ['BENCH_REAL', 'BENCH_NODE_SDK_URL', 'PYTHONPATH']:
                            env.pop(key, None)
                        env.update(extra)
                        with path.open('w') as stdout, errors.open('w') as stderr:
                            p = subprocess.Popen(command + list(map(str, [rounds, chunks, sessions, peer])),
                                                 cwd=ROOT, env=env, stdout=stdout, stderr=stderr, start_new_session=True)
                            expired = threading.Event()

                            def timeout():
                                expired.set()
                                try:
                                    os.killpg(p.pid, signal.SIGKILL)
                                except ProcessLookupError:
                                    pass

                            timer = threading.Timer(120, timeout)
                            timer.start()
                            try:
                                code = p.wait()
                            finally:
                                timer.cancel()
                        assert code == 0 and not expired.is_set(), f'{label}: {code}: {errors.read_text()[-2000:]}'
                    row = json.loads(path.read_text())
                    turns = row.pop('turns')
                    assert row['client'] == mode and len(turns) == rounds * sessions
                    assert len({(t['session'], t['round']) for t in turns}) == len(turns)
                    assert row['events'] == rounds * chunks * sessions and row['bytes'] == row['events'] * 64
                    assert all(t['passed'] and t['first_text_ms'] is not None and t['events'] == chunks and t['bytes'] == chunks * 64 for t in turns)
                    row.update(variant=label, scenario=scenario, group=group, warmup=group < args.warmups,
                               raw_path=str(path.relative_to(ROOT)), raw_sha256=digest(path),
                               turn_p50_ms=statistics.median(t['elapsed_ms'] for t in turns),
                               turn_p95_ms=percentile([t['elapsed_ms'] for t in turns], .95),
                               ttft_p50_ms=statistics.median(t['first_text_ms'] for t in turns))
                    report['runs'].append(row)
                    save()
                    print(f'{scenario}-{group:02}-{label}: {row["prompt_wall_ms"]:.2f} ms, passed', flush=True)
            for label in clients:
                rows = [r for r in report['runs'] if r['scenario'] == scenario and r['variant'] == label and not r['warmup']]
                report['summary'][f'{scenario}/{label}'] = {key: dict(median=statistics.median(r[key] for r in rows),
                    min=min(r[key] for r in rows), max=max(r[key] for r in rows)) for key in
                    ['prompt_wall_ms', 'prompt_cpu_ms', 'peak_client_rss_mib', 'initialization_ms', 'turn_p50_ms', 'turn_p95_ms', 'ttft_p50_ms']}
            save()
        report['status'] = 'complete'
    except BaseException as error:
        report.update(status='failed', error=repr(error))
        raise
    finally:
        report['finished_at'] = datetime.now(timezone.utc).isoformat()
        save()


if __name__ == '__main__':
    main()
