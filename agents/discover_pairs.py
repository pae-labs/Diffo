"""Source-only discovery. This entry point neither loads target recipes nor creates prepared.json."""
import argparse
import json
from pathlib import Path
import subprocess
import sys

from pair_inventory import inventory
from pair_match import match


def discover(project, out):
    out.mkdir(parents=True, exist_ok=False, mode=0o700)
    catalog = inventory(project)
    (out / 'inventory.json').write_text(json.dumps(catalog, ensure_ascii=False, indent=2) + '\n')
    result = match(catalog, out)
    report = {'stage': 'discovery', 'revision': catalog['revision'], **result}
    path = out / 'discovery.json'
    path.write_text(json.dumps(report, ensure_ascii=False, indent=2) + '\n')
    endpoints = {e['id']: e for e in catalog['endpoints']}
    print(f"{report['revision'][:12]}: {len(endpoints)} endpoints; {len(report['pairs'])} candidate pair(s)")
    for pair in report['pairs']:
        a, b = (endpoints[pair[k]] for k in ('original', 'lean'))
        print(f"  {a['name']} ({a['path']}:{a['line']}) -> {b['name']} ({b['path']}:{b['line']})")
    print(f'Candidate report: {path}.')
    return catalog, report


def main():
    p = argparse.ArgumentParser(prog='diffo prepare --discover', description=__doc__)
    p.add_argument('project', type=Path)
    p.add_argument('--output', type=Path, required=True)
    args = p.parse_args()
    try:
        discover(args.project.resolve(strict=True), args.output.resolve())
        print('Not a runnable bundle.')
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f'discovery failed: {error}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
