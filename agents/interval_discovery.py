"""Source-only evidence for a bounded inclusive integer set insertion trace."""
import os
from pathlib import Path, PurePosixPath
import re
import subprocess
import tomllib

from julia_discovery import _git

INPUT = 'interval-sequence'
OUTPUT = 'interval-trace'
DOMAIN = ('From an empty set, insert up to eight inclusive signed integer intervals with endpoints '
          'in [-127,127], including reversed pairs. After each insertion compare the change flag '
          'and the complete ordered list of inclusive ranges.')
ID = r'[A-Za-z_][A-Za-z_0-9]*'
MIRROR = re.compile(r'^(?=[^\n]*\b(?:Rust|upstream|production)\b)(?=[^\n]*\b(?:mirror\w*|follow\w*|port(?:ed)?|reimplement\w*|translat\w*)\b)[^\n]{1,320}$', re.I | re.M)
EFFECT = re.compile(r'\b(?:unsafe|extern|static|std\s*::\s*(?:fs|io|net|process|env|thread|time|sync))\b|\b(?!debug_assert!|assert!)\w+!')


def _remote(url):
    m = re.fullmatch(r'(?:https://|ssh://git@|git@)([\w.-]+)[:/]([\w.-]+)/([\w.-]+?)(?:\.git)?/?', url)
    if not m:
        raise ValueError('expected canonical model and original remotes')
    host, owner, repo = (x.lower() for x in m.groups())
    return host, owner, repo


def historical_pin(project, revision, root):
    def git(p, *args):
        return _git(p, *args).stdout.decode().strip()

    model = _remote(git(project, 'config', '--get', 'remote.origin.url'))
    upstream = _remote(git(root, 'config', '--get', 'remote.origin.url'))
    stem = re.sub(r'[-_.]lean(?:4)?$', '', model[2])
    if (root == project.resolve() or upstream != (*model[:2], stem) or
            git(root, 'rev-parse', '--show-prefix') or git(root, 'rev-parse', '--is-shallow-repository') != 'false'):
        raise ValueError('unrelated original or incomplete history')
    cutoff = int(git(project, 'show', '-s', '--format=%ct', revision))
    tip = git(root, 'rev-parse', '--verify', 'refs/remotes/origin/HEAD^{commit}')
    history = git(root, 'rev-list', '--first-parent', '--timestamp', tip)
    selected = next((pin for stamp, pin in (line.split() for line in history.splitlines()) if int(stamp) <= cutoff), None)
    if not selected or git(root, 'rev-parse', '--verify', 'HEAD^{commit}') != selected:
        raise ValueError('original HEAD must equal historical first-parent selection')
    return selected, dict(original_remote='/'.join(upstream), reference_tip=tip, model_revision=revision,
                          model_cutoff=cutoff, selection='first-parent at or before model committer time; not model-endorsed')


def _entry(lang, path, name, text, start, body, end, **metadata):
    line = text.count('\n', 0, start) + 1
    return dict(id=f'{lang}:{path}:{line}:{name}', language=lang, path=path, line=line, name=name,
                inputs=[INPUT], output=OUTPUT, comparison_domain=DOMAIN, source=text[start:end],
                body=text[body:end - (lang == 'rust')].strip(), **metadata)


