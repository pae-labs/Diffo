"""Source evidence for the exact alternating-cycle → full constraint multiset profile."""
import ast
from pathlib import PurePosixPath
import re


INPUT = 'alternating-cycle'
OUTPUT = 'constraint-rows'
DOMAIN = ('One closed alternating cycle: 2, 4, 6 or 8 integer positions, even indices in [1,8], '
          'odd indices in [-8,0]. Use the cyclic absolute differences as exact sector lengths '
          'with zero tolerance, or use the positions directly. Compare the multiset of complete '
          'tagged rows, retaining their crease indices, covering index and ordered term pairs.')
ID = r'[A-Za-z_][A-Za-z0-9_]*'
VAR = r'[^\W\d]\w*'

UNION = re.compile(rf'\s*({ID})\.({ID})\s*∪\s*\1\.({ID})\s*')
RECEIVER_BINDER = re.compile(rf'variable\s+\(\s*({ID})\s*:\s*({ID}(?:\.{ID})*)\s+{VAR}\s+{VAR}\s*\)')

def _item(lang, path, name, line, source, body, **metadata):
    return dict(id=f'{lang}:{path}:{line}:{name}', language=lang, path=str(path), name=name,
                line=line, inputs=[INPUT], output=OUTPUT, source=source, body=body,
                comparison_domain=DOMAIN, **metadata)


def _fields(decl):
    # Identify a finite carrier, its position map and the two proof obligations.
    parts = re.split(rf'^ +({ID}) *: *', decl, flags=re.M)
    if len(parts) != 9 or not parts[0].startswith(('structure ', 'public structure ')):
        return None
    carrier, ctype, pos, ptype, card, cproof, zig, zproof = parts[1:]
    index = re.fullmatch(rf'Finset\s+({VAR})', ctype.strip())
    if not index or not re.fullmatch(rf'{index[1]}\s*→\s*{VAR}', ptype.strip()):
        return None
    if not re.fullmatch(rf'2\s*≤\s*{carrier}\.card', cproof.strip()):
        return None
    k = re.match(rf'∀\s+({VAR})\s*∈\s*{carrier}\s*,', zproof)
    if not k or zproof.count('∧') != 2 or zproof.count('∨') != 1 or zproof.count('<') != 4:
        return None
    neighbors = set(re.findall(rf'\b{pos}\s*\(\s*({ID})\s+{carrier}\s+{k[1]}\s*\)', zproof))
    if len(neighbors) == 2:
        return carrier, pos, card, zig, neighbors
    return None


def _ctors(decl):
    if not decl.startswith(('inductive ', 'public inductive ')):
        return {}
    names = {}
    for line in decl.splitlines():
        if line.lstrip().startswith('|'):
            branch = re.fullmatch(rf'\s*\|\s*({ID})\s*\(([\w\s\']+)\s*:\s*{VAR}\)', line)
            if not branch:
                return {}
            arity = len(branch[2].split())
            if arity in names:
                return {}
            names[arity] = branch[1]
    return names if set(names) == {3, 4} else {}


