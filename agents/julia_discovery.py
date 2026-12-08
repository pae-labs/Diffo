"""Discover explicit model-to-Base citations; neither Git checkout supplies executable code."""
from collections import Counter, defaultdict
from pathlib import Path, PurePosixPath
import os
import re
import subprocess


# Public Base functions only. This bounds what an Int8 worker may dispatch, not what
# we claim to have found: a verified citation and concrete first-order model are mandatory.
PUBLIC_INT8_OPS = frozenset('gcd lcm min max div fld cld rem mod'.split())
INPUTS = ('i8', 'i8')
OUTPUT = 'result<i8,exception>'
DOMAIN = 'Two signed Int8 values in [-128, 127]; compare the signed result or Julia exception class.'
MAX_FILE = 1024 * 1024
MAX_SCAN = 96 * 1024 * 1024
MAX_SCAN_FILES = 2048
MAX_MODEL_FILES = 32
MAX_PAIRS = 32
MAX_SPAN = 4096
_ID = r'[A-Za-z_][A-Za-z_0-9]*'
_CITATION = re.compile(r'/--\s*Julia source: (base/(?:[A-Za-z0-9_]+/)*[A-Za-z0-9_]+\.jl):'
                       r'([1-9]\d{0,6})-([1-9]\d{0,6}) @ ([0-9a-f]{40})\s*\n'
                       r'```julia\n(.+?)\n```\s*-/\Z', re.S)
_HEADER = re.compile(rf'function[ \t]+({_ID})\(\s*{_ID}\s*::\s*({_ID})\s*,\s*'
                     rf'{_ID}\s*::\s*\2\s*\)\s+where\s+(?:\2\s*<:\s*BitInteger|'
                     rf'\{{\s*\2\s*<:\s*BitInteger\s*\}})')
LEAN_SIG = re.compile(rf'(?:public\s+)?def\s+{_ID}(?:\.{_ID})*\s*\{{\s*({_ID})\s*:\s*IntTy\s*\}}\s*'
                      rf'\(\s*{_ID}\s+{_ID}\s*:\s*JInt\s+\1\s*\)\s*:\s*Jl\s*\(\s*JInt\s+\1\s*\)\s*')


def citation(doc):
    if len(doc) > MAX_SPAN + 512 or not (m := _CITATION.fullmatch(doc)):
        return None
    path, lo, hi, rev, fenced = m.groups()
    first, _, rest = fenced.partition('\n')
    header = _HEADER.fullmatch(first)
    if (not header or header[1] not in PUBLIC_INT8_OPS or not rest.endswith('\nend') or
            len(fenced.encode()) > MAX_SPAN or int(hi) - int(lo) != fenced.count('\n')):
        return None
    return dict(upstream_path=path, upstream_line=int(lo), upstream_end_line=int(hi),
                upstream_revision=rev, upstream_name=header[1], fenced=fenced)


def _git(path, *args, check=True):
    env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
    env.update(GIT_ALLOW_PROTOCOL='', GIT_NO_LAZY_FETCH='1', GIT_TERMINAL_PROMPT='0')
    return subprocess.run(['git', '--no-replace-objects', '--literal-pathspecs', '-C', str(path), *args],
                          env=env, stdout=subprocess.PIPE, check=check, timeout=20)


def upstream_revision(project: Path) -> str:
    if _git(project, 'rev-parse', '--show-prefix').stdout.strip():
        raise ValueError('Julia source must be a local Git repository root')
    rev = _git(project, 'rev-parse', '--verify', 'HEAD^{commit}').stdout.decode('ascii').strip()
    if not re.fullmatch('[a-f0-9]{40}', rev):
        raise ValueError('expected full Julia source revision')
    return rev


