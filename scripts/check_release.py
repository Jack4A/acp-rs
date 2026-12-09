"""Check the Rust release version and optional crate checksums."""
import argparse
import hashlib
from pathlib import Path
import os
import re

root = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--checksums', type=Path)
args = parser.parse_args()
version = re.search(r'^version = "([^"]+)"', (root / 'Cargo.toml').read_text(), re.M).group(1)
tag = os.environ.get('RELEASE_TAG') or f'v{version}'
if not re.fullmatch(r'v\d+\.\d+\.\d+', tag) or tag != f'v{version}':
    raise SystemExit('Release tag and Rust package must have the same X.Y.Z version')
if args.checksums:
    expected = {f'acp-rs-{version}.crate'}
    actual = {p.name for p in args.checksums.iterdir() if p.is_file() and p.name != 'SHA256SUMS'}
    if actual != expected:
        raise SystemExit(f'Unexpected release assets: {sorted(actual ^ expected)}')
    (args.checksums / 'SHA256SUMS').write_text(
        f'{hashlib.sha256((args.checksums / next(iter(expected))).read_bytes()).hexdigest()}  {next(iter(expected))}\n')
print(f'Release version verified: {tag}')