def lean_items(path, local, locations, roots, definitions):
    """Resolve a union to both source enumerators and to its own row eliminator."""
    rel = PurePosixPath(path)
    root = next((r for r in rel.parents if r in roots), None)
    if root is None:
        return
    module = rel.relative_to(root).with_suffix('').parts
    if not all(re.fullmatch(ID, part) for part in module):
        return
    decls = {k: v for k, v in local.items() if v and not v[1].startswith('private ')}
    for name, (line, body, (rtype, binder)) in locations.items():
        if name not in decls:
            continue
        decl, mask = decls[name]
        head, _, expr = mask.partition(':=')
        result = re.fullmatch(rf'(?:public\s+)?def\s+{ID}\s*:\s*Finset\s*\(\s*({ID})\s+({VAR})\s*\)\s*', head)
        union = UNION.fullmatch(expr)
        if not result or not union or union[2] == union[3]:
            continue
        receiver = name.rpartition('.')[0]
        parent = receiver.rpartition('.')[0]
        prefix = parent + '.' if parent else ''
        row = prefix + result[1]
        fields = _fields(decls.get(receiver, ('', ''))[1])
        constructors = _ctors(decls.get(row, ('', ''))[1])
        if not fields or not constructors:
            continue
        terms = [n for n, (_, d) in decls.items() if n.rpartition('.')[0] == row and re.match(
            rf'(?:public\s+)?def\s+{ID}\s*:\s*{result[1]}\s+({VAR})\s*→\s*List\s*\(\s*\1\s*×\s*\1\s*\)', d)
                 and all(re.search(rf'^\s*\|\s*\.?{c}\b', d, re.M) for c in constructors.values())]
        if len(terms) != 1:
            continue
        carrier, pos, card, zig, neighbors = fields
        if rtype not in (receiver, receiver.rpartition('.')[2]):
            continue
        obj = union[1]
        grid = rf'{obj}\.{carrier}\s*×ˢ\s*{obj}\.{carrier}\b'
        arms = [f'{receiver}.{branch}' for branch in union.group(2, 3)]
        bodies = [decls.get(n, ('', ''))[1].partition(':=')[2] for n in arms]
        if not all(re.search(grid, b) and '.filter' in b and '.image' in b for b in bodies):
            continue
        tags = [{c for c in constructors.values() if re.search(rf'\b{result[1]}\.{c}\b', b)} for b in bodies]
        if any(f'{obj}.{pos}' not in b or '<' not in b or
               (constructors[4] in t and not re.search(r'(?<![<>=:])=(?!>)', b))
               for b, t in zip(bodies, tags)):
            continue
        if {frozenset(t) for t in tags} != {frozenset([c]) for c in constructors.values()}:
            continue
        # The common neighbor used by both constructed rows is the successor;
        # its partner in the walk's extrema proof is the predecessor.
        successors = [n for n in neighbors if all(re.search(rf'\b{n}\s+{obj}\.{carrier}\b', b.partition('.image')[2]) for b in bodies)]
        if len(successors) != 1:
            continue
        nxt = successors[0]
        prv, = neighbors - {nxt}
        if not all(definitions.get(prefix + n) for n in neighbors):
            continue
        helpers = [decls[n][0] for n in [*arms, terms[0]]]
        projected = {p for b in bodies for p in re.findall(rf'\b{obj}\.({ID})', b)} - {carrier, pos}
        if not all(f'{receiver}.{p}' in decls for p in projected):
            continue
        helpers.extend(decls[f'{receiver}.{p}'][0] for p in sorted(projected))
        helpers.extend(definitions[prefix + n] for n in (prv, nxt))
        yield _item('lean', path, name, line, decl, body, root=str(root), module='.'.join(module),
                    receiver=receiver, row_type=row, tt_ctor=row + '.' + constructors[3],
                    tc_ctor=row + '.' + constructors[4], terms=terms[0], prv=prefix + prv, nxt=prefix + nxt,
                    carrier_field=carrier, position_field=pos, cardinality_field=card, zig_field=zig,
                    source_inputs=[receiver], source_output=f'Finset ({result[1]} {result[2]})',
                    binding_evidence='\n'.join([binder, decls[receiver][0], decls[row][0]]),
                    possible_local_helpers=helpers)


def _head(node):
    if isinstance(node, ast.Name):
        return node.id
    if isinstance(node, ast.Attribute):
        return node.attr
    return None


def _imports(tree):
    return {a.asname or a.name: (s.level, s.module or '', a.name) for s in tree.body
            if isinstance(s, ast.ImportFrom) for a in s.names}


def _classes(tree):
    return {s.name: s for s in tree.body if isinstance(s, ast.ClassDef)}


def _methods(cls):
    return {s.name: s for s in cls.body if isinstance(s, ast.FunctionDef)}


def _is_import(node, imports, module, symbol):
    return ((isinstance(node, ast.Name) and imports.get(node.id) == (0, module, symbol)) or
            (isinstance(node, ast.Attribute) and isinstance(node.value, ast.Name) and
             node.value.id == module and node.attr == symbol))