def _models(files, roots):
    # Only top-level two-field records, with the range subtype and a list ordering proof.
    structs, subtypes = {}, {}
    for _, mask in files.values():
        for m in re.finditer(rf'^structure ({ID}) where\n((?:[ \t]+[^\n]*\n)+)', mask, re.M):
            fields = re.findall(rf'^  ({ID})\s*:\s*(.+)$', m[2], re.M)
            structs[m[1]] = fields if m[1] not in structs else []
        for m in re.finditer(rf'^abbrev ({ID}) := \{{\s*{ID}\s*:\s*({ID})\s*//', mask, re.M):
            subtypes[m[1]] = m[2] if m[1] not in subtypes else None
    for path, (text, mask) in files.items():
        mirror = next((m[0].strip() for m in MIRROR.finditer(text, 0, 8192)
                       if not mask[m.start():m.end()].strip()), '')
        modules = [PurePosixPath(path).relative_to(r).with_suffix('').parts for r in roots if PurePosixPath(path).is_relative_to(r)]
        if len(modules) != 1 or not all(re.fullmatch(ID, part) for part in modules[0]):
            continue
        for m in re.finditer(rf'^def ({ID}) \(({ID}) : ({ID})\) \(({ID}) : ({ID})\) : \3 :=', mask, re.M):
            fn, s, state, r, interval = m.groups()
            sf, rf = structs.get(state, []), structs.get(interval, [])
            if len(sf) != 2 or len(rf) != 2 or [ty.strip() for _, ty in rf] != ['Int', 'Int']:
                continue
            ranges, list_ty = sf[0]
            elem = re.fullmatch(rf'List ({ID})', list_ty.strip())
            if not elem or subtypes.get(elem[1]) != interval or not re.fullmatch(rf'List\.Pairwise .+\b{ranges}', sf[1][1].strip()):
                continue
            scopes = []
            for cmd in re.finditer(rf'^(namespace|section|end)(?: +({ID}(?:\.{ID})*))?[ \t]*$', mask[:m.start()], re.M):
                if cmd[1] != 'end':
                    scopes.append(cmd[2] if cmd[1] == 'namespace' else '')
                elif scopes:
                    scopes.pop()
            following = re.search(r'\n(?=[^\s])', mask[m.end():])
            end = m.end() + (following.start() if following else len(mask) - m.end())
            end = len(mask[:end].rstrip())
            body = mask[m.end():end]
            lo, hi = (x[0] for x in rf)
            if (not 0 < end - m.start() <= 4096 or not body.strip() or
                    re.search(r'\b(?:unsafe|unsafeCast|IO|sorry|admit|panic|dbg_trace|run_tac)\b', body)):
                continue
            # File-level mirror prose is not enough: bind this particular function
            # to a declared interpretation of the result as a union, not a deletion.
            union = re.search(
                rf'^(?:theorem|lemma) {ID} \(({ID}) : {state}\) \(({ID}) : {interval}\) :\s*'
                rf'\({fn} \1 \2\)\.({ID}) = \1\.\3 ∪ \2\.{ID} :=', mask, re.M)
            if not union:
                continue
            yield _entry('lean', path, '.'.join(x for x in [*scopes, fn] if x), text, m.start(), m.end(), end,
                         module='.'.join(modules[0]), state_type=state, range_type=interval,
                         ranges_field=ranges, lo_field=lo, hi_field=hi,
                         binding_evidence='\n'.join(filter(None, (mirror, text[union.start():union.end()]))))


def _docs(text, start):
    lines = []
    for line in reversed(text[max(0, start - 8192):start].splitlines()):
        line = line.strip()
        if line.startswith('///'):
            lines.append(line[3:].strip())
        elif line and not line.startswith('#['):
            break
    return '\n'.join(reversed(lines)).partition('# Examples')[0].strip()


def _helpers(text, mask, body, end, methods):
    """Attach bounded local receiver-call evidence; reject unresolved/effectful helpers."""
    pending = [(body, end)]
    helpers = {}
    size = 0
    while pending:
        a, z = pending.pop()
        code = mask[a:z]
        if EFFECT.search(code):
            return None
        for name in sorted(set(re.findall(rf'\bself\s*\.\s*({ID})\s*\(', code)) - helpers.keys()):
            if not methods.get(name):
                return None
            start, inner, stop = methods[name]
            size += stop - start
            if size > 5200 or len(helpers) >= 12:
                return None
            helpers[name] = text[start:stop]
            pending.append((inner, stop))
    return list(helpers.values())


