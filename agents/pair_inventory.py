"""Inventory source shapes, not guaranteed exports, purity, or semantic equivalences.

Rust: ordinary `pub [const] fn` items at file scope or inside `pub mod` blocks.
C: a public output-buffer definition with an included positive-binary64 digits contract.
Go: exported free functions in a restricted slice/word arithmetic subset.
Julia: public Base Int8 arithmetic with a fenced model citation verified against
an independently supplied local Git revision (DIFFO_JULIA_SOURCE).
Lean: `[public] def` with explicit result and `:=`, in ordinary namespaces or
sections. Bodies must be inline or indented. Readers do not elaborate types,
resolve imports or expand macros. Local helper evidence is lexical, not resolved.

Legacy scalar/container shapes erase integer widths. Word and numeric comparison
profiles instead require a complete source signature. Unknown syntax and oversize
declarations are omitted rather than truncated.
"""
import os
import re
import subprocess
from bisect import bisect_left
from collections import Counter
from pathlib import Path, PurePosixPath

import cycle_discovery as cycles
import digits_discovery as digits
import julia_discovery as julia
import interval_discovery as intervals


MAX_TREE_BYTES = 8 * 1024 * 1024
MAX_FILE_BYTES = 256 * 1024
MAX_FILES_PER_LANGUAGE = 128
MAX_ENDPOINTS_PER_LANGUAGE = 128
MAX_SNIPPET_BYTES = 4096
MAX_ARGS = 4
WORD_INPUTS = ('list<u32>', 'u32')
NUMERIC_DOMAINS = {
    ((cycles.INPUT,), cycles.OUTPUT): cycles.DOMAIN,
    ((intervals.INPUT,), intervals.OUTPUT): intervals.DOMAIN,
    ((digits.INPUT,), digits.OUTPUT): digits.DOMAIN,
    (julia.INPUTS, julia.OUTPUT): julia.DOMAIN,
    (('i32',), 'f64-bits'): 'All signed 32-bit inputs; compare exact IEEE 754 binary64 bits, all NaNs equal.',
    (('u64', 'u64'), 'tuple<u64,i128,i128>'):
        'Both inputs independently in [0, 2^64-1]; compare all three integer values exactly. '
        'The Lean Nat/Int carriers are not truncated.',
}

_NONPRODUCTION = set('test tests testing fixture fixtures bench benches benchmark benchmarks '
                     'fuzz fuzzer fuzzing'.split())
_SKIP = _NONPRODUCTION | set('doc docs documentation recipe recipes analysis analyses '
                             'vendor target build dist generated node_modules'.split())
_ID = r'[A-Za-z_][A-Za-z_0-9]*'
_LEAN_NAME = rf'{_ID}(?:\.{_ID})*[?!]?'
_RUST_TYPES = {'String': 'text', '&str': 'text', '&String': 'text', 'bool': 'bool',
               **{f'{sign}{size}': typ for sign, typ in [('u', 'nat'), ('i', 'int')]
                  for size in ('8', '16', '32', '64', '128', 'size')}}
_LEAN_TYPES = {'String': 'text', 'Bool': 'bool', 'Nat': 'nat', 'Int': 'int',
               **{f'{prefix}{size}': typ for prefix, typ in [('UInt', 'nat'), ('Int', 'int')]
                  for size in ('8', '16', '32', '64')}}


def _type(s, lang, depth=0):
    s = s.strip()
    if lang == 'rust':
        s = re.sub(r'^&\s+', '&', s)
        direct = _RUST_TYPES.get(s)
        wrapped = re.fullmatch(r'(Option|Vec)\s*<\s*(.+?)\s*>', s, re.S)
    else:
        if s.startswith('(') and s.endswith(')'):
            s = s[1:-1].strip()
        direct = _LEAN_TYPES.get(s)
        wrapped = re.fullmatch(r'(Option|List)\s+(.+)', s, re.S)
    if direct or not wrapped or depth == 2:
        return direct
    inner = _type(wrapped[2], lang, depth + 1)
    if inner:
        outer = 'option' if wrapped[1] == 'Option' else 'list'
        return f'{outer}<{inner}>'
    return None