def _constructor(init):
    args = init.args
    if (len(args.args) != 2 or args.posonlyargs or args.vararg or args.kwarg or args.defaults or
            any(d is None for d in args.kw_defaults)):
        return None
    annotation = args.args[1].annotation
    if isinstance(annotation, ast.Subscript):
        if _head(annotation.slice) != 'int':
            return None
        annotation = annotation.value
    if _head(annotation) not in {'Sequence', 'list', 'List'}:
        return None
    zeros = [a.arg for a, d in zip(args.kwonlyargs, args.kw_defaults) if isinstance(d, ast.Constant)
             and type(d.value) is int and d.value == 0]
    nodes = list(ast.walk(init))
    switches = (n.test for n in nodes if isinstance(n, (ast.If, ast.IfExp)))
    by_parity = any(isinstance(b, ast.BinOp) and isinstance(b.op, ast.Mod) and
                    isinstance(b.right, ast.Constant) and b.right.value == 2
                    for test in switches for b in ast.walk(test))
    if len(zeros) == 1 and by_parity and any(isinstance(n, (ast.Sub, ast.USub)) for n in nodes):
        return zeros[0]
    return None


def _literal_values(node):
    return node.elts if isinstance(node, (ast.Tuple, ast.List)) else ()


def _schema(prop, alias, fields):
    """Infer roles from both tagged constructors, not the names/order of fields."""
    nodes = list(ast.walk(prop))
    if not ({ast.Lt, ast.Eq, ast.For} <= {type(n) for n in nodes}
            and any(isinstance(n, ast.Call) and _head(n.func) == 'range' for n in nodes)):
        return None
    returned = {n.value.id for n in nodes if isinstance(n, ast.Return) and isinstance(n.value, ast.Name)}
    variants = {}
    for call in (n for n in nodes if isinstance(n, ast.Call) and isinstance(n.func, ast.Attribute)
                 and n.func.attr == 'append' and isinstance(n.func.value, ast.Name) and n.func.value.id in returned):
        if len(call.args) != 1 or not isinstance(call.args[0], ast.Call):
            return None
        row = call.args[0]
        if _head(row.func) != alias or len(row.args) + len(row.keywords) != 4:
            return None
        values = dict(zip(fields, row.args))
        values.update({k.arg: k.value for k in row.keywords})
        if len(values) != 4 or not values.keys() <= set(fields):
            return None
        tags = [f for f, v in values.items() if isinstance(v, ast.Constant) and isinstance(v.value, str)]
        hinges = [f for f, v in values.items() if len(_literal_values(v)) in (1, 2) and
                  all(isinstance(x, ast.Name) for x in _literal_values(v))]
        pairs = [f for f, v in values.items() if len(_literal_values(v)) in (2, 4) and
                 all(len(_literal_values(x)) == 2 for x in _literal_values(v))]
        if not (len(tags) == len(hinges) == len(pairs) == 1):
            return None
        tag, hinge, terms = tags[0], hinges[0], pairs[0]
        cover, = values.keys() - {tag, hinge, terms}
        arity = len(_literal_values(values[hinge]))
        if (arity in variants or len(_literal_values(values[terms])) != 2 * arity or
                (arity == 1 and not isinstance(values[cover], ast.Name)) or
                (arity == 2 and not (isinstance(values[cover], ast.Constant) and values[cover].value is None))):
            return None
        variants[arity] = ((tag, hinge, cover, terms), values[tag].value)
    if set(variants) == {1, 2}:
        (roles, tt), (other, tc) = variants[1], variants[2]
        if roles == other and tt != tc and all(isinstance(t, str) and 0 < len(t) <= 64 for t in (tt, tc)):
            return dict(zip(('kind_field', 'creases_field', 'tortilla_field', 'terms_field'), roles), tt_tag=tt, tc_tag=tc)
    return None


