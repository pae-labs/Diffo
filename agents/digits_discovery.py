"""Conservative source contracts for the positive binary64 output-buffer profile."""
import re
from pathlib import PurePosixPath


ID = r'[A-Za-z_][A-Za-z_0-9]*'
QUAL = rf'{ID}(?:\.{ID})*'
INPUT = 'positive-f64-bits'
OUTPUT = 'decimal-digits-out'
DOMAIN = ('Positive finite nonzero binary64 bit patterns 1..0x7fefffffffffffff. '
          'Compare returned digit count, exact decimal digit string, and decimal point. '
          'Use bits, mode 0, and 0 for the unused precision argument in Lean.')
_SIG = re.compile(rf'^int\s+({ID})\s*\(\s*double\s+({ID})\s*,\s*char\s*\*\s*({ID})\s*,'
                  rf'\s*int\s*\*\s*({ID})\s*\)\s*([;{{])', re.M)
_APPLY = re.compile(rf'(?<![\w.])({ID}(?:\.{ID})+)\s+({ID})\s+0\s+({ID}|0)\b')


def _comment(source, start):
    """Only the immediately preceding block comment, never another declaration's prose."""
    prefix = source[max(0, start - 4096):start].rstrip()
    if not prefix.endswith('*/'):
        return ''
    begin = prefix.rfind('/*')
    return prefix[begin:] if begin >= 0 and '*/' not in prefix[begin:-2] else ''


def _public_signatures(mask):
    pos = depth = 0
    for sig in _SIG.finditer(mask):
        preceding = mask[pos:sig.start()].rstrip()
        depth += preceding.count('{') - preceding.count('}')
        pos = sig.start()
        if depth:
            continue
        # A comment between `static` and `int` does not create a public definition.
        if (not preceding or preceding.endswith((';', '}'))
                or preceding.rsplit('\n', 1)[-1].lstrip().startswith('#')):
            yield sig


def contracts(source, mask):
    for sig in _public_signatures(mask):
        name, x, buf, point, terminator = sig.groups()
        if terminator != ';':
            continue
        evidence = _comment(source, sig.start())
        prose = re.sub(r'\s*\n\s*\*?\s*', ' ', evidence)
        capacity = re.search(rf'\b{buf}\b[\s(:]*(?:(?:must (?:have|hold)|requires) )?at least ({ID}) bytes\b', prose)
        count = re.search(r'\breturns n, from 1 to ([1-9][0-9]{0,2})\b', prose, re.I)
        returns_digits = count or re.search(r'\breturns (?:the )?(?:number of digits|digit count)\b', prose, re.I)
        point_contract = (re.search(rf'\bsets \*{point}\b', prose) and re.search(rf'\b10\^{point}\b', prose)
                          or re.search(rf'\b(?:sets|writes) (?:the )?decimal point (?:in|to) \*{point}\b', prose))
        if (not capacity or not returns_digits or not re.search(r'\bmode 0\b', prose, re.I)
                or not re.search(r'\bdecimal digits\b', prose, re.I)
                or not re.search(rf'\bpositive,? finite,? (?:and )?nonzero (?:double|binary64) {x}\b', prose, re.I)
                or not point_contract):
            continue
        macro = capacity[1]
        directives = list(re.finditer(rf'^[ \t]*#[ \t]*(define|undef)[ \t]+{macro}\b([^\n]*)', mask, re.M))
        if len(directives) != 1 or directives[0][1] != 'define':
            continue
        directive = directives[0]
        if not re.fullmatch(r'\s*[1-9][0-9]{0,2}\s*', directive[2]):
            continue
        size = int(directive[2])
        if 2 <= size <= 257 and (not count or int(count[1]) < size):
            yield name, dict(capacity_macro=macro, capacity=size,
                             contract_evidence=source[directive.start():directive.end()] + '\n' +
                             evidence + '\n' + source[sig.start():sig.end()])


