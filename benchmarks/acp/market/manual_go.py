"""Record/validate a separately launched Go batch when nested launch is blocked.

Prepare writes an immutable command plan before measurements. Execute its commands
sequentially after the main batch has finished, then use --finish. No model calls.
"""
import argparse
from datetime import datetime, timezone
import json
import math
from pathlib import Path
import statistics

from run import ROOT, MARKET, digest, percentile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--prepare', action='store_true')
    parser.add_argument('--finish', action='store_true')
    args = parser.parse_args()
    assert args.prepare != args.finish
    output = MARKET / 'results-go.json'
    if args.prepare:
        assert not output.exists(), 'Refusing to overwrite a previous batch plan'
        baseline = json.loads((MARKET / 'results-nine.json').read_text())
        report = {key: baseline[key] for key in ['machine', 'inventory', 'source_sha256', 'binary_sha256', 'git_commit']}
        report.update(status='planned', started_at=datetime.now(timezone.utc).isoformat(), runs=[], summary={},
                      method=dict(baseline['method'], samples=3, warmup_groups=1,
                                  order='separate batch; alternating Go client order by group; direct shell launch',
                                  limitation='Nested Go process launches received OS SIGKILL; direct launches passed. Different batch, three measured samples, no claimed interleaved ranking against nine-client batch. No OS protection disabled.'))
        raw = MARKET / 'go-raw'
        raw.mkdir(exist_ok=True)
        plan = []
        for scenario, rounds, chunks, sessions in [('roundtrip', 5000, 1, 1), ('streaming', 500, 128, 1), ('concurrent10', 100, 16, 10)]:
            for group in range(4):
                clients = ['go-coder', 'go-caelis'] if group % 2 == 0 else ['go-caelis', 'go-coder']
                for client in clients:
                    path = raw / f'{scenario}-{group:02}-{client}.json'
                    command = ['env', 'BENCH_CWD=/private/tmp', 'GOMAXPROCS=2', str(MARKET / client), str(rounds), str(chunks), str(sessions), str(ROOT / 'target/release/examples/bench_peer')]
                    plan.append(dict(client=client, scenario=scenario, group=group, warmup=group == 0,
                                     rounds=rounds, chunks=chunks, sessions=sessions,
                                     command=command, raw_path=str(path.relative_to(ROOT))))
        report['plan'] = plan
        output.write_text(json.dumps(report, indent=2) + '\n')
        print(json.dumps(plan))
        return
    report = json.loads(output.read_text())
    assert report['status'] == 'planned'
    for item in report['plan']:
        path = ROOT / item['raw_path']
        row = json.loads(path.read_text())
        turns = row.pop('turns')
        assert row['client'] == item['client'] and len(turns) == item['rounds'] * item['sessions']
        assert row['events'] == item['rounds'] * item['sessions'] * item['chunks'] and row['bytes'] == row['events'] * 64
        assert all(t['passed'] and t['events'] == item['chunks'] and t['bytes'] == item['chunks'] * 64 and t['first_text_ms'] is not None for t in turns)
        row.update({key: item[key] for key in ['scenario', 'group', 'warmup', 'raw_path']})
        row.update(raw_sha256=digest(path), turn_p50_ms=statistics.median(t['elapsed_ms'] for t in turns),
                   turn_p95_ms=percentile([t['elapsed_ms'] for t in turns], .95),
                   ttft_p50_ms=statistics.median(t['first_text_ms'] for t in turns),
                   last_quarter_turn_p50_ms=statistics.median(t['elapsed_ms'] for t in turns if t['round'] >= math.floor(item['rounds'] * .75)),
                   events_per_second=row['events'] * 1000 / row['prompt_wall_ms'])
        report['runs'].append(row)
    for scenario in ['roundtrip', 'streaming', 'concurrent10']:
        for client in ['go-coder', 'go-caelis']:
            rows = [r for r in report['runs'] if r['scenario'] == scenario and r['client'] == client and not r['warmup']]
            report['summary'][f'{scenario}/{client}'] = {key: dict(median=statistics.median(r[key] for r in rows), min=min(r[key] for r in rows), max=max(r[key] for r in rows))
                for key in ['prompt_wall_ms', 'prompt_cpu_ms', 'peak_client_rss_mib', 'initialization_ms', 'turn_p50_ms', 'turn_p95_ms', 'ttft_p50_ms', 'last_quarter_turn_p50_ms', 'events_per_second']}
    report.update(status='complete', finished_at=datetime.now(timezone.utc).isoformat())
    output.write_text(json.dumps(report, indent=2) + '\n')
    print('Validated all 24 Go runs')


if __name__ == '__main__':
    main()