def _shape(params, result, lang):
    """Apply exact whole-signature profiles before legacy integer erasure."""
    compact = [re.sub(r'\s+', ' ', p.strip()) if p else '' for p in params]
    if lang == 'rust':
        if compact == ['i32'] and result.strip() == 'f64':
            return ['i32'], 'f64-bits'
        if (compact == ['u64', 'u64']
                and re.fullmatch(r'\s*\(\s*u64\s*,\s*i128\s*,\s*i128\s*,?\s*\)\s*', result)):
            return ['u64', 'u64'], 'tuple<u64,i128,i128>'
        word_args = (len(compact) == 2 and compact[1] == 'u32'
                     and re.fullmatch(r'&\s*\[\s*u32\s*\]', compact[0]))
        word_result = result.strip() in ('u32', 'i32')
    else:
        if compact == ['Int32'] and result.strip() == 'Float':
            return ['i32'], 'f64-bits'
        if (len(compact) == 2 and all(t in ('ℕ', 'Nat') for t in compact)
                and re.fullmatch(r'\s*(?:Nat|ℕ)\s*×\s*(?:Int|ℤ)\s*×\s*(?:Int|ℤ)\s*', result)):
            return ['u64', 'u64'], 'tuple<u64,i128,i128>'
        word_args = compact == ['List UInt32', 'UInt32']
        word_result = result.strip() == 'UInt32'
    if word_args and word_result:
        return list(WORD_INPUTS), 'word32'
    return [_type(p, lang) if p else None for p in params], _type(result, lang)


# Mask comments and literals before looking for delimiters; offsets must remain
# indices into the original decoded Git blob, including its original line ends.
_START = {lang: re.compile(comment + r'|(?<!\w)(?:br|cr|r)(#{0,255})"|"|'
                          + r"'(?:\\(?:u\{[\da-fA-F_]+\}|x[\da-fA-F]{2}|.)|[^'\\\n])'")
          for lang, comment in [('rust', r'//|/\*'), ('lean', r'--|/-|«')]}
_START['go'] = re.compile(r"//|/\*|`|\"|'")
_STRING = re.compile(r'"(?:[^"\\]|\\.)*"', re.S)
_GO_RUNE = re.compile(r"'(?:\\.|[^'\\\n])+'")
_BLOCK = {'rust': re.compile(r'/\*|\*/'), 'lean': re.compile(r'/-|-/')}


def _mask(source, lang, docs=None):
    pieces = []
    pos = 0
    while match := _START[lang].search(source, pos):
        pieces.append(source[pos:match.start()])
        token = match[0]
        end = match.end()
        if token in ('//', '--'):
            end = source.find('\n', end)
            end = len(source) if end == -1 else end
        elif lang == 'go' and token in ('/*', '`'):
            close = '*/' if token == '/*' else '`'
            end = source.find(close, end)
            if end < 0:
                raise ValueError('unterminated Go comment or raw string')
            end += len(close)
        elif lang == 'go' and token == "'":
            literal = _GO_RUNE.match(source, match.start())
            if not literal:
                raise ValueError('unterminated Go rune')
            end = literal.end()
        elif token in ('/*', '/-'):
            depth = 1
            for delim in _BLOCK[lang].finditer(source, end):
                depth += 1 if delim[0] == token else -1
                if not depth:
                    end = delim.end()
                    break
            else:
                raise ValueError('unterminated block comment')
            if docs is not None and source.startswith('/--', match.start()):
                docs.append((match.start(), end))
        elif token == '«':
            end = source.find('»', end)
            if end < 0:
                raise ValueError('unterminated quoted name')
            end += 1
        elif token == '"':
            literal = _STRING.match(source, match.start())
            if not literal:
                raise ValueError('unterminated string')
            end = literal.end()
        elif match[1] is not None:
            close = '"' + match[1]
            end = source.find(close, end)
            if end < 0:
                raise ValueError('unterminated raw string')
            end += len(close)
        fill = ' ' if token in ('//', '--', '/*', '/-') else '~'
        literal_or_comment = source[match.start():end]
        if lang == 'lean' and docs is None and fill == '~' and '\n' in literal_or_comment:
            raise ValueError('multiline literal outside Lean layout subset')
        pieces.append(re.sub(r'[^\n]', fill, literal_or_comment))
        pos = end
    pieces.append(source[pos:])
    return ''.join(pieces)


def _endpoint(lang, path, name, inputs, output, source, start, body, end, exclusions, newlines):
    if not 1 <= len(inputs) <= MAX_ARGS or not all(inputs) or not output:
        exclusions['unsupported_signature'] += 1
        return None
    if len(name) > 240:
        exclusions['qualified_name_length'] += 1
        return None
    if len(source[start:end].encode()) > MAX_SNIPPET_BYTES:
        exclusions['snippet_bytes'] += 1
        return None
    line = bisect_left(newlines, start) + 1
    return {'id': f'{lang}:{path}:{line}:{name}', 'language': lang, 'path': path,
            'name': name, 'line': line, 'inputs': inputs, 'output': output,
            'source': source[start:end], 'body': source[body:end - (lang != 'lean')].strip()}


