"""Real model-switch/resume acceptance; no private profile assumptions.

Set MODEL_TEST_FIRST and MODEL_TEST_SECOND to two available model IDs.
For --custom, also set MODEL_TEST_BASE_URL and MODEL_TEST_API_KEY.
Optional AGENT_TEST_COMMAND is a JSON array overriding the native executable/args.
Credentials are inherited in memory and are never included in reports.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
label = sys.argv[1] if len(sys.argv) > 1 else 'codex'
custom = '--custom' in sys.argv[2:]
if label not in ('codex', 'claude', 'opencode'):
    sys.exit('Choose codex, claude or opencode')
required = ['MODEL_TEST_FIRST', 'MODEL_TEST_SECOND']
if custom:
    required += ['MODEL_TEST_BASE_URL', 'MODEL_TEST_API_KEY']
missing = [name for name in required if not os.environ.get(name)]
if missing:
    sys.exit('Set ' + ', '.join(missing) + ' before running model acceptance')
command = json.loads(os.environ.get('AGENT_TEST_COMMAND', json.dumps([label])))
if not isinstance(command, list) or not command or not all(isinstance(s, str) for s in command):
    sys.exit('AGENT_TEST_COMMAND must be a nonempty JSON array of strings')
workspace = ROOT / 'test-results/workspaces' / f'{label}-models'
workspace.mkdir(parents=True, exist_ok=True)
report = ROOT / 'test-results' / f'models-{label}{"-custom" if custom else ""}.json'
started = int(time.time() * 1000)
env = dict(os.environ, MODEL_TEST_REPORT=str(report))
report.write_text(json.dumps({'agent': label, 'status': 'running', 'started_at_unix_ms': started}))
try:
    result = subprocess.run(
        [str(ROOT / 'target/debug/examples/models'), label, str(workspace), *command],
        cwd=ROOT, env=env, timeout=300)
    data = json.loads(report.read_text())
    data.update(started_at_unix_ms=started, finished_at_unix_ms=int(time.time() * 1000),
                status='passed' if result.returncode == 0 else 'failed',
                **{'pass': result.returncode == 0, 'exit_code': result.returncode})
    report.write_text(json.dumps(data, indent=2))
    sys.exit(result.returncode)
except subprocess.TimeoutExpired:
    report.write_text(json.dumps({'agent': label, 'status': 'timed_out', 'pass': False,
                                 'started_at_unix_ms': started}))
    sys.exit('Model acceptance exceeded its 5-minute harness deadline')
