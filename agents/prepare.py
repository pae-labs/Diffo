"""Prepare a supported local checkout; never load a recipe from the checkout itself."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tomllib

from onboarding import GENERATED, ROOT, build_heapsort, run, write_generator


PROFILES = ('heapsort', 'text-greeting')


def main():
    parser = argparse.ArgumentParser(prog='diffo prepare', description=__doc__)
    parser.add_argument('project', type=Path, help='local Git checkout at the supported survey revision')
    parser.add_argument('--output', type=Path, required=True, help='new prepared bundle directory')
    args = parser.parse_args()
    project = args.project.resolve(strict=True)
    head = run(['git', '-C', project, 'rev-parse', '--verify', 'HEAD']).strip()
    for profile in PROFILES:
        template = ROOT/'targets'/profile
        config = tomllib.loads((template/'diffo.toml').read_text())
        if config['original']['commit'] == head == config['lean']['commit']:
            break
    else:
        parser.error(f'no trusted recipe for revision {head}; supported profiles: {", ".join(PROFILES)}')
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    target = out/'target'
    shutil.copytree(template, target, ignore=shutil.ignore_patterns('vendor', '.lake', '__pycache__', '.hypothesis', 'findings'))
    if profile == 'heapsort':
        build_heapsort(project, out, target, config)
    else:
        subprocess.run([sys.executable, '-IB', template/'build.py', project, target], check=True)
    recipe = ROOT/'agents'/f'{profile}_input'
    if not (recipe/'prompt.txt').is_file():
        parser.error(f'no generator prompt packet for profile {profile}; use --auto instead')
    checker = ROOT/'agents/text_input/check.py' if profile == 'text-greeting' else None
    generated = write_generator(out, target, recipe, checker=checker)
    unit, = config['unit']
    with (target/'preflight.json').open() as fixture, (out/'preflight.json').open('w') as result:
        subprocess.run([os.environ['DIFFO_CLI'], 'preflight', '--target', target,
                        '--generator', GENERATED, '--unit', unit['name']], stdin=fixture, stdout=result, check=True)
    receipt = dict(profile=profile, commit=head, unit=unit['name'], generator=GENERATED, generation=generated)
    (out/'prepared.json').write_text(json.dumps(receipt, indent=2)+'\n')
    print(f'Prepared {profile}:{unit["name"]} at {head[:12]} in {out}')


if __name__ == '__main__':
    main()