def _numeric_metadata(item, params, result):
    domain = NUMERIC_DOMAINS.get((tuple(item['inputs']), item['output']))
    if domain:
        item.update(source_inputs=[s.strip() for s in params], source_output=result.strip(),
                    comparison_domain=domain)


def _helper_evidence(item, local, separator, tokens, exclusions):
    """Gather whole same-scope declarations, dependencies first; no truncation."""
    root = item['name']
    scope, sep, _ = root.rpartition(separator)
    seen = {root}
    helpers = []
    size = 0

    def collect(text, depth):
        nonlocal size
        for token in sorted(set(tokens(text))):
            name = scope + sep + token
            if name in seen or name not in local:
                continue
            if depth == 0 or local[name] is None:
                return False
            seen.add(name)
            source, masked = local[name]
            size += len(source.encode())
            if size > MAX_SNIPPET_BYTES or not collect(masked, depth - 1):
                return False
            helpers.append(source)
        return True

    if not local.get(root) or not collect(local[root][1], 8):
        exclusions['unavailable_helper_context'] += 1
        return False
    if helpers:
        item['possible_local_helpers'] = helpers
    return True


_RUST_SIG = re.compile(rf'(pub\s+)?(?:const\s+)?fn\s+({_ID})\s*\(([^()]*)\)\s*->\s*(.+)', re.S)
_PARAM = re.compile(rf'(?:mut\s+)?{_ID}\s*:\s*(.+)', re.S)
_RUST_EFFECT = re.compile(r'\b(?:unsafe|extern|async|static|std\s*::\s*(?:fs|net|io|process|env|thread|time|sync))\b'
                          r'|\b(?:print|println|eprint|eprintln|dbg|include|include_str|include_bytes|env|option_env)\s*!'
                          r'|#\s*\[')
_DELIM = re.compile(r'[\[\](){}]')
_ITEM_SEP = re.compile(r'[;{(\[]')
_MOD = re.compile(rf'(?:(pub(?:\s*\([^()]*\))?)\s+)?mod\s+({_ID})')


def _delimiters(mask):
    pairs = {}
    stack = []
    for hit in _DELIM.finditer(mask):
        token = hit[0]
        if token in '([{':
            stack.append((token, hit.start()))
        elif not stack or '([{'.index(stack[-1][0]) != ')]}'.index(token):
            raise ValueError('unbalanced delimiters')
        else:
            pairs[stack.pop()[1]] = hit.start()
    if stack:
        raise ValueError('unbalanced delimiters')
    return pairs


def _rust(source, mask, path, exclusions, newlines, blocked):
    pairs = _delimiters(mask)
    file = PurePosixPath(path)
    module_dir = file.parent if file.stem in ('lib', 'main', 'mod') else file.with_suffix('')

    def items(lo, hi, namespace):
        if len(namespace) > 16:
            exclusions['scope_depth'] += 1
            return
        pos = lo
        leading_inner = not namespace
        endpoints = []
        local = {}
        while pos < hi:
            while pos < hi and mask[pos].isspace():
                pos += 1
            if pos == hi:
                break
            attrs = pos
            skip = False
            while match := re.compile(r'#(!?)\s*\[').match(mask, pos, hi):
                end = pairs[match.end() - 1]
                attr = mask[match.end():end].strip()
                benign = re.fullmatch(r'(?:inline(?:\((?:always|never)\))?|must_use|allow\([^()]*\)|warn\([^()]*\))', attr)
                if match[1] and attr == 'no_std' and leading_inner:
                    benign = True
                if not match[1]:
                    leading_inner = False
                if not benign and match[1]:
                    exclusions['rust_inner_attribute'] += 1
                    return
                skip |= not benign
                pos = end + 1
                while pos < hi and mask[pos].isspace():
                    pos += 1
            leading_inner = False
            start = cursor = pos
            while sep := _ITEM_SEP.search(mask, cursor, hi):
                if sep[0] in '{;':
                    break
                cursor = pairs[sep.start()] + 1
            else:
                break
            opening = sep.start()
            pos = pairs[opening] + 1 if sep[0] == '{' else opening + 1
            head = mask[start:opening].strip()
            module = _MOD.fullmatch(head)
            if module:
                name = module[2]
                if skip or module[1] != 'pub' or _excluded_scope(name):
                    directory = module_dir.joinpath(*namespace, name)
                    blocked.update((directory, directory.with_suffix('.rs')))
                    explicit = re.search(r'#\[\s*path\s*=\s*"([^"\\]+)"\s*\]', source[attrs:start])
                    if explicit:
                        blocked.add(file.parent / explicit[1])
                    exclusions['rust_module'] += 1
                elif sep[0] == '{':
                    yield from items(opening + 1, pos - 1, (*namespace, name))
                continue
            if pos - start > MAX_SNIPPET_BYTES:
                exclusions['snippet_bytes'] += 1
                continue
            sig = _RUST_SIG.fullmatch(head)
            if not sig or skip or sep[0] != '{':
                exclusions['rust_item_outside_subset'] += 1
                continue
            if _RUST_EFFECT.search(mask, opening + 1, pos - 1):
                exclusions['unsupported_body'] += 1
                continue
            if _excluded_function(sig[2]):
                exclusions['nonproduction_name'] += 1
                continue
            name = '::'.join((*namespace, sig[2]))
            local[name] = None if name in local else (source[start:pos], mask[opening + 1:pos - 1])
            if not sig[1]:
                continue  # Private functions provide evidence, never endpoints.
            params = sig[3].strip().removesuffix(',').split(',')
            types = [m[1] if (m := _PARAM.fullmatch(p.strip())) else None for p in params]
            inputs, output = _shape(types, sig[4], 'rust')
            item = _endpoint('rust', path, name, inputs, output,
                             source, start, opening + 1, pos, exclusions, newlines)
            if item:
                _numeric_metadata(item, types, sig[4])
                endpoints.append(item)
        for item in endpoints:
            if ('comparison_domain' not in item
                    or _helper_evidence(item, local, '::', _RUST_CALL.findall, exclusions)):
                yield item

    yield from items(0, len(mask), ())


