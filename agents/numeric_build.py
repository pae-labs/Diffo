"""Build isolated numeric workers from literal declaration spans in pinned Git blobs."""
import hashlib
from pathlib import Path
import re
import stat
from string import Template
import tempfile

from pair_inventory import _delimiters, _ITEM_SEP, _mask, MAX_SNIPPET_BYTES, rust_local_calls
from text_adapter_build import _run, _sandbox
from word_build import _compile_lean, _compile_original, _selected, _toolchain


_TEMPLATES = Path(__file__).with_name('numeric_adapters')
_ID = r'[A-Za-z_][A-Za-z_0-9]*'
_QUAL = rf'{_ID}(?:\.{_ID})*'
_RUST_INT = r'(?:[iu](?:8|16|32|64|128)|f(?:32|64))'
_PARAM = rf'(?:mut\s+)?{_ID}\s*:\s*'
_NAT, _INT = r'(?:Nat|ℕ)', r'(?:Int|ℤ)'
_RUST_SIG = {
    'i32-f64': rf'\(\s*{_PARAM}i32\s*,?\s*\)\s*->\s*f64',
    'u64-bezout': rf'\(\s*{_PARAM}u64\s*,\s*{_PARAM}u64\s*,?\s*\)\s*->\s*\(\s*u64\s*,\s*i128\s*,\s*i128\s*,?\s*\)',
}
_LEAN_SIG = {
    'i32-f64': rf'\(\s*{_ID}\s*:\s*Int32\s*\)\s*:\s*Float',
    'u64-bezout': (rf'(?:\(\s*{_ID}\s+{_ID}\s*:\s*{_NAT}\s*\)|'
                   rf'\(\s*{_ID}\s*:\s*{_NAT}\s*\)\s*\(\s*{_ID}\s*:\s*{_NAT}\s*\))'
                   rf'\s*:\s*{_NAT}\s*×\s*{_INT}\s*×\s*{_INT}'),
}
_LEMMA = ('macro "lemma " n:ident bs:bracketedBinder* " : " t:term " := " p:term : command =>\n'
          '  `(theorem $n:ident $bs:bracketedBinder* : $t:term := $p:term)')


def _digest(text):
    return hashlib.sha256(text.encode('utf-8')).hexdigest()


def _span(source, name, start, end):
    return {'name': name, 'line': source.count('\n', 0, start) + 1, 'end_line': source.count('\n', 0, end) + 1,
            'source_sha256': _digest(source[start:end])}


def _closure(root, source, items, dependencies):
    """Resolve each name uniquely, keep entire declarations, and retain the source order."""
    seen, pending = {}, [root['name']]
    while pending:
        name = pending.pop()
        if name in seen:
            continue
        matches = items.get(name, ())
        if len(matches) != 1:
            raise ValueError(f'missing or ambiguous numeric dependency: {name}')
        start, end, eligible = matches[0]
        if not eligible or end - start > MAX_SNIPPET_BYTES or len(seen) >= 32:
            raise ValueError(f'declaration outside numerical projection: {name}')
        text = source[start:end]
        span = _span(source, name, start, end)
        if name == root['name'] and (text != root['source'] or root['line'] != span['line']):
            raise ValueError('inventory selection differs from full pinned declaration')
        seen[name] = (start, text, span)
        pending.extend(dependencies(name, text))
    ordered = sorted(seen.values())
    return '\n\n'.join(text for _, text, _ in ordered), [span for _, _, span in ordered]


