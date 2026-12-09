"""Publish compact metrics and compress the local per-turn evidence after measurement."""
import gzip
import hashlib
import json
from pathlib import Path
import shutil

root = Path(__file__).resolve().parents[2]
base = root / 'test-results/sdk-performance'
result = {'client_date': '2026-11-16', 'experiments': {}}
for kind in ['protocol', 'real']:
    path = base / f'{kind}.json'
    report = json.loads(path.read_text())
    assert report['status'] == 'passed'
    for file, expected in report['source_sha256'].items():
        assert hashlib.sha256((root / file).read_bytes()).hexdigest() == expected, f'Source changed after measurement: {file}'
    for row in report['runs']:
        assert all(t['passed'] for t in row['turns'])
    # Retain all per-turn data locally; committed report keeps sample-level metrics.
    with path.open('rb') as source, gzip.open(path.with_suffix('.json.gz'), 'wb', compresslevel=6) as target:
        shutil.copyfileobj(source, target)
    compact = {k: v for k, v in report.items() if k != 'runs'}
    compact['validation'] = {
        'process_samples': len(report['runs']),
        'prompt_turns': sum(len(r['turns']) for r in report['runs']),
        'text_events': sum(r['events'] for r in report['runs']),
        'text_bytes': sum(r['bytes'] for r in report['runs']),
        'all_outputs_passed': True,
    }
    compact['raw_evidence'] = {
        'local_path': str(path.relative_to(root)), 'bytes': path.stat().st_size,
        'sha256': hashlib.sha256(path.read_bytes()).hexdigest(),
        'gzip_local_path': str(path.with_suffix('.json.gz').relative_to(root)),
        'gzip_bytes': path.with_suffix('.json.gz').stat().st_size,
        'gzip_sha256': hashlib.sha256(path.with_suffix('.json.gz').read_bytes()).hexdigest(),
    }
    compact['runs'] = []
    for row in report['runs']:
        sample = {k: v for k, v in row.items() if k != 'turns'}
        sample['turn_count'] = len(row['turns'])
        sample['all_turns_passed'] = True
        compact['runs'].append(sample)
    result['experiments'][kind] = compact
result['cleanup'] = json.loads((base / 'cleanup.json').read_text())
result['paired_ratios'] = {}
for scenario, clients in result['experiments']['protocol']['summary'].items():
    result['paired_ratios'][scenario] = {}
    for language in ['rust', 'node', 'python']:
        ours, official = clients[f'ours-{language}'], clients[f'official-{language}']
        result['paired_ratios'][scenario][language] = {
            'ours_over_official_wall': ours['prompt_wall_ms'] / official['prompt_wall_ms'],
            'ours_over_official_cpu': ours['prompt_cpu_ms'] / official['prompt_cpu_ms'],
            'ours_over_official_client_rss': ours['peak_client_rss_mib'] / official['peak_client_rss_mib'],
        }
output = root / 'docs/sdk-language-performance-results.json'
output.write_text(json.dumps(result, indent=2) + '\n')
print(output)