# Do not infer purity from Go visibility or type alone. Only accept local
# arithmetic and read-only indexing, with no package selectors or user calls.
_GO_SIG = re.compile(rf'func\s+([A-Z][A-Za-z_0-9]*)\s*\(\s*({_ID})\s+\[\s*\]\s*uint32\s*,'
                     rf'\s*({_ID})\s+uint32\s*,?\s*\)\s*(u?int32)\s*\{{')
_GO_BUILTINS = {'len', 'int', 'uint', 'int32', 'uint32'}
_GO_KEYWORDS = {'return', 'var', 'for', 'range', 'if', 'else', 'break', 'continue',
                'switch', 'case', 'default', 'true', 'false'}
_GO_NAMES = rf'{_ID}(?:\s*,\s*{_ID})*'
_GO_BIND = re.compile(rf'(?:var\s+({_GO_NAMES})\b|({_GO_NAMES})\s*:=)')
_GO_OPERATOR = re.compile(r'==|!=|<=|>=|<<=|>>=|&\^=|[+\-*/%&|^]?=|\+\+|--')


def _go_arithmetic(body, params):
    scopes = [set(params)]
    header = None
    for part in re.split(r'([{}])|[;\n]', body):
        if not part or not (s := part.strip()):
            continue
        if s == '{':
            scopes.append(header if header is not None else scopes[-1].copy())
            header = None
            continue
        if s == '}':
            scopes.pop()
            continue
        if not re.fullmatch(r'[\w\s,\[\]():+\-*/%&|^!=<>]+', s, re.ASCII):
            return False
        if control := re.match(r'(?:else\s+)?(?:for|if|switch)\b\s*', s):
            # Short declarations in a loop/conditional header are not in
            # scope after the block. Preserve them across semicolon clauses.
            header = scopes[-1].copy()
            s = s[control.end():]
        names = header if header is not None else scopes[-1]
        bind = _GO_BIND.match(s)
        expr = s[bind.end():].lstrip() if bind else s
        for op in _GO_OPERATOR.finditer(expr):
            if op[0] in ('==', '!=', '<=', '>='):
                continue
            lhs = expr[:op.start()].strip()
            if bind:
                if not bind[1] or op[0] != '=' or lhs not in ('', 'int', 'uint', 'int32', 'uint32'):
                    return False
            elif not re.fullmatch(_GO_NAMES, lhs) or set(re.findall(_ID, lhs)) - names:
                return False
        expr = re.sub(r'\b(?:0[xX][0-9a-fA-F_]+|\d[\d_]*)\b', '0', expr)
        if set(re.findall(_ID, expr)) - names - _GO_BUILTINS - _GO_KEYWORDS:
            return False
        if set(re.findall(rf'\b({_ID})\s*\(', expr)) - _GO_BUILTINS - {'return'}:
            return False
        if bind:
            names.update(re.findall(_ID, bind[1] or bind[2]))
    return True