def _rust_projection(entry, source, abi):
    # Inspect root-level items only: a similarly named method, macro item or cfg/test
    # function is not a valid substitute for a free function called by the endpoint.
    mask = _mask(source, 'rust')
    pairs = _delimiters(mask)
    items, pos = {}, 0
    space = re.compile(r'\s*')
    attr = re.compile(r'#(!?)\s*\[')
    while (pos := space.match(mask, pos).end()) < len(mask):
        eligible = True
        while mark := attr.match(mask, pos):
            close = pairs[mark.end() - 1]
            content = mask[mark.end():close].strip()
            if mark[1]:
                if content != 'no_std':
                    raise ValueError('unsupported Rust crate attribute')
            elif not re.fullmatch(r'inline(?:\((?:always|never)\))?|must_use', content):
                eligible = False
            pos = space.match(mask, close + 1).end()
        start = cursor = pos
        while sep := _ITEM_SEP.search(mask, cursor):
            if sep[0] in ';{':
                break
            cursor = pairs[sep.start()] + 1
        else:
            break
        opening = sep.start()
        pos = pairs[opening] + 1 if sep[0] == '{' else opening + 1
        head = mask[start:opening].strip()
        sig = re.match(rf'(?:pub\s+)?(?:const\s+)?fn\s+({_ID})\b', head)
        if sig and sep[0] == '{':
            items.setdefault(sig[1], []).append((start, pos, eligible))

    def dependencies(name, text):
        masked = _mask(text, 'rust')
        head, _, body = masked.partition('{')
        if name == entry['name']:
            pattern = rf'pub\s+(?:const\s+)?fn\s+{re.escape(name)}\s*{_RUST_SIG[abi]}'
        else:
            param = _PARAM + _RUST_INT
            pattern = (rf'(?:const\s+)?fn\s+{re.escape(name)}\s*\(\s*{param}'
                       rf'(?:\s*,\s*{param})*\s*,?\s*\)\s*->\s*{_RUST_INT}')
        if not re.fullmatch(pattern, head.strip()):
            raise ValueError(f'unsupported Rust numeric signature: {name}')
        if (re.search(r'\b(?:unsafe|extern|use|mod|fn|trait|impl|static|const|asm)\b|[#$~]|\b\w+\s*!(?!=)', body)
                or '::' in re.sub(rf'\b{_RUST_INT}\s*::\s*(?:from|from_bits)\b', '', body)
                or re.search(r'\.\s*[A-Za-z_]', body)):
            raise ValueError(f'non-arithmetic Rust body: {name}')
        return rust_local_calls(body) - {'return', 'if', 'while', 'let', 'else', 'match'}

    return _closure(entry, source, items, dependencies)


def _lean_projection(entry, source, abi):
    mask = _mask(source, 'lean')
    lines = [(m.start(2), len(m[1].expandtabs(8)), m[2].rstrip())
             for m in re.finditer(r'^([ \t]*)([^\s].*)', mask, re.M)]
    items, imports, scopes = {}, [], []
    attached = False
    i = 0
    while i < len(lines):
        start, indent, head = lines[i]
        i += 1
        if indent:
            continue
        if imp := re.fullmatch(rf'(?:public\s+)?import\s+({_QUAL})', head):
            imports.append(imp[1])
        if scope := re.fullmatch(rf'namespace\s+({_QUAL})', head):
            scopes.append(scope[1])
        elif re.fullmatch(rf'end(?:\s+{_QUAL})?', head):
            if scopes:
                scopes.pop()
        elif sig := re.match(rf'(?:(?:private|public)\s+)?(?:def|structure|theorem|lemma)\s+({_ID})\b', head):
            while i < len(lines) and (lines[i][1] > indent or re.match(r'^(?:\||termination_by\b|decreasing_by\b)', lines[i][2])):
                i += 1
            end = lines[i - 1][0] + len(lines[i - 1][2])
            name = '.'.join([*scopes, sig[1]])
            items.setdefault(name, []).append((start, end, not attached))
        # Reject selected definitions with unrecognised attributes or local command modifiers.
        attached = ((head.startswith('@[') and head.endswith(']') and head != '@[inline]') or
                    head.endswith(' in') or head in ('private', 'noncomputable', 'unsafe'))

    def dependencies(name, text):
        masked = _mask(text, 'lean')
        if re.search(r'\b(?:unsafe|IO|BaseIO|EIO|sorry|sorryAx|admit|axiom|extern|implemented_by|'
                     r'run_tac|run_cmd|native_decide|initialize|panic|dbg_trace|'
                     r'elab|macro|syntax|set_option|include|noncomputable|partial)\b|[`#$~]|@\[', masked):
            raise ValueError(f'unsupported Lean declaration or proof: {name}')
        parent, _, local = name.rpartition('.')
        if name == entry['name'] and not re.match(
                rf'(?:public\s+)?def\s+{re.escape(local)}\s*{_LEAN_SIG[abi]}\s*:=', masked):
            raise ValueError(f'unsupported Lean numeric signature: {name}')
        # Conservatively keep every local declaration whose unqualified name occurs,
        # including structures and proof fields. Missing library names must elaborate
        # under the pinned standard library; we do not synthesize missing definitions.
        for token in set(re.findall(rf'(?<![\w.])({_ID})(?!\w)', masked)):
            candidate = f'{parent}.{token}' if parent else token
            if candidate in items:
                yield candidate

    declarations, spans = _closure(entry, source, items, dependencies)
    namespace = entry['name'].rpartition('.')[0]
    if any(s['name'].rpartition('.')[0] != namespace for s in spans):
        raise ValueError('unsupported cross-namespace Lean dependency')
    if namespace:
        declarations = f'namespace {namespace}\n\n{declarations}\n\nend {namespace}'
    masked = _mask(declarations, 'lean')
    shims = [f'local notation "{glyph}" => {typ}' for glyph, typ in [('ℕ', 'Nat'), ('ℤ', 'Int')] if glyph in masked]
    if re.search(r'^lemma\s', masked, re.M):
        shims.append(_LEMMA)
    subject = '\n\n'.join(['import Std', *shims, declarations]) + '\n'
    return subject, {'mode': 'verbatim same-namespace declaration/proof projection, not the full application',
                     'source_imports': imports, 'projection_imports': ['Std'], 'syntax_shims': shims, 'declarations': spans}