def _context(tree, methods, init, prop, record):
    # Restrict this discovery profile to ordinary scalar/list computation. This
    # is evidence about the callable, not a trust decision about importing code.
    builtins = {'abs', 'any', 'all', 'bool', 'enumerate', 'float', 'int', 'isinstance', 'len', 'list',
                'max', 'min', 'range', 'set', 'sorted', 'str', 'sum', 'tuple', 'zip', 'ValueError'}
    functions = {s.name: s for s in tree.body if isinstance(s, ast.FunctionDef)}
    errors = {n for n, c in _classes(tree).items() if any(_head(b) == 'ValueError' for b in c.bases)}
    allowed = builtins | errors | {record} | {n for n, origin in _imports(tree).items() if origin in
                                              {(0, 'itertools', 'combinations'), (0, 'fractions', 'Fraction')}}
    todo, seen = [prop, init], {}
    while todo:
        fn = todo.pop()
        if fn in seen:
            continue
        seen[fn] = True
        for node in ast.walk(fn):
            if isinstance(node, (ast.Import, ast.ImportFrom, ast.Global, ast.Nonlocal, ast.With, ast.Await)):
                return None
            if not isinstance(node, ast.Call):
                continue
            callee = node.func
            if isinstance(callee, ast.Name):
                if callee.id in functions:
                    todo.append(functions[callee.id])
                elif callee.id not in allowed:
                    return None
            elif isinstance(callee, ast.Attribute):
                if (fn.args.args and isinstance(callee.value, ast.Name) and
                        callee.value.id == fn.args.args[0].arg and callee.attr in methods):
                    todo.append(methods[callee.attr])
                elif callee.attr != 'append':
                    return None
            else:
                return None
    return [fn for fn in seen if fn is not prop]


def _module(path, paths):
    root = path.parent
    while root.parts and root / '__init__.py' in paths:
        root = root.parent
    parts = path.relative_to(root).with_suffix('').parts
    if all(re.fullmatch(ID, p) for p in parts):
        return root, '.'.join(parts)
    return None


def python_items(files):
    """Read bounded Git blob text only; resolve a result class in its import scope."""
    trees = {}

    def parse(path):
        if path not in trees:
            try:
                trees[path] = ast.parse(files[path])
            except (ValueError, SyntaxError, RecursionError):
                trees[path] = None
        return trees[path]

    for path, src in files.items():
        if 'cached_property' not in src or not (location := _module(path, files)) or not (tree := parse(path)):
            continue
        root, module = location
        imports = _imports(tree)
        for name, cls in _classes(tree).items():
            methods = _methods(cls)
            if name.startswith('_') or '__init__' not in methods or not (tol := _constructor(methods['__init__'])):
                continue
            for attr, prop in methods.items():
                ann = prop.returns
                if (attr.startswith('_') or len(prop.decorator_list) != 1 or
                        not _is_import(prop.decorator_list[0], imports, 'functools', 'cached_property') or
                        not isinstance(ann, ast.Subscript) or _head(ann.value) not in {'List', 'list', 'Sequence'} or
                        not isinstance(ann.slice, ast.Name) or len(prop.args.args) != 1):
                    continue
                alias = ann.slice.id
                row_name, row_path = alias, path
                if alias in imports:
                    level, mod, row_name = imports[alias]
                    if level > len(path.relative_to(root).parts) or not mod:
                        continue
                    base = path.parents[level - 1] if level else root
                    row_path = base.joinpath(*mod.split('.')).with_suffix('.py')
                if row_path not in files or not (row_tree := parse(row_path)):
                    continue
                row = _classes(row_tree).get(row_name)
                if not row or not any(_is_import(d.func if isinstance(d, ast.Call) else d, _imports(row_tree),
                                                  'dataclasses', 'dataclass') for d in row.decorator_list):
                    continue
                members = [m for m in row.body if isinstance(m, ast.AnnAssign) and isinstance(m.target, ast.Name)]
                schema = _schema(prop, alias, [m.target.id for m in members])
                if not schema:
                    continue
                helpers = _context(tree, methods, methods['__init__'], prop, alias)
                if helpers is None:
                    continue
                source = ast.get_source_segment(src, prop)
                lines = src.splitlines()
                body = '\n'.join(lines[prop.body[0].lineno - 1:prop.end_lineno]).strip()
                row_src = files[row_path]
                evidence = '\n'.join([row_src.splitlines()[row.lineno - 1], *[ast.get_source_segment(row_src, m) for m in members]])
                yield _item('python', path, name + '.' + attr, prop.lineno, source, body,
                            module=module, source_root=str(root), receiver=name, qualified_receiver=f'{module}.{name}',
                            property=attr, tolerance=tol,
                            source_inputs=[ast.unparse(methods['__init__'].args.args[1].annotation)],
                            source_output=ast.unparse(ann), binding_evidence=evidence,
                            possible_local_helpers=[ast.get_source_segment(src, fn) for fn in helpers], **schema)