def _go(source, mask, path, exclusions, newlines):
    pairs = _delimiters(mask)
    if re.search(r'^\s*//(?:go:|\s*\+build\b)', source, re.M):
        exclusions['go_directive'] += 1
        return
    # Only inspect file-scope declarations, never methods, literals or a nested body.
    pos = 0
    tokens = re.compile(r'\bfunc\b|[({\[]')
    while hit := tokens.search(mask, pos):
        pos = hit.end()
        if hit[0] != 'func':
            pos = pairs[hit.start()] + 1
            continue
        sig = _GO_SIG.match(mask, hit.start())
        if not sig:
            continue
        pos = pairs[sig.end() - 1] + 1
        if pos - hit.start() > MAX_SNIPPET_BYTES:
            exclusions['snippet_bytes'] += 1
            continue
        if not _go_arithmetic(mask[sig.end():pos - 1], (sig[2], sig[3])):
            exclusions['unsupported_body'] += 1
            continue
        item = _endpoint('go', path, sig[1], list(WORD_INPUTS), 'word32', source,
                         hit.start(), sig.end(), pos, exclusions, newlines)
        if item:
            yield item


_LEAN_LOCAL = re.compile(rf'(?:(public|private)\s+)?(def|structure|lemma|theorem)\s+({_LEAN_NAME})\s*')
_LEAN_INDUCTIVE = re.compile(rf'(?:(public|private)\s+)?(inductive)\s+({_LEAN_NAME})\s*')
_LEAN_SCOPE = re.compile(rf'((?:@\[.*\]\s*)?)(namespace|(?:noncomputable |private |public )?section|mutual)'
                         rf'(?:\s+({_LEAN_NAME}))?')
_LEAN_TOKEN = re.compile(rf'(?<![\w.])({_LEAN_NAME})(?![\w.])')
_BINDER = re.compile(rf'\(\s*({_ID}(?:\s+{_ID})*)\s*:\s*((?:[^()]|\([^()]*\))+)\)\s*')
_LEAN_EFFECT = re.compile(r'\b(?:IO|BaseIO|EIO|unsafe|sorry|admit|Classical|dbg_trace|run_tac|native_decide)\b|\bpanic!')
_LEAN_CMD = re.compile(r'(?:private |public |noncomputable |unsafe )?(?:def|lemma|theorem|example|abbrev|axiom|'
                       r'namespace|section|end|instance|inductive|structure|class|macro|syntax|elab)\b|#|@\[')