def c_functions(source, mask, path, pairs, headers):
    includes = set()
    for line in re.finditer(r'^\s*#\s*include\s+"([A-Za-z_0-9./-]+)"[ \t]*$', source, re.M):
        if '#include' in re.sub(r'\s+', '', mask[line.start():line.end()]):
            includes.add(str(PurePosixPath(path).parent / line[1]))
    for sig in _public_signatures(mask):
        if sig[5] != '{':
            continue
        binding = _comment(source, sig.start())
        calls = _APPLY.findall(binding)
        matches = [c for h in includes for name, c in headers.get(h, ()) if name == sig[1]]
        if len(calls) != 1 or len(matches) != 1:
            continue
        start, end = sig.start(), pairs[sig.end() - 1] + 1
        helpers = []
        calls_in_body = set(re.findall(rf'\b({ID})\s*\(', mask[sig.end():end]))
        for helper in re.finditer(rf'^static\s+(?:struct\s+)?{ID}\s+({ID})\s*\([^()]*\)\s*\{{', mask, re.M):
            if helper[1] in calls_in_body:
                text = source[helper.start():pairs[helper.end() - 1] + 1]
                if len(text.encode()) <= 2048 and sum(len(t.encode()) for t in helpers) + len(text.encode()) <= 3072:
                    helpers.append(text)
        yield (sig[1], start, sig.end(), end, dict(matches[0], lean_binding=calls[0][0],
               binding_evidence=binding, source_inputs=['double', 'char *', 'int *'], source_output='int',
               comparison_domain=DOMAIN, possible_local_helpers=helpers))


def record_fields(text):
    lines = text.splitlines()
    if not re.fullmatch(rf'(?:public )?structure {QUAL} where\s*', lines[0]) or len(lines) != 4:
        return None
    roles = {'String': 'digits', 'Int': 'decpt', 'ℤ': 'decpt', 'Bool': 'sign'}
    fields = {}
    for line in lines[1:]:
        field = re.fullmatch(rf'\s+({ID})\s*:\s*(String|Int|ℤ|Bool)\s*', line)
        if not field:
            return None
        fields[roles[field[2]]] = field[1]
    return fields if len(fields) == len(set(fields.values())) == 3 else None


def lean_items(c_items, candidates, records, roots, definitions):
    for item, record, args in candidates:
        bindings = [c['binding_evidence'] for c in c_items if c['lean_binding'] == item['name']]
        path = PurePosixPath(item['path'])
        root = next((p for p in path.parents if p in roots), PurePosixPath('.'))
        module = '.'.join(path.relative_to(root).with_suffix('').parts)
        namespace = item['name'].rpartition('.')[0]
        if '.' not in record and namespace:
            record = namespace + '.' + record
        schema = records.get(record)
        if not schema or not re.fullmatch(QUAL, module) or not bindings:
            continue
        applied = _APPLY.search(bindings[0])
        if applied[2] != args[0] or applied[3] not in (args[2], '0'):
            continue
        # If the cited application leaves precision symbolic, prove syntactically
        # that mode zero reaches a branch not mentioning that argument.
        branch = item['body'].strip()
        while m := re.fullmatch(rf'if\s+{args[1]}\s*=\s*[1-9][0-9]*\s+then\s+([^\n]+?)\s+else\s+(.+)', branch, re.S):
            branch = m[2].strip()
        if applied[3] != '0' and re.search(rf'\b{args[2]}\b', branch):
            continue
        helpers = [schema[1]]
        for ref in dict.fromkeys(re.findall(ID, branch)):
            text = definitions.get(namespace + '.' + ref if namespace else ref)
            if text and text not in helpers and sum(len(t.encode()) for t in helpers) + len(text.encode()) <= 4096:
                helpers.append(text)
        yield dict(item, module=module, fields=schema[0], binding_evidence=bindings[0],
                   comparison_domain=DOMAIN, possible_local_helpers=helpers)
