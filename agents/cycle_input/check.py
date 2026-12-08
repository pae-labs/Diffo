"""Grade the freshly generated cycle strategy without running a folding implementation."""

from pathlib import Path
import sys

if __name__ == '__main__':
    sys.path.append(str(Path(__file__).resolve().parents[1]))

from interval_input.check import REPLAY_DRAWS, REPLAY_IMPORTS, main, qualify_strategy

ABI = 'cyclic-constraint-rows'
UNIT = 'apply_cycle'
LABEL = 'bounded_cycle'
BOUNDARIES = {
    (1, 0), (8, -8), (1, 0, 1, 0), (2, -1, 5, -4),
    (8, 0, 4, -3, 4, -8), (8, -8, 1, 0, 8, -8, 1, 0),
}
HIGHS = {str(i) for i in range(1, 9)}
LOWS = {str(i) for i in range(-8, 1)}


def unpack(value):
    if not isinstance(value, dict) or value.keys() != {'list'}:
        return None
    seq = value['list']
    if not isinstance(seq, list) or len(seq) not in (2, 4, 6, 8):
        return None
    result = []
    for i, node in enumerate(seq):
        if not isinstance(node, dict) or node.keys() != {'int'}:
            return None
        text = node['int']
        if not isinstance(text, str) or text not in (LOWS if i % 2 else HIGHS):
            return None
        result.append(int(text))
    return tuple(result)


def invalid_inputs():
    hi, lo = {'int': '1'}, {'int': '0'}
    outside = [{'list': seq} for seq in ([], [hi], [hi, lo, hi], [hi, lo] * 5,
               [lo, lo], [{'int': '9'}, lo], [hi, hi], [hi, {'int': '-9'}])]
    malformed = [hi, {'list': {}}, {'list': [hi, lo], 'extra': 1}, {'tuple': [hi, lo]}]
    for node in [{}, {'int': '1', 'extra': 0}, {'bool': False},
                 *[{'int': x} for x in (True, 1, '01', '+1', '-0', ' 1', '١', '1\n')]]:
        malformed.extend([{'list': [node, lo]}, {'list': [hi, node]}])
    return outside, malformed


SDK_REPLAY = REPLAY_IMPORTS + '''unit = 'apply_cycle'
if mode == 'reference':
    pair = st.tuples(st.integers(1,8), st.integers(-8,0))
    strategy = st.lists(pair, min_size=1, max_size=4).map(lambda pairs: [v for p in pairs for v in p])
else:
    strategy = runpy.run_path(path)['CYCLES']
    if not isinstance(strategy, st.SearchStrategy):
        raise TypeError('CYCLES must be a Hypothesis SearchStrategy')
''' + REPLAY_DRAWS


def qualify(target, cmd):
    return qualify_strategy(target, cmd, unit=UNIT, label=LABEL, abi=ABI, boundaries=BOUNDARIES,
                            unpack=unpack, invalid=invalid_inputs(), witness={'list': []}, replay=SDK_REPLAY)


if __name__ == '__main__':
    main(UNIT, qualify)