def _original(root, pin, provenance, mask_fn, delimiters, eligible):
    tree = _git(root, 'ls-tree', '-rlz', pin).stdout
    files = {}
    for row in tree.split(b'\0'):
        if not row:
            continue
        meta, path = row.split(b'\t', 1)
        mode, kind, oid, size = meta.split()
        path = os.fsdecode(path)
        if (mode not in (b'100644', b'100755') or int(size) > 262144 or
                not (path == 'Cargo.toml' or (path.startswith('src/') and path.endswith('.rs') and eligible(path)))):
            continue
        if len(files) >= 128:
            return
        files[path] = _git(root, 'cat-file', 'blob', oid.decode()).stdout.decode()
    manifest = tomllib.loads(files.pop('Cargo.toml', ''))
    if not manifest.get('package', {}).get('name'):
        return
    libpath = manifest.get('lib', {}).get('path', 'src/lib.rs')
    masked = {path: mask_fn(text, 'rust') for path, text in files.items()}
    lib = masked.get(libpath, '')
    for path, mask in masked.items():
        if '&mut self' not in mask or 'RangeInclusive' not in mask:
            continue
        pairs = delimiters(mask)
        for impl in re.finditer(rf'^impl<({ID}):\s*{ID}>\s+({ID})<\1>\s*\{{', mask, re.M):
            t, cls = impl.groups()
            block = mask[impl.end():pairs[impl.end()-1]]
            if not re.search(rf'pub struct {cls}<', mask):
                continue
            module = PurePosixPath(path).stem
            if path != libpath and not re.search(rf'pub use (?:crate::)?{module}::(?:{cls}\s*;|\{{[^}}]*\b{cls}\b[^}}]*\}})', lib):
                continue
            text = files[path]
            ctors = []
            for c in re.finditer(rf'pub fn ({ID})\(\)\s*->\s*Self\s*\{{', block):
                body = impl.end() + c.end()
                if (re.search(r'\bempty\b', _docs(text, impl.end() + c.start()), re.I)
                        and not EFFECT.search(mask[body:pairs[body - 1]])):
                    ctors.append(c[1])
            observers = []
            for o in re.finditer(rf'pub fn ({ID})\(&self\)\s*->\s*([^{{;]+)\{{', block):
                body = impl.end() + o.end()
                if EFFECT.search(mask[body:pairs[body - 1]]) or not re.search(
                        r'\b(?:sorted|ascending|ordered)\b', _docs(text, impl.end() + o.start()), re.I):
                    continue
                direct = re.fullmatch(rf'impl\s+Iterator\s*<\s*Item\s*=\s*RangeInclusive<{t}>\s*>', o[2].strip())
                named = re.fullmatch(rf"({ID})\s*<'_,\s*{t}>", o[2].strip())
                if direct or (named and any(re.search(rf"Iterator for {named[1]}<'_,\s*{t}>\s*\{{\s*type Item\s*=\s*RangeInclusive<{t}>;", src)
                                            for src in masked.values())):
                    observers.append(o[1])
            if len(ctors) != 1 or len(observers) != 1:
                continue
            methods = {}
            for f in re.finditer(rf'\bfn ({ID})\s*\([^()]*\)[^;{{}}]*\{{', block):
                body = impl.end() + f.end()
                methods[f[1]] = None if f[1] in methods else (impl.end() + f.start(), body, pairs[body - 1] + 1)
            for m in re.finditer(rf'pub fn ({ID})\(&mut self, ({ID}): RangeInclusive<{t}>\) -> bool\s*\{{', block):
                start, body = impl.end()+m.start(), impl.end()+m.end()
                end = pairs[body-1]+1
                docs = _docs(text, start)
                lead = docs.partition('\n\n')[0]
                if re.search(r'\b(?:remov|delet|subtract|toggle|clear|exclud)\w*\b', lead, re.I):
                    continue
                if (end - start > 4096 or not re.search(r'\b(?:add|insert|union|include)\w*\b', docs, re.I)
                        or not re.search(r'\b(?:interval|range)s?\b', docs, re.I)
                        or not re.search(r'\b(?:change\w*|newly|previously|already)\b', docs, re.I)):
                    continue
                helpers = _helpers(text, mask, body, end, methods)
                if helpers is None:
                    continue
                yield _entry('rust', path, f'{cls}::{m[1]}', text, start, body, end, upstream_revision=pin,
                             provenance=provenance, source_root=str(root), receiver_type=cls, method=m[1],
                             manifest='Cargo.toml', constructor=ctors[0], observer=observers[0],
                             possible_local_helpers=helpers, binding_evidence=docs[:900])


def discover(project, revision, files, roots, mask_fn, delimiters, eligible, exclusions):
    external = os.environ.get('DIFFO_INTERVAL_SOURCE')
    if not external:
        return []
    try:
        root = Path(external).resolve(strict=True)
        pin, provenance = historical_pin(project, revision, root)
        models = list(_models(files, roots))
        if not models or len(models) > 32:
            return []
        originals = list(_original(root, pin, provenance, mask_fn, delimiters, eligible))
        return originals + models if 0 < len(originals) <= 16 else []
    except (ValueError, OSError, subprocess.SubprocessError):
        exclusions['interval_source_unavailable'] += 1
        return []
