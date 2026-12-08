import json
import subprocess

import pytest

from pair_inventory import inventory
from pair_match import _packet, _validate


METHOD = 'function min(x::T, y::T) where T<:BitInteger\n    return lesser(x, y)\nend'
HELPER = 'function lesser(a, b)\n    return ifelse(a < b, a, b)\nend'
LEAN = 'def smaller {t : IntTy} (a b : JInt t) : Jl (JInt t) :=\n  pure (if a.val < b.val then a else b)'


def repo(path, files):
    path.mkdir()
    git = ['git', '-C', str(path)]
    subprocess.run([*git, 'init', '-q'], check=True)
    for name, text in files.items():
        p = path / name
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)
    subprocess.run([*git, 'add', '.'], check=True)
    subprocess.run([*git, '-c', 'user.name=Test', '-c', 'user.email=test@example.org',
                    '-c', 'commit.gpgsign=false', 'commit', '-qm', 'source'], check=True)
    return subprocess.check_output([*git, 'rev-parse', 'HEAD'], text=True).strip()


def annotation(pin, span='1-3', code=METHOD, path='base/order.jl'):
    return f'/--\nJulia source: {path}:{span} @ {pin}\n```julia\n{code}\n```\n-/\n'


def catalog(tmp_path, monkeypatch, source, model):
    upstream = tmp_path / 'external'
    pin = repo(upstream, {'base/order.jl': source})
    monkeypatch.setenv('DIFFO_JULIA_SOURCE', str(upstream))
    # Only Git objects at HEAD count, never dirty copies from the checkout.
    (upstream / 'base/order.jl').write_text('# working tree differs')
    model_root = tmp_path / 'project'
    repo(model_root, {'lakefile.toml': 'name = "Numbers"', **model(pin)})
    return inventory(model_root), pin


def test_large_model_binds_to_exact_independent_method(tmp_path, monkeypatch):
    def model(pin):
        return {'Numbers/Order.lean': '-- bounded legacy inventory skips this file\n' * 7500 +
                'namespace Numbers.Order\n' + annotation(pin) + LEAN + '\nend Numbers.Order\n'}

    result, pin = catalog(tmp_path, monkeypatch, METHOD + '\n' + HELPER, model)
    original, lean = sorted(result['endpoints'], key=lambda e: e['language'])
    assert (original['language'], original['name'], original['path'], original['line']) == (
        'julia', 'min', 'base/order.jl', 1)
    assert original['upstream_revision'] == lean['upstream_revision'] == pin
    assert original['lean_binding'] == lean['name'] == 'Numbers.Order.smaller'
    assert lean['module'] == 'Numbers.Order'
    assert original['source'] == METHOD
    prompt, rows, counts = _packet(result)
    assert counts['candidate_count'] == counts['presented_candidate_count'] == 1
    assert HELPER.encode().splitlines()[1].strip() in prompt
    assert pin.encode() in prompt and LEAN.splitlines()[1].encode().strip() in prompt
    proposal = dict(original=original['id'], lean=lean['id'], original_quote='return lesser(x, y)',
                    lean_quote=LEAN.splitlines()[1].strip(), behavior='Return the smaller signed input.')
    raw = json.dumps({'pairs': [proposal]}).encode()
    assert _validate(raw, rows) == [proposal]
    for field in ('lean_binding', 'upstream_revision', 'upstream_path'):
        crossed = {**rows, lean['id']: {**rows[lean['id']], field: 'wrong'}}
        with pytest.raises(ValueError, match='incompatible'):
            _validate(raw, crossed)


@pytest.mark.parametrize('case', ['stale', 'abbreviated', 'inflated', 'truncated', 'docstring',
                                  'forged-text', 'nested', 'detached', 'other-path', 'nonpublic',
                                  'higher-order', 'commented', 'duplicate', 'tests'])
def test_rejects_unverified_citations(tmp_path, monkeypatch, case):
    method = METHOD.replace('min(', 'print(') if case == 'nonpublic' else METHOD
    source = method + '\n' + HELPER
    if case == 'docstring':
        source = '"""\n' + method + '\n"""\n'
    if case == 'nested':
        source = 'module Unrelated\n' + source + '\nend\n'

    def model(pin):
        span = {'inflated': '1-6', 'truncated': '1-2', 'docstring': '2-4', 'nested': '2-4'}.get(case, '1-3')
        code = {'inflated': source, 'truncated': '\n'.join(method.splitlines()[:2]),
                'forged-text': method.replace('lesser', 'greater')}.get(case, method)
        cite = annotation({'stale': '0' * 40, 'abbreviated': pin[:8]}.get(case, pin), span, code,
                          'base/../base/order.jl' if case == 'other-path' else 'base/order.jl')
        if case == 'detached':
            cite += 'def unrelated := 1\n'
        if case == 'commented':
            cite = '/-\n' + cite + '-/\n'
        decl = LEAN.replace('(a b :', '(callback : Nat → Nat) (a b :') if case == 'higher-order' else LEAN
        text = 'namespace Order\n' + cite + decl + '\nend Order\n'
        files = {'tests/Fake.lean' if case == 'tests' else 'Model.lean': text}
        if case == 'duplicate':
            files['Other.lean'] = text
        return files

    result, _ = catalog(tmp_path, monkeypatch, source, model)
    assert not [row for row in result['endpoints'] if row['language'] == 'julia']


def test_two_explicit_bindings_do_not_create_cross_pairs(tmp_path, monkeypatch):
    def model(pin):
        return {f'{ns}.lean': f'namespace {ns}\n' + annotation(pin) + LEAN + f'\nend {ns}\n'
                for ns in ('First', 'Second')}

    result, _ = catalog(tmp_path, monkeypatch, METHOD + '\n' + HELPER, model)
    _, rows, counts = _packet(result)
    assert len(rows) == 4
    assert counts['candidate_count'] == counts['presented_candidate_count'] == 2
