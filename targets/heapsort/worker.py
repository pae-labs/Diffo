import json
import os
import subprocess
import sys
import tomllib

from values import in_budget, pack, unpack


def main(side):
    cfg = tomllib.load(open('diffo.toml', 'rb'))
    if side == 'haskell':
        # The source has an implicit Main module. Evaluate its function in that module;
        # do not rename or export it and do not use the two hard-coded examples in main.
        cmd = ['ghc', '-ignore-dot-ghci', '.lake/heapSort.hs', '-e',
               'System.IO.hSetBuffering System.IO.stdout System.IO.LineBuffering >> '
               'interact (unlines . map (show . heapSort . read) . lines)']
    elif side == 'lean':
        cmd = ['lean', '+' + cfg['lean']['toolchain'], '--run', 'SortWorker.lean']
    else:
        raise ValueError(side)
    with subprocess.Popen(cmd, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          env={**os.environ, 'LEAN_PATH': '.lake'}) as child:
        try:
            for line in sys.stdin:
                req = json.loads(line)
                op = req['op']
                if op == 'check_q' and side == 'lean' and req['theorem'] == 'invariant':
                    reply = {'q': 'unchecked', 'why': 'invariant concerns insertion into a tree, not the returned list'}
                elif op not in ('run', 'echo') or op == 'run' and req['theorem'] != 'invariant':
                    reply = {'protocol_error': 'unknown operation or theorem'}
                else:
                    try:
                        xs = unpack(req['value'])
                    except ValueError:
                        reply = {'rejected': 'setup' if side == 'haskell' else 'type'}
                    else:
                        if not in_budget(xs):
                            reply = {'rejected': 'budget' if side == 'haskell' else 'precondition'}
                        elif op == 'echo':
                            reply = {'ok': pack(xs)}
                        else:
                            payload = json.dumps(xs) if side == 'haskell' else ' '.join(map(str, xs))
                            child.stdin.write(payload + '\n')
                            child.stdin.flush()
                            result = json.loads(child.stdout.readline())
                            if not isinstance(result, list) or any(type(x) is not int for x in result):
                                raise ValueError('upstream did not return an integer list')
                            reply = {'ok': pack(result)}
                print(json.dumps(reply), flush=True)
        finally:
            child.stdin.close()
            if child.wait() != 0:
                raise RuntimeError(f'{side} worker failed')


if __name__ == '__main__':
    main(sys.argv[1])