def _lean(source, mask, path, exclusions, newlines, candidates, records, definitions, citations=None, cycle_files=None):
    # Nonblank masked lines retain absolute offsets and indent. Comments after
    # the last token of a command aren't evidence about its implementation.
    lines = [(m.start(2), len(m[1].expandtabs(8)), m[2].rstrip())
             for m in re.finditer(r'^([ \t]*)([^\s].*)', mask, re.M)]
    module_file = bool(lines and lines[0][2] == 'module')
    scopes = []  # (namespace component, excluded, public section, cycle receiver binders)
    file_binders = {}
    i = 0
    endpoints = []
    local = {}
    unions = {}
    skip_next = False
    while i < len(lines):
        start, indent, head = lines[i]
        i += 1
        scope = _LEAN_SCOPE.fullmatch(head)
        if scope:
            attrs, kind, name = scope[1].strip(), scope[2], scope[3] or ''
            if len(scopes) >= 32:
                exclusions['scope_depth'] += 1
                return
            skip = (skip_next or kind in ('noncomputable section', 'private section', 'mutual') or
                    (bool(attrs) and not (attrs == '@[expose]' and kind == 'public section')) or
                    _excluded_scope(name))
            scopes.append((name if kind == 'namespace' else '', skip, kind == 'public section',
                           {} if cycle_files is not None else None))
            skip_next = False
            continue
        if re.fullmatch(rf'end(?:\s+{_LEAN_NAME})?', head):
            if scopes:
                scopes.pop()
            skip_next = False
            continue
        if cycle_files is not None and (binder := cycles.RECEIVER_BINDER.fullmatch(head)):
            (scopes[-1][3] if scopes else file_binders)[binder[1]] = binder[2], source[start:start + len(head)]
        j = i - 1
        while i < len(lines) and lines[i][1] > indent:
            i += 1
        # Retain termination evidence as part of a recursive definition, not as
        # an adjacent executable command or a standalone endpoint.
        body_end_line = i
        for keyword in ('termination_by', 'decreasing_by'):
            if i < len(lines) and lines[i][1] == indent and re.match(keyword + r'\b', lines[i][2]):
                i += 1
                while i < len(lines) and lines[i][1] > indent:
                    i += 1
        end = lines[i - 1][0] + len(lines[i - 1][2])
        text = mask[start:end]
        guarded = skip_next
        skip_next = (head.endswith(' in') or (head.startswith('@[') and text.endswith(']')) or
                     head in ('private', 'unsafe', 'noncomputable'))
        local_head = _LEAN_LOCAL.match(head)
        if local_head is None and cycle_files is not None:
            local_head = _LEAN_INDUCTIVE.match(head)
        if (guarded or any(scope[1] for scope in scopes) or not local_head
                or _excluded_function(local_head[3])):
            exclusions['lean_command_outside_subset'] += 1
            continue
        if end - start > MAX_SNIPPET_BYTES:
            exclusions['snippet_bytes'] += 1
            continue
        if any(_LEAN_CMD.match(lines[n][2]) for n in range(j + 1, body_end_line)):
            exclusions['unsupported_body'] += 1
            continue
        if _LEAN_EFFECT.search(text) or (i < len(lines) and re.match(r'^(?:\||where\b)', lines[i][2])):
            exclusions['unsupported_body'] += 1
            continue
        name = '.'.join([scope[0] for scope in scopes if scope[0]] + [local_head[3]])
        # Helper syntax can be richer than a callable ABI: structures, proof
        # fields, implicit binders and equation-style recursion all occur here.
        local[name] = None if name in local else (source[start:end], text)
        if local_head[2] == 'structure':
            if citations is not None:
                continue
            fields = digits.record_fields(text)
            if fields:
                records[name] = None if name in records else (fields, source[start:end])
        elif local_head[2] == 'def':
            definitions[name] = None if name in definitions else source[start:end]
        if (local_head[2] != 'def' or local_head[1] == 'private' or
                (module_file and local_head[1] != 'public' and not any(scope[2] for scope in scopes))):
            continue
        decl, sep, body = text.partition(':=')
        if cycle_files is not None and sep and '∪' in body and 'Finset' in decl:
            union = cycles.UNION.fullmatch(body)
            if union:
                binder = next((s[3][union[1]] for s in reversed(scopes) if union[1] in s[3]),
                              file_binders.get(union[1]))
                if binder:
                    unions[name] = (bisect_left(newlines, start) + 1,
                                    source[start + len(decl) + len(sep):end].strip(), binder)
        if citations is not None:
            cite = citations.get(start)
            if cite and sep and body.strip() and (sig := julia.LEAN_SIG.fullmatch(decl)):
                item = _endpoint('lean', path, name, list(julia.INPUTS), julia.OUTPUT,
                                 source, start, start + len(decl) + len(sep), end, exclusions, newlines)
                if item:
                    carrier = f'JInt {sig[1]}'
                    endpoints.append(dict(item, **cite, source_inputs=[carrier, carrier],
                                          source_output=f'Jl ({carrier})'))
            continue
        sig = _LEAN_LOCAL.match(decl)
        if not sep or not body.strip() or not sig:
            exclusions['unsupported_signature'] += 1
            continue
        types = []
        pos = sig.end()
        args = []
        while binder := _BINDER.match(decl, pos):
            types.extend([binder[2]] * len(binder[1].split()))
            args.extend(binder[1].split())
            pos = binder.end()
        result = decl[pos:].strip()
        if not result.startswith(':'):
            exclusions['unsupported_signature'] += 1
            continue
        typ = result[1:].strip()
        if (len(types) == 3 and all(t.strip() in ('Nat', 'ℕ') for t in types[:2])
                and types[2].strip() in ('Int', 'ℤ') and re.fullmatch(digits.QUAL, typ)):
            item = _endpoint('lean', path, name, [digits.INPUT], digits.OUTPUT, source, start,
                             start + len(decl) + len(sep), end, exclusions, newlines)
            if item:
                item.update(source_inputs=types, source_output=typ)
                candidates.append((item, typ, args))
        inputs, output = _shape(types, result[1:], 'lean')
        if inputs:
            item = _endpoint('lean', path, name, inputs, output, source, start,
                             start + len(decl) + len(sep), end, exclusions, newlines)
            if item:
                _numeric_metadata(item, types, result[1:])
                endpoints.append(item)

    if unions:
        cycle_files.append((path, local, unions))
    for item in endpoints:
        if ((citations is not None or item['output'] == 'word32' or 'comparison_domain' in item)
                and not _helper_evidence(item, local, '.', _LEAN_TOKEN.findall, exclusions)):
            continue
        yield item


def _julia_models(source, path, exclusions):
    docs = []
    mask = _mask(source, 'lean', docs)
    citations = {}
    for start, end in docs:
        cite = julia.citation(source[start:end])
        if cite:
            # Whitespace only: a citation separated by another declaration,
            # attribute, or unrelated doc comment does not name this binding.
            following = re.compile(r'\s*').match(source, end).end()
            citations[following] = cite
    if citations:
        newlines = [m.start() for m in re.finditer('\n', source)]
        yield from _lean(source, mask, path, exclusions, newlines, [], {}, {}, citations)


