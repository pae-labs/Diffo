import json
import random
import sys

from values import HIGH, LIMIT, LOW, in_budget, pack, unpack

SEEDS = ([], [0], [2, 2], [2, 1], [-1, 0, -1], [HIGH, LOW], list(range(LIMIT)), list(reversed(range(LIMIT))))
BUDGET = 'bounded_int_list'


def reply(req):
    if req['unit'] != 'heapSort':
        raise ValueError('unknown unit')
    op = req['op']
    if op == 'describe':
        return {'restrictions': [{'id': BUDGET, 'kind': 'budget', 'source': 'values.py: in_budget'}]}
    if op == 'check':
        try:
            ok = in_budget(unpack(req['value']))
        except ValueError:
            ok = False
        return {'holds': {BUDGET: ok}}
    if op == 'violate' and req['restriction'] == BUDGET:
        return {'samples': [pack([0] * (LIMIT + 1))]}
    if op == 'seeds':
        return {'samples': [pack(xs) for xs in SEEDS]}
    if op == 'fuzz':
        data = bytes.fromhex(req['data'])[:LIMIT]
        return {'sample': pack(b - 256 if b >= 128 else b for b in data)}
    if op == 'generate':
        rng = random.Random(req['seed'])
        return {'samples': [pack(rng.randint(LOW, HIGH) for _ in range(rng.randrange(LIMIT+1)))
                            for _ in range(req['count'])]}
    raise ValueError('unknown request')


if __name__ == '__main__':
    for line in sys.stdin:
        print(json.dumps(reply(json.loads(line))), flush=True)
