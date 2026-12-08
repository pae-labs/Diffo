"""Discover and qualify supported pure functions from trusted local Git sources."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

from discover_pairs import discover
from onboarding import GENERATED, ROOT, write_generator
from text_adapter_accept import accept
from text_adapter_build import build
import word_accept
import word_build
import numeric_accept
import numeric_build
import c_out_build
import julia_pair_build
import interval_accept
import interval_build
import cycle_accept
import cycle_build
from numeric_worker import JULIA_ERRORS

UNIT = 'apply_text'
# ABI probes only. They do not encode either endpoint's expected behavior.
PROBES = ['', ' ', '  X ', 'a"b\\c', '~+', 'é', '界🙂', 'x'*16, '界'*8, '🙂'*16]
MAX_WORD = (1 << 32) - 1
WORD_PROBES = [([], 0), ([], MAX_WORD), ([0], 0), ([MAX_WORD], MAX_WORD), ([1, 1, 3], 1),
               ([3, 0, 2], 2), ([0, 2, MAX_WORD], 1), ([2**31, MAX_WORD], 2**31), (list(range(16)), 15)]
U64_MAX = 2**64 - 1
NUMERIC_PROBES = {
    'i32-f64': [(n,) for n in (-2**31, -2**31+1, -65537, -1, 0, 1, 65537, 2**31-1)],
    'u64-bezout': [(0, 0), (U64_MAX, 0), (0, U64_MAX), (U64_MAX, 1), (1, U64_MAX),
                   (5, 5), (13, 8), (48, 18), (2**63, U64_MAX), (U64_MAX, U64_MAX-1)],
    'f64-digits-out': [(n,) for n in (1, 2, 2**52-1, 2**52, 2**52+1, 0x3fb999999999999a,
                                      0x3fefffffffffffff, 0x3ff0000000000000, 0x3ff0000000000001,
                                      0x400921fb54442d18, 0x7fefffffffffffff)],
    'julia-int8-pair': [(-128, -128), (-128, 0), (0, -128), (-128, 64), (0, 0), (-1, 1),
                        (-30, 18), (21, -14), (127, -128), (1, 127), (-17, -34), (127, 127)],
}
COMPARISONS = {'text-option': 'exact optional text', 'word32': 'unsigned 32-bit word equality',
               'i32-f64': 'exact IEEE-754 binary64 output bits, all NaNs equal', 'u64-bezout': 'exact three mathematical integers',
               'f64-digits-out': 'exact returned length, decimal digit string and written decimal point',
               'julia-int8-pair': 'signed Int8 value or arithmetic exception class; no message comparison',
               'interval-set-trace': 'exact change flag and complete ordered inclusive ranges after each insert',
               'cyclic-constraint-rows': 'multiset of constraint rows with oriented terms and multiplicities'}


def save(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + '\n')


def abi_for(original, lean):
    if (lean['language'] != 'lean' or original['inputs'] != lean['inputs']
            or original['output'] != lean['output']):
        return None
    shape = original['inputs'], original['output']
    if original['language'] == 'rust' and shape == (['text'], 'option<text>'):
        return 'text-option'
    if original['language'] in ('rust', 'go') and shape == (['list<u32>', 'u32'], 'word32'):
        return 'word32'
    if original['language'] == 'rust' and shape == (['i32'], 'f64-bits'):
        return 'i32-f64'
    if original['language'] == 'rust' and shape == (['u64', 'u64'], 'tuple<u64,i128,i128>'):
        return 'u64-bezout'
    if (original['language'] == 'c' and shape == (['positive-f64-bits'], 'decimal-digits-out')
            and original.get('lean_binding') and original['lean_binding'] == lean.get('name')):
        return 'f64-digits-out'
    if (original['language'] == 'julia' and shape == (['i8', 'i8'], 'result<i8,exception>')
            and original.get('lean_binding') and original['lean_binding'] == lean.get('name')):
        return 'julia-int8-pair'
    if (original['language'] == 'rust' and shape == (['interval-sequence'], 'interval-trace')
            and original.get('upstream_revision') and original.get('binding_evidence') and lean.get('binding_evidence')):
        return 'interval-set-trace'
    if original['language'] == 'python' and shape == (['alternating-cycle'], 'constraint-rows'):
        return 'cyclic-constraint-rows'
    return None


def select(catalog, report, requested=None):
    endpoints = {e['id']: e for e in catalog['endpoints']}
    for rank, pair in enumerate(report['pairs'], 1):
        original, lean = endpoints[pair['original']], endpoints[pair['lean']]
        abi = abi_for(original, lean)
        if abi and (requested is None or abi == requested):
            return rank, original, lean
    raise ValueError(f"no discovered candidate for ABI {requested or ', '.join(COMPARISONS)}; see discovery.json")


def configure(target, project, revision, unit=UNIT, worker='text_worker.py', *, original_source=None, errors=()):
    locations = {'original': original_source or (project, revision), 'lean': (project, revision)}
    sides = ''.join(f'[{side}]\nrepo = {json.dumps(repo.as_uri())}\ncommit = "{pin}"\n'
                    f'run = ["python3", "-IB", "{worker}", "{side}"]\n\n' for side, (repo, pin) in locations.items())
    (target/'diffo.toml').write_text(sides + f'[generators]\n\n[[unit]]\nname = "{unit}"\ntheorem = "observation"\n')
    (target/'compare.toml').write_text(f'[comparison]\nvalues = "exact"\nerrors = "exact"\n\n'
                                      f'[declared_errors]\n{unit} = {json.dumps(sorted(errors))}\n')
    shutil.copyfile(ROOT/'agents'/worker, target/worker)


def text_answer(s):
    return {'ok': {'none': None} if s is None else {'str': s}}


def check_runner(cli, target, unit, values, direct, answer, out):
    """Check generator admission, adapter outcomes and classification against native observations."""
    cmd = [cli, 'submit', '--jsonl', '--target', target, '--unit', unit, '--generator', GENERATED]
    with (out/'qualification.jsonl').open('w') as log:
        subprocess.run(cmd, input=''.join(json.dumps(v)+'\n' for v in values), text=True,
                       stdout=log, check=True, timeout=180)
    rows = map(json.loads, (out/'qualification.jsonl').read_text().splitlines())
    for row, value, rust, lean in zip(rows, values, direct['original'], direct['lean'], strict=True):
        a, b = answer(rust), answer(lean)
        expected = (value, a, b, 'agree' if a == b else 'value_mismatch', 'unchecked')
        if (row['value'], row['original'], row['lean'], row['verdict'], row['q']['q']) != expected:
            raise ValueError(f'Diffo qualification disagreed with direct native observations for {value!r}')


def prepare(project, out, cli, requested=None):
    catalog, report = discover(project, out)
    rank, original, lean = select(catalog, report, requested)
    abi = abi_for(original, lean)
    target = out/'target'
    target.mkdir()
    checker = None
    if abi in NUMERIC_PROBES:
        unit, probes = 'apply_numeric', NUMERIC_PROBES[abi]
        external = abi == 'julia-int8-pair'
        source = (Path(os.environ['DIFFO_JULIA_SOURCE']).resolve(), original['upstream_revision']) if external else None
        configure(target, project, catalog['revision'], unit, 'numeric_worker.py', original_source=source,
                  errors=JULIA_ERRORS if external else ())
        save(target/'numeric-abi.json', {'abi': abi})
        builder = {'f64-digits-out': c_out_build, 'julia-int8-pair': julia_pair_build}.get(abi, numeric_build)
        built = builder.build(target, project, catalog, original, lean, probes, abi)
        gate = numeric_accept.accept
        # The gate has already held the original to its own, narrower result type.
        answer = lambda raw: numeric_accept.answer(raw, abi=abi, side='lean')
        values = [numeric_accept.value(args, abi=abi) for args in probes]
        input_dir = Path('numeric_input')/abi
        checker = ROOT/'agents/numeric_input/check.py'
    elif abi == 'interval-set-trace':
        unit, probes = 'apply_intervals', interval_accept.PROBES
        source = (Path(original['source_root']).resolve(strict=True), original['upstream_revision'])
        configure(target, project, catalog['revision'], unit, 'interval_worker.py', original_source=source)
        built = interval_build.build(target, project, catalog, original, lean, probes)
        gate, answer = interval_accept.accept, interval_accept.answer
        values = [interval_accept.value(seq) for seq in probes]
        input_dir = 'interval_input'
    elif abi == 'cyclic-constraint-rows':
        unit, probes = 'apply_cycle', cycle_accept.PROBES
        configure(target, project, catalog['revision'], unit, 'cycle_worker.py')
        shutil.copyfile(ROOT/'agents/interval_worker.py', target/'interval_worker.py')
        built = cycle_build.build(target, project, catalog, original, lean, probes)
        gate, answer = cycle_accept.accept, cycle_accept.answer
        values = [cycle_accept.value(seq) for seq in probes]
        input_dir = 'cycle_input'
    elif abi == 'word32':
        unit, probes = 'apply_words', WORD_PROBES
        configure(target, project, catalog['revision'], unit, 'word_worker.py')
        built = word_build.build(target, project, catalog, original, lean, probes)
        policy = {k: built[k] for k in ('original_result', 'lean_result')}
        save(target/'word-abi.json', policy)
        gate, answer = word_accept.accept, word_accept.answer
        values = [word_accept.value(xs, key) for xs, key in probes]
        input_dir = 'word_input'
    else:
        unit, probes = UNIT, PROBES
        configure(target, project, catalog['revision'])
        built = build(target, catalog, original, lean, probes)
        gate, answer = accept, text_answer
        values = [{'str': s} for s in probes]
        input_dir = 'text_input'
    save(out/'adapter-build.json', {**built, 'probe_inputs': values})
    save(out/'adapter-check.json', gate(target, probes, built['direct']))
    generation = write_generator(out, target, ROOT/'agents'/input_dir, checker=checker)
    check_runner(cli, target, unit, values, built['direct'], answer, out)
    receipt = dict(profile='auto-' + abi, commit=catalog['revision'], unit=unit, generator=GENERATED,
                   selection={'rank': rank, 'original': original['id'], 'lean': lean['id']}, generation=generation,
                   abi=abi, comparison=COMPARISONS[abi])
    if abi in ('julia-int8-pair', 'interval-set-trace'):
        receipt['original_commit'] = original['upstream_revision']
    if abi == 'interval-set-trace':
        receipt['reference_basis'] = {'kind': 'historical', **original['provenance']}
    # Publish only after independent native checks and actual runner qualification.
    pending = out/'prepared.json.tmp'
    save(pending, receipt)
    pending.rename(out/'prepared.json')
    print(f"Prepared {original['name']} ↔ {lean['name']} ({abi}) in {out}; {len(probes)} probes per side")


def main():
    parser = argparse.ArgumentParser(prog='diffo prepare --auto', description=__doc__)
    parser.add_argument('project', type=Path)
    parser.add_argument('--output', required=True, type=Path)
    parser.add_argument('--abi', choices=tuple(COMPARISONS), help='require this input/output contract')
    args = parser.parse_args()
    try:
        prepare(args.project.resolve(strict=True), args.output.resolve(), os.environ['DIFFO_CLI'], args.abi)
    except (OSError, ValueError, subprocess.SubprocessError) as exc:
        print(f'auto prepare failed: {exc}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
