import pytest

import auto_prepare as auto


def catalog():
    def endpoint(n, lang, ret):
        return dict(id=n, name=n, language=lang, inputs=['text'], output=ret)
    return {'revision':'1'*40, 'endpoints':[endpoint('alpha','rust','nat'), endpoint('beta','lean','nat'),
            endpoint('gamma','rust','option<text>'), endpoint('delta','lean','option<text>')]}


def test_selects_report_pair_not_any_compatible_cross_product():
    source = catalog()
    report = {'pairs':[{'original':'alpha', 'lean':'beta'}]}
    with pytest.raises(ValueError, match='no discovered candidate'):
        auto.select(source, report)
    report['pairs'].append({'original':'gamma','lean':'delta'})
    rank, a, b = auto.select(source, report)
    assert (rank,a['id'],b['id']) == (2,'gamma','delta')


def test_selects_requested_abi_not_first_supported_pair():
    source = catalog()
    for lang, name in [('go', 'counter'), ('lean', 'tally')]:
        source['endpoints'].append(dict(id=name, name=name, language=lang, inputs=['list<u32>', 'u32'], output='word32'))
    report = {'pairs':[{'original':'gamma','lean':'delta'}, {'original':'counter','lean':'tally'}]}
    rank, original, lean = auto.select(source, report, 'word32')
    assert (rank, original['language'], lean['id']) == (2, 'go', 'tally')
    assert auto.select(source, report)[0] == 1


@pytest.mark.parametrize(('inputs','output','abi'), [
    (['i32'], 'f64-bits', 'i32-f64'),
    (['u64','u64'], 'tuple<u64,i128,i128>', 'u64-bezout'),
])
def test_numeric_shapes_require_exact_widths_and_original_language(inputs, output, abi):
    a = dict(language='rust', inputs=inputs, output=output)
    b = dict(a, language='lean')
    assert auto.abi_for(a, b) == abi
    assert auto.abi_for(a, dict(b, inputs=['nat']*len(inputs))) is None
    assert auto.abi_for(dict(a, language='go'), b) is None


def test_decimal_profile_requires_c_out_and_the_documented_lean_binding():
    shape = dict(inputs=['positive-f64-bits'], output='decimal-digits-out')
    a = dict(shape, language='c', lean_binding='Example.render')
    b = dict(shape, language='lean', name='Example.render')
    assert auto.abi_for(a, b) == 'f64-digits-out'
    assert auto.abi_for(a, dict(b, name='Example.other')) is None
    assert auto.abi_for(dict(a, language='rust'), b) is None


def test_corrupt_adapter_never_publishes_receipt(monkeypatch, tmp_path):
    def discovered(_, out):
        out.mkdir()
        return catalog(), {'pairs':[{'original':'gamma','lean':'delta'}]}
    def wrong_adapter(*args):
        raise ValueError('worker differs from direct upstream')
    monkeypatch.setattr(auto, 'discover', discovered)
    monkeypatch.setattr(auto, 'build', lambda *a: {'direct':{'original':[], 'lean':[]}})
    monkeypatch.setattr(auto, 'accept', wrong_adapter)
    out = tmp_path/'new'
    with pytest.raises(ValueError, match='worker differs'):
        auto.prepare(tmp_path, out, 'unused')
    assert not (out/'prepared.json').exists()
    assert not (out/'writer.jsonl').exists()
