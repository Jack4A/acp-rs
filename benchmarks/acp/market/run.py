"""Local ACP client comparison: fixed source, strict event counts, no LLM calls."""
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
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[3]
TS_ROOT = Path(os.environ.get('ACP_TS_REPO', ROOT.parent / 'acp-ts')).resolve()
PY_ROOT = Path(os.environ.get('ACP_PY_REPO', ROOT.parent / 'acp-py')).resolve()
BASE = ROOT / 'test-results/sdk-performance'
MARKET = BASE / 'market'
HERE = Path(__file__).resolve().parent


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def artifact_name(path):
    for name, repository in [('acp-rs', ROOT), ('acp-ts', TS_ROOT), ('acp-py', PY_ROOT)]:
        try:
            relative = path.relative_to(repository)
        except ValueError:
            continue
        return str(relative) if name == 'acp-rs' else f'{name}/{relative}'
    return str(path)


def percentile(values, p):
    values = sorted(values)
    return values[max(0, math.ceil(len(values) * p) - 1)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--samples', type=int, default=8)
    parser.add_argument('--warmups', type=int, default=2)
    parser.add_argument('--smoke', action='store_true')
    parser.add_argument('--output', type=Path)
    parser.add_argument('--clients', help='Comma-separated subset; default: all installed clients')
    args = parser.parse_args()
    assert args.samples > 0 and args.warmups >= 0
    output = (args.output or MARKET / ('smoke.json' if args.smoke else 'results.json')).resolve()
    output.parent.mkdir(parents=True, exist_ok=True)
    raw_dir = output.parent / (output.stem + '-raw')
    raw_dir.mkdir(exist_ok=True)
    peer = ROOT / 'target/release/examples/bench_peer'
    python = BASE / 'python/bin/python'
    classpath = str(HERE / 'jvm/target/classes') + ':' + (MARKET / 'jvm-classpath.txt').read_text().strip()
    java = ['/usr/bin/java', '-Dorg.slf4j.simpleLogger.defaultLogLevel=off',
            '-Dbench.resources.library=' + str(MARKET / 'libbenchresources.dylib'), '-cp', classpath]
    commands = {
        'ours-rust': [str(ROOT / 'target/release/examples/bench_languages')],
        'official-rust': [str(BASE / 'official-target/release/acp-official-bench')],
        'ours-node': ['node', str(ROOT / 'benchmarks/acp/client.mjs'), 'ours-node'],
        'official-node': ['node', str(ROOT / 'benchmarks/acp/client.mjs'), 'official-node'],
        'ours-python': [str(python), str(ROOT / 'benchmarks/acp/client.py'), 'ours-python'],
        'official-python': [str(python), str(ROOT / 'benchmarks/acp/client.py'), 'official-python'],
        'go-coder': [str(MARKET / 'go-coder')],
        'go-caelis': [str(MARKET / 'go-caelis')],
        'java-jackson2': java + ['-Dacp.json.mapper.supplier=com.agentclientprotocol.sdk.json.JacksonAcpJsonMapperSupplier', '-Dbench.json=jackson2', 'bench.JavaBench'],
        'java-jackson3': java + ['-Dacp.json.mapper.supplier=com.agentclientprotocol.sdk.json.jackson3.Jackson3AcpJsonMapperSupplier', '-Dbench.json=jackson3', 'bench.JavaBench'],
        'kotlin': java + ['bench.KotlinBenchKt'],
    }
    if args.clients:
        selected = args.clients.split(',')
        commands = {name: commands[name] for name in selected}
    sources = [p for p in HERE.rglob('*') if p.is_file() and not any(
        component in ('target', '.build', '__pycache__') for component in p.relative_to(HERE).parts)]
    sources += [ROOT / 'examples/bench_peer.rs', ROOT / 'examples/bench_languages.rs',
                ROOT / 'examples/support/benchmark.rs', ROOT / 'benchmarks/acp/client.mjs',
                ROOT / 'benchmarks/acp/client.py', ROOT / 'benchmarks/acp/official-rust/src/main.rs',
                ROOT / 'benchmarks/acp/official-rust/Cargo.lock', ROOT / 'benchmarks/acp/package-lock.json',
                ROOT / 'benchmarks/acp/requirements.txt', ROOT / 'Cargo.lock']
    sources += list((ROOT / 'src').rglob('*.rs')) + list((ROOT / 'bindings').rglob('*.rs'))
    binaries = [peer, ROOT / 'target/release/examples/bench_languages',
                BASE / 'official-target/release/acp-official-bench', MARKET / 'go-coder', MARKET / 'go-caelis',
                MARKET / 'libbenchresources.dylib']
    binaries += list((HERE / 'jvm/target/classes').rglob('*.class'))
    binaries += [Path(p) for p in classpath.split(':') if p.endswith('.jar')]
    binaries += list((TS_ROOT / 'npm/native').rglob('*.node')) + list((BASE / 'python/lib').rglob('_native*.so'))
    report = {
        'status': 'running', 'started_at': datetime.now(timezone.utc).isoformat(),
        'git_commit': subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip(),
        'inventory': json.loads((HERE / 'inventory.json').read_text()),
        'machine': {'platform': platform.platform(), 'cpu': subprocess.check_output(['sysctl', '-n', 'machdep.cpu.brand_string'], text=True).strip(),
                    'cores': os.cpu_count(), 'memory_bytes': int(subprocess.check_output(['sysctl', '-n', 'hw.memsize'], text=True)),
                    'node': subprocess.check_output(['node', '--version'], text=True).strip(),
                    'python': subprocess.check_output([str(python), '--version'], text=True).strip(),
                    'rust': subprocess.check_output(['rustc', '--version'], text=True).strip(),
                    'go': subprocess.check_output(['go', 'version'], text=True).strip(),
                    'java': subprocess.run(['/usr/bin/java', '-version'], capture_output=True, text=True, check=True).stderr.strip(),
                    'load_at_start': os.getloadavg()},
        'method': {'samples': args.samples, 'warmup_groups': args.warmups, 'tokio_workers': 2, 'gomaxprocs': 2,
                   'order': 'seed 816 shuffled; rotated and reversed each group; sequential clients',
                   'workload': 'fixed common Rust ACP peer; 64 bytes/text notification; no remote or real model calls',
                   'validation': 'every turn: exact text event count, byte count, first text, end_turn',
                   'timing': 'client monotonic prompt-only wall; client self CPU; import/initialization separate; process lifetime measured with blocking wait',
                   'rss': 'getrusage(RUSAGE_SELF) process-lifetime peak at end of prompt interval; JVM via measurement-only JNI; includes runtime and harness, excludes peer',
                   'jvm': 'fresh JVM per run, defaults for GC/heap/threads; no JMH or claimed warmed steady state; last-quarter per-turn median also recorded',
                   'limits': 'SDK overhead benchmark, not full ACP conformance, model quality, or agent end-to-end speed; no CPU isolation'},
        'source_sha256': {str(p.relative_to(ROOT)): digest(p) for p in sorted(set(sources))},
        'binary_sha256': {artifact_name(p): digest(p) for p in sorted(set(binaries))},
        'runs': [], 'summary': {},
    }

    def save():
        output.write_text(json.dumps(report, indent=2) + '\n')

    scenarios = [('roundtrip', 5000, 1, 1), ('streaming', 500, 128, 1), ('concurrent10', 100, 16, 10)]
    if args.smoke:
        scenarios = [('smoke', 5, 4, 2)]
    save()  # Record definitions and versions before any measured workload.
    try:
        for scenario, rounds, chunks, sessions in scenarios:
            order = list(commands)
            random.Random(816).shuffle(order)
            for group in range(args.warmups + args.samples):
                rotated = order[group % len(order):] + order[:group % len(order)]
                if group % 2:
                    rotated.reverse()
                for client in rotated:
                    stem = f'{scenario}-{group:02}-{client}'
                    stdout_path, stderr_path = raw_dir / (stem + '.json'), raw_dir / (stem + '.stderr')
                    with tempfile.TemporaryDirectory(prefix='acp-market-') as cwd:
                        env = dict(os.environ, BENCH_CWD=cwd, TOKIO_WORKER_THREADS='2', GOMAXPROCS='2', BENCH_AGENT_ARGS='[]')
                        env.pop('BENCH_REAL', None)
                        with stdout_path.open('w') as stdout, stderr_path.open('w') as stderr:
                            start = time.perf_counter()
                            process = subprocess.Popen(commands[client] + list(map(str, [rounds, chunks, sessions, peer])),
                                                       cwd=ROOT, env=env, stdout=stdout, stderr=stderr, start_new_session=True)
                            expired = threading.Event()

                            def timeout():
                                expired.set()
                                try:
                                    os.killpg(process.pid, signal.SIGKILL)
                                except ProcessLookupError:
                                    pass

                            timer = threading.Timer(120, timeout)
                            timer.start()
                            try:
                                code = process.wait()
                            finally:
                                timer.cancel()
                            lifetime = (time.perf_counter() - start) * 1000
                        if code or expired.is_set():
                            raise RuntimeError(f'{stem}: exit {code}, timeout={expired.is_set()}: {stderr_path.read_text()[-2000:]}')
                    row = json.loads(stdout_path.read_text())
                    turns = row.pop('turns')
                    assert row['client'] == client and len(turns) == rounds * sessions
                    assert row['events'] == rounds * sessions * chunks and row['bytes'] == row['events'] * 64
                    assert all(t['passed'] and t['first_text_ms'] is not None and t['events'] == chunks and t['bytes'] == chunks * 64 for t in turns)
                    assert row['peak_client_rss_mib'] > 0 and row['prompt_wall_ms'] > 0
                    last = [t['elapsed_ms'] for t in turns if t['round'] >= math.floor(rounds * .75)]
                    row.update(scenario=scenario, group=group, warmup=group < args.warmups,
                               process_wall_ms=lifetime, raw_path=str(stdout_path.relative_to(ROOT)), raw_sha256=digest(stdout_path),
                               stderr_bytes=stderr_path.stat().st_size,
                               turn_p50_ms=statistics.median(t['elapsed_ms'] for t in turns),
                               turn_p95_ms=percentile([t['elapsed_ms'] for t in turns], .95),
                               ttft_p50_ms=statistics.median(t['first_text_ms'] for t in turns),
                               last_quarter_turn_p50_ms=statistics.median(last),
                               events_per_second=row['events'] * 1000 / row['prompt_wall_ms'])
                    report['runs'].append(row)
                    save()
                    print(f'{stem}: {row["prompt_wall_ms"]:.2f}ms, {row["peak_client_rss_mib"]:.1f}MiB, passed', flush=True)
            for client in commands:
                rows = [r for r in report['runs'] if r['scenario'] == scenario and r['client'] == client and not r['warmup']]
                metrics = ['prompt_wall_ms', 'prompt_cpu_ms', 'peak_client_rss_mib', 'initialization_ms', 'process_wall_ms',
                           'turn_p50_ms', 'turn_p95_ms', 'ttft_p50_ms', 'last_quarter_turn_p50_ms', 'events_per_second']
                report['summary'][f'{scenario}/{client}'] = {metric: {
                    'median': statistics.median(r[metric] for r in rows),
                    'min': min(r[metric] for r in rows), 'max': max(r[metric] for r in rows)} for metric in metrics}
            save()
        report['status'] = 'complete'
    except BaseException as error:
        report['status'] = 'failed'
        report['error'] = repr(error)
        raise
    finally:
        report['finished_at'] = datetime.now(timezone.utc).isoformat()
        save()


if __name__ == '__main__':
    main()