def _files(project, rev, metadata, exclusions):
    # Query committed, regular, production model blobs, not the checkout. Only files
    # containing the method-shaped first line of a code fence enter the Lean reader.
    paths = []
    total = 0
    for path, (_, size) in metadata.items():
        if size > MAX_FILE or len(paths) >= MAX_SCAN_FILES or total + size > MAX_SCAN:
            exclusions['julia_scan_limit'] += 1
            continue
        paths.append(path)
        total += size
    pattern = '^function[[:blank:]]+(' + '|'.join(sorted(PUBLIC_INT8_OPS)) + ')\\('
    found = 0
    for i in range(0, len(paths), 128):
        res = _git(project, 'grep', '--threads=1', '--no-textconv', '-I', '-lzE', pattern,
                   rev, '--', *paths[i:i+128], check=False)
        if res.returncode not in (0, 1):
            raise ValueError('cannot search tracked Julia model citations')
        for hit in res.stdout.split(b'\0'):
            if not hit:
                continue
            prefix, _, raw = hit.partition(b':')
            path = raw.decode('utf-8')
            if prefix != rev.encode() or path not in metadata:
                raise ValueError('unexpected Git citation search result')
            if found >= MAX_MODEL_FILES:
                exclusions['julia_candidate_file_limit'] += 1
                return
            found += 1
            yield path, metadata[path][0]


# Preserve positions while removing Julia strings, command literals, character
# literals and nested comments. Docstrings containing example functions aren't methods.
_LITERAL = re.compile(r'''\#=|\#|"""|"|`|'(?:\\.|[^'\\\n])' ''', re.X)
_COMMENT = re.compile(r'#=|=#')


def _masked(source):
    blocks = []
    pos = 0
    while m := _LITERAL.search(source, pos):
        blocks.append(source[pos:m.start()])
        tok, end = m[0], m.end()
        if tok == '#=':
            depth = 1
            for mark in _COMMENT.finditer(source, end):
                depth += 1 if mark[0] == '#=' else -1
                if not depth:
                    end = mark.end()
                    break
            else:
                raise ValueError('unterminated Julia comment')
        elif tok == '#':
            end = source.find('\n', end)
            if end == -1:
                end = len(source)
        elif tok in ('"', '"""', '`'):
            while True:
                close = source.find(tok, end)
                if close < 0:
                    raise ValueError('unterminated Julia literal')
                end = close + len(tok)
                before = close
                while before and source[before - 1] == '\\':
                    before -= 1
                if (close - before) % 2 == 0:
                    break
        blocks.append(re.sub(r'[^\n]', ' ', source[m.start():end]))
        pos = end
    blocks.append(source[pos:])
    return ''.join(blocks)


_LONG = re.compile(rf'^(?:@(?:inline|noinline)\s+|@assume_effects\s+:\w+\s+)?function\s+({_ID})\(')
_SHORT = re.compile(rf'^@(?:inline|noinline)\s+({_ID})\([^()]*\)\s*=\s*$')
_CALL = re.compile(rf'\b({_ID})\s*\(')
_TOKENS = re.compile(r'[][(){}]|(?<![\w:.])(?:baremodule|module|struct|macro|function|begin|if|for|while|let|try|quote|do|end)\b')


def _methods(source):
    """Recognize complete column-zero method blocks outside literals and nested scopes."""
    lines = source.split('\n')
    code = _masked(source).split('\n')
    brackets = depth = 0
    active = None
    methods = defaultdict(list)
    for i, line in enumerate(code):
        if not depth and not brackets:
            if header := _LONG.match(line):
                active = header[1], i
            elif (_short := _SHORT.fullmatch(line)) and i + 1 < len(lines) and code[i+1].startswith(' '):
                if i + 2 == len(lines) or not code[i+2].startswith(' '):
                    methods[_short[1]].append((i + 1, i + 2, '\n'.join(lines[i:i+2])))
        for m in _TOKENS.finditer(line):
            tok = m[0]
            if tok in ('[', '{', '('):
                brackets += 1
            elif tok in (']', '}', ')'):
                brackets -= 1
            elif not brackets:
                depth += -1 if tok == 'end' else 1
            if min(depth, brackets) < 0:
                return methods  # unsupported layout: never recover by guessing a scope
        if active and not depth and not brackets:
            name, start = active
            if line == 'end' and i - start < 128:
                text = '\n'.join(lines[start:i+1])
                if len(text.encode()) <= MAX_SPAN:
                    methods[name].append((start + 1, i + 1, text))
            active = None
    return methods


