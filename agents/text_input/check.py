"""Qualify a bounded scalar-text generator without consulting the functions under test."""
import argparse
import json
from pathlib import Path
import random
import subprocess
import tomllib


def bounded(value):
    if not isinstance(value, dict) or set(value) != {'str'} or not isinstance(value['str'], str):
        return False
    s = value['str']
    return len(s) <= 16 and all(' ' <= c <= '~' or c in 'é界🙂' for c in s)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--target', type=Path, required=True)
    p.add_argument('--generator', required=True)
    args = p.parse_args()
    config = tomllib.loads((args.target/'diffo.toml').read_text())
    cmd = config['generators'][args.generator]
    unit, = [entry['name'] for entry in config['unit']]

    def exchange(requests):
        text = ''.join(json.dumps(dict(r, unit=unit))+'\n' for r in requests)
        rows = subprocess.run(cmd, cwd=args.target, input=text, text=True, capture_output=False,
                              stdout=subprocess.PIPE, check=True, timeout=20).stdout.splitlines()
        assert len(rows) == len(requests), 'incomplete generator replies'
        return list(map(json.loads, rows))

    rng = random.Random(718)
    bufs = [rng.randbytes(n) for n in (0, 1, 4, 16, 64, 128)*12]
    requests = [{'op':'seeds'}, {'op':'generate','seed':472,'count':64}, {'op':'generate','seed':472,'count':0},
                {'op':'violate','restriction':'bounded_text'}, *[{'op':'fuzz','data':b.hex()} for b in bufs]]
    rows = exchange(requests)
    assert rows == exchange(requests), 'fresh process did not replay'
    seeds, draws = [r['samples'] for r in rows[:2]]
    assert len(seeds) == 8 and all(map(bounded, seeds)) and len({v['str'] for v in seeds}) == 8
    assert any(v['str']=='' for v in seeds) and any(not v['str'].isascii() for v in seeds)
    assert len(draws) == 64 and all(map(bounded, draws)) and len({v['str'] for v in draws}) > 1
    assert rows[2] == {'samples':[]}
    witness, = rows[3]['samples']
    assert len(witness['str']) == 17 and bounded({'str':witness['str'][:16]}) and bounded({'str':witness['str'][16:]})
    probes = [*seeds, witness, {'str':42}, {'str':'\t'}, {'bytes':'00'}, {'str':'x','int':'1'}]
    assert exchange([{'op':'check','value':v} for v in probes]) == [{'holds':{'bounded_text':bounded(v)}} for v in probes]
    accepted = []
    for b,r in zip(bufs, rows[4:], strict=True):
        if 'sample' in r:
            assert bounded(r['sample']); accepted.append(r['sample']['str'])
        else:
            assert r == {'protocol_error':f'no sample for {unit} in {len(b)} bytes'}
    assert len(set(accepted)) > 1, 'fuzz draws did not vary'
    print(json.dumps(dict(seeds=len(seeds), draws=len(draws), buffers=len(bufs), accepted=len(accepted), replay='pass')))


if __name__ == '__main__':
    main()