_RUST_CALL = re.compile(rf'(?<![\w:.])({_ID})\s*\(')


def rust_local_calls(body):
    """Unqualified call spellings, not a resolved Rust call graph."""
    mask = _mask(body, 'rust')
    return set(_RUST_CALL.findall(mask))


def _words(name):
    return re.split(r'[^a-z0-9]+', re.sub(r'([a-z])([A-Z])', r'\1_\2', name).lower())


def _excluded_scope(name):
    """A directory, module or namespace of tests, or one named exactly like a build or document tree.

    `FuzzOracle` and `test_utils` hold no production code. `numeric-analysis` and `BuildHeap` do.
    """
    return any(part.lower() in _SKIP or _NONPRODUCTION.intersection(_words(part)) for part in name.split('.'))


def _excluded_function(name):
    """A benchmark or fuzz entry point. `test_bit` and `is_prime_test` are ordinary functions."""
    name = name.rsplit('.', 1)[-1]
    return name.lower() in _NONPRODUCTION or _words(name)[0] in ('bench', 'benchmark', 'fuzz')


def _eligible(path):
    parts = path.split('/')
    if len(path) > 240 or not re.fullmatch(r'[A-Za-z0-9_./+ -]+', path) or any(
            not p or p.startswith(('.', '-', ' ')) or p.endswith((' ', '.')) for p in parts):
        return False
    stem = parts[-1].rsplit('.', 1)[0]
    return (not any(_excluded_scope(part) for part in parts[:-1]) and
            not _SKIP.intersection(_words(stem)) and
            stem.lower() not in ('lakefile', 'readme'))