def _helpers(source, methods):
    seen = {source}
    pending = [source]
    out = []
    size = 0
    while pending:
        body = pending.pop().partition('\n')[2]
        for call in sorted(set(_CALL.findall(_masked(body)))):
            for _, _, text in methods.get(call, ()):
                if text not in seen:
                    size += len(text.encode())
                    if size > MAX_SPAN:
                        return None
                    out.append(text)
                    seen.add(text)
                    pending.append(text)
    return out


def _upstream_methods(root, rev, path):
    row = _git(root, 'ls-tree', '-lz', rev, '--', path).stdout.rstrip(b'\0')
    meta, _, name = row.partition(b'\t')
    if name != path.encode():
        return {}
    mode, kind, oid, size = meta.split()
    if mode not in (b'100644', b'100755') or kind != b'blob' or int(size) > MAX_FILE:
        return {}
    source = _git(root, 'cat-file', 'blob', oid.decode('ascii')).stdout.decode('utf-8')
    return _methods(source)


def discover(project, revision, model_files, roots, model_items, exclusions):
    external = os.environ.get('DIFFO_JULIA_SOURCE')
    if not external:
        return []
    root = Path(external).resolve()
    pin = upstream_revision(root)
    if root == project.resolve() or revision == pin:
        raise ValueError('Julia source must be independent of the model repository')
    pending = []
    for path, oid in _files(project, revision, model_files, exclusions):
        owner = next((p for p in PurePosixPath(path).parents if p in roots), None)
        if owner is None:
            continue
        parts = PurePosixPath(path).relative_to(owner).with_suffix('').parts
        if not all(re.fullmatch(_ID, part) for part in parts):
            continue
        try:
            source = _git(project, 'cat-file', 'blob', oid).stdout.decode('utf-8')
            pending.extend((item, '.'.join(parts)) for item in model_items(source, path, exclusions))
        except ValueError:
            exclusions['julia_unsupported_model'] += 1
        if len(pending) > MAX_PAIRS:
            exclusions['julia_binding_limit'] += 1
            return []  # don't silently accept a duplicate that fell beyond the limit
    names = Counter(item['name'] for item, _ in pending)
    cache, pairs = {}, []
    for model, module in pending:
        if model['upstream_revision'] != pin or names[model['name']] != 1:
            exclusions['julia_stale_or_ambiguous_binding'] += 1
            continue
        path, name = model['upstream_path'], model['upstream_name']
        if path not in cache:
            try:
                cache[path] = _upstream_methods(root, pin, path)
            except ValueError:
                cache[path] = {}
        methods = cache[path]
        lo, hi, fenced = model['upstream_line'], model['upstream_end_line'], model.pop('fenced')
        if (lo, hi, fenced) not in methods.get(name, ()):
            exclusions['julia_unverified_citation'] += 1
            continue
        # Build the original exclusively from the independent Git blob.
        source = next(text for a, b, text in methods[name] if (a, b) == (lo, hi))
        helpers = _helpers(source, methods)
        if helpers is None:
            exclusions['julia_helper_limit'] += 1
            continue
        model.update(module=module, lean_binding=model['name'], comparison_domain=DOMAIN,
                     binding_evidence=f'{path}:{lo}-{hi} @ {pin}')
        original = {k: model[k] for k in ('upstream_path', 'upstream_name', 'upstream_line', 'upstream_end_line',
                                           'upstream_revision', 'lean_binding', 'comparison_domain', 'binding_evidence')}
        original.update(id=f'julia:{path}:{lo}:{name}:{model["name"]}', language='julia', path=path,
                        name=name, line=lo, inputs=list(INPUTS), output=OUTPUT, source=source,
                        body=source.split('\n', 1)[1].rsplit('\n', 1)[0].strip(), possible_local_helpers=helpers)
        pairs.extend((original, model))
    return pairs
