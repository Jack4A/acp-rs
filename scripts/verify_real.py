"""Run a real-agent workflow using an installed CLI and its existing credentials.

Usage: python3 scripts/verify_real.py codex [workflows|verify|interact] [--cancel-only]
Optional AGENT_TEST_COMMAND is a JSON array, e.g. ["node", "/path/to/cli.js"].
These tests invoke models and may run tools in a disposable workspace.
"""
import json
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
label = sys.argv[1] if len(sys.argv) > 1 else 'codex'
example = sys.argv[2] if len(sys.argv) > 2 else 'workflows'
if label not in ('codex', 'claude', 'opencode') or example not in ('workflows', 'verify', 'interact'):
    sys.exit(__doc__)
command = json.loads(os.environ.get('AGENT_TEST_COMMAND', json.dumps([label])))
if not isinstance(command, list) or not command or not all(isinstance(s, str) for s in command):
    sys.exit('AGENT_TEST_COMMAND must be a nonempty JSON array of strings')
env = os.environ.copy()
if '--cancel-only' in sys.argv[3:]:
    env['ACP_INTERACTION_CANCEL_ONLY'] = '1'
workspace = ROOT / 'test-results/workspaces' / f'{label}-acceptance'
workspace.mkdir(parents=True, exist_ok=True)
try:
    result = subprocess.run(
        [str(ROOT / 'target/debug/examples' / example), label, str(workspace), *command],
        cwd=ROOT, env=env, timeout=900)
    sys.exit(result.returncode)
except subprocess.TimeoutExpired:
    sys.exit('Real-agent acceptance exceeded its 15-minute harness deadline')