def inventory(project: Path) -> dict:
    """Read regular tracked UTF-8 source blobs from one local repository root at HEAD."""
    # No ambient git-dir/index overrides, replacement refs, or partial-clone
    # network fetches; cat-file by object ID bypasses checkout and smudge filters.
    env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
    env.update(GIT_ALLOW_PROTOCOL='', GIT_NO_LAZY_FETCH='1', GIT_TERMINAL_PROMPT='0')
    git = ['git', '--no-replace-objects', '-C', os.fspath(project)]

    def read(*args):
        return subprocess.check_output([*git, *args], env=env, timeout=15)

    if read('rev-parse', '--show-prefix').strip():
        raise ValueError('inventory expects the repository root')
    revision = read('rev-parse', '--verify', 'HEAD^{commit}').decode('ascii').strip()
    with subprocess.Popen([*git, 'ls-tree', '-rzl', '--full-tree', revision], env=env, stdout=subprocess.PIPE) as proc:
        listing = proc.stdout.read(MAX_TREE_BYTES + 1)
        if len(listing) > MAX_TREE_BYTES:
            proc.kill()
            raise ValueError('Git tree exceeds inventory metadata limit')
        if proc.wait():
            raise ValueError('cannot read pinned Git tree')
    seen = Counter()
    retained = Counter()
    exclusions = Counter()
    endpoints = []
    blocked = set()
    headers, roots, c_sources = {}, set(), []
    julia_files = {}
    candidates, records, definitions = [], {}, {}
    interval_files = {}
    python_blobs, cycle_files = {}, []
    for row in listing.split(b'\0'):
        if not row:
            continue
        meta, raw_path = row.split(b'\t', 1)
        if PurePosixPath(os.fsdecode(raw_path)).name in ('lakefile.toml', 'lakefile.lean'):
            if meta.split()[:2] in ([b'100644', b'blob'], [b'100755', b'blob']):
                roots.add(PurePosixPath(os.fsdecode(raw_path)).parent)
        if not raw_path.endswith((b'.rs', b'.lean', b'.go', b'.c', b'.h', b'.py')):
            continue
        mode, kind, oid, size = meta.split()
        if mode not in (b'100644', b'100755') or kind != b'blob':
            exclusions['non_regular_file'] += 1
            continue
        path = raw_path.decode('utf-8', 'surrogateescape')
        if not _eligible(path):
            exclusions['excluded_path'] += 1
            continue
        lang = {'.rs': 'rust', '.go': 'go', '.lean': 'lean', '.c': 'c', '.h': 'header',
                '.py': 'python'}[PurePosixPath(path).suffix]
        if (os.environ.get('DIFFO_JULIA_SOURCE') and lang == 'lean'
                and not any(p.lower() in ('proof', 'proofs') for p in PurePosixPath(path).parts)):
            julia_files[path] = oid.decode('ascii'), int(size)
        if int(size) > MAX_FILE_BYTES or seen[lang] >= MAX_FILES_PER_LANGUAGE:
            exclusions['file_limit'] += 1
            continue
        seen[lang] += 1
        if lang == 'python':
            python_blobs[PurePosixPath(path)] = oid.decode('ascii')
            continue
        try:
            source = read('cat-file', 'blob', oid.decode('ascii')).decode('utf-8')
            if '\0' in source:
                raise ValueError('binary source')
            mask = _mask(source, 'go' if lang in ('c', 'header') else lang)
            if lang == 'lean' and os.environ.get('DIFFO_INTERVAL_SOURCE'):
                interval_files[path] = source, mask
            if lang == 'header':
                headers[path] = [(name, dict(data, header=path))
                                 for name, data in digits.contracts(source, mask)]
                continue
            if lang == 'c':
                c_sources.append((source, mask, path))
                continue
            newlines = [m.start() for m in re.finditer('\n', source)]
            if lang == 'rust':
                items = _rust(source, mask, path, exclusions, newlines, blocked)
            elif lang == 'go':
                items = _go(source, mask, path, exclusions, newlines)
            else:
                items = _lean(source, mask, path, exclusions, newlines, candidates, records, definitions,
                              cycle_files=cycle_files if '×ˢ' in mask and 'inductive ' in mask else None)
            for item in items:
                if retained[lang] < MAX_ENDPOINTS_PER_LANGUAGE:
                    endpoints.append(item)
                    retained[lang] += 1
                else:
                    exclusions['endpoint_limit'] += 1
        except ValueError:
            exclusions['unreadable_syntax_or_encoding'] += 1
    kept = []
    c_items = []
    for source, mask, path in c_sources:
        try:
            pairs = _delimiters(mask)
        except ValueError:
            exclusions['unreadable_syntax_or_encoding'] += 1
            continue
        newlines = [m.start() for m in re.finditer('\n', source)]
        for name, start, body, end, metadata in digits.c_functions(source, mask, path, pairs, headers):
            item = _endpoint('c', path, name, [digits.INPUT], digits.OUTPUT, source, start,
                             body, end, exclusions, newlines)
            if item and len(c_items) < MAX_ENDPOINTS_PER_LANGUAGE:
                c_items.append(dict(item, **metadata))
    endpoints.extend(c_items)
    for item in digits.lean_items(c_items, candidates, records, roots, definitions):
        if retained['lean'] < MAX_ENDPOINTS_PER_LANGUAGE:
            endpoints.append(item)
            retained['lean'] += 1
        else:
            exclusions['endpoint_limit'] += 1
    models = [item for path, local, unions in cycle_files
              for item in cycles.lean_items(path, local, unions, roots, definitions)]
    if models and python_blobs:
        files = {}
        for path, oid in python_blobs.items():
            try:
                files[path] = read('cat-file', 'blob', oid).decode('utf-8')
            except UnicodeDecodeError:
                exclusions['unreadable_syntax_or_encoding'] += 1
        originals = list(cycles.python_items(files))
        if originals:
            for lang, group in [('python', originals), ('lean', models)]:
                budget = MAX_ENDPOINTS_PER_LANGUAGE - retained[lang]
                endpoints.extend(group[:budget])
                if len(group) > budget:
                    exclusions['endpoint_limit'] += len(group) - budget
    endpoints.extend(julia.discover(project, revision, julia_files, roots, _julia_models, exclusions))
    kept.extend(intervals.discover(project, revision, interval_files, roots, _mask, _delimiters, _eligible, exclusions))
    for item in endpoints:
        path = PurePosixPath(item['path'])
        if item['language'] == 'rust' and (path in blocked or any(p in blocked for p in path.parents)):
            exclusions['inaccessible_module'] += 1
        else:
            kept.append(item)
    return {'revision': revision, 'endpoints': kept, 'exclusions': dict(exclusions),
            'limits': {'file_bytes': MAX_FILE_BYTES, 'files_per_language': MAX_FILES_PER_LANGUAGE,
                       'julia_scan_bytes': julia.MAX_SCAN, 'julia_scan_files': julia.MAX_SCAN_FILES,
                       'julia_file_bytes': julia.MAX_FILE, 'julia_model_files': julia.MAX_MODEL_FILES,
                       'julia_pairs': julia.MAX_PAIRS,
                       'snippet_bytes': MAX_SNIPPET_BYTES, 'endpoints_per_language': MAX_ENDPOINTS_PER_LANGUAGE,
                       'inputs': MAX_ARGS, 'tree_bytes': MAX_TREE_BYTES}}