def _render(file, **values):
    return Template((_TEMPLATES / file).read_text(encoding='utf-8')).substitute(values)


def _literals(probes, abi):
    arity, low, high = (1, -(2**31), 2**31) if abi == 'i32-f64' else (2, 0, 2**64)
    literals = []
    for row in probes:
        if not isinstance(row, tuple) or len(row) != arity or any(type(n) is not int or not low <= n < high for n in row):
            raise ValueError(f'invalid typed direct probe for {abi}: {row!r}')
        literals.append(str(row[0]) if arity == 1 else f'({row[0]}, {row[1]})')
    return ', '.join(literals)


def _observations(raw, count, abi):
    lines = raw.split(b'\n')
    if len(lines) != count + 1 or lines[-1]:
        raise ValueError('expected exactly one newline-terminated native result per direct probe')
    natural = rb'(?:0|[1-9][0-9]*)'
    integer = rb'(?:0|-?[1-9][0-9]*)'
    pattern = natural if abi == 'i32-f64' else b' '.join((natural, integer, integer))
    for line in lines[:-1]:
        if not re.fullmatch(pattern, line) or (abi == 'i32-f64' and (len(line) > 20 or int(line) >= 2**64)):
            raise ValueError(f'invalid native direct {abi} observation: {line!r}')
    return [line.decode('ascii') for line in lines[:-1]]


def build(target, project, catalog, original, lean, probes, abi):
    """Compile both projections offline and atomically publish sources and native workers."""
    if abi not in _RUST_SIG:
        raise ValueError(f'unsupported numeric ABI: {abi}')
    original, rs, original_input = _selected(project, catalog, original, ('rust',))
    lean, module, lean_input = _selected(project, catalog, lean, ('lean',))
    root, pin, version, pin_input = _toolchain(project, catalog['revision'], lean['path'])
    rcode, rust_spans = _rust_projection(original, rs, abi)
    lcode, lean_scope = _lean_projection(lean, module, abi)
    literals = _literals(probes, abi)
    files = {'original': {'Worker.rs': _render('Worker.rs.in', declarations=rcode, profile=_render(
                 f'{abi}.rs.in', endpoint=original['name'], probes=literals))},
             'lean': {'Subject.lean': lcode, 'Worker.lean': _render('Worker.lean.in', profile=_render(
                 f'{abi}.lean.in', endpoint=lean['name'], probes=literals))}}
    dest = Path(target) / 'build'
    if dest.exists():
        raise ValueError(f'refusing to overwrite build: {dest}')
    hashes, direct, compilers = {}, {}, {}
    with tempfile.TemporaryDirectory(dir=target, prefix='.numeric-') as temp:
        stage = Path(temp).resolve()
        ready = stage / 'ready'
        ready.mkdir()
        for side, sources in files.items():
            work = stage / side
            work.mkdir()
            for name, text in sources.items():
                data = text.encode('utf-8')
                (work / name).write_bytes(data)
                (ready / name).write_bytes(data)
                hashes[name] = hashlib.sha256(data).hexdigest()
            binary = side + '-worker'
            if side == 'original':
                compilers['rustc'] = _compile_original(work, 'rust', binary)
            else:
                compilers['lean'] = _compile_lean(work, root, version, binary)
            exe = work / binary
            if not stat.S_ISREG(exe.lstat().st_mode):
                raise ValueError(f'compiler produced non-regular executable: {binary}')
            box = _sandbox() + ['--ro-bind', str(exe), '/worker', '--tmpfs', '/tmp', '--chdir', '/tmp',
                                '--setenv', 'HOME', '/tmp', '--remount-ro', '/', '--']
            direct[side] = _observations(_run(box, ['/worker', '--direct'], side + ' direct probes', 15), len(probes), abi)
            with exe.open('rb') as stream:
                hashes[binary] = hashlib.file_digest(stream, 'sha256').hexdigest()
            exe.rename(ready / binary)
        ready.rename(dest)
    return {'abi': abi, 'revision': catalog['revision'], 'lean_toolchain': pin, 'lean_toolchain_source': pin_input,
            'inputs': [original_input, lean_input], 'compilers': compilers, 'artifacts_sha256': hashes, 'direct': direct,
            'original_projection': {'mode': 'verbatim free function and private numeric helpers', 'declarations': rust_spans},
            'lean_projection': lean_scope}
