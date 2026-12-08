import hashlib
import json
from pathlib import Path

import pytest

import pair_match


def endpoint(ident, language, expression, inputs=None, output='nat'):
    inputs = inputs or ['nat']
    if language == 'rust':
        types = {'nat': 'u32', 'bool': 'bool', 'opaque': 'Opaque'}
        declaration = f'pub fn t(n: {types[inputs[0]]}) -> {types[output]} {{ {expression} }}'
    else:
        types = {'nat': 'Nat', 'bool': 'Bool', 'opaque': 'Opaque'}
        declaration = f'def t (n : {types[inputs[0]]}) : {types[output]} := {expression}'
    return {'id': ident, 'language': language, 'name': 't', 'path': ident,
            'line': 1, 'inputs': inputs,
            'output': output, 'source': declaration, 'body': expression}


@pytest.fixture
def inventory():
    # Names and signatures cannot distinguish the two same-signature decoys.
    return {'revision': '1' * 40, 'endpoints': [
        endpoint('r1', 'rust', 'n / 2'), endpoint('l1', 'lean', 'n / 2'),
        endpoint('l2', 'lean', 'n % 2'), endpoint('l3', 'lean', 'n / 3'),
        endpoint('r-unused', 'rust', 'n', ['bool'], 'bool'),
        endpoint('r-opaque', 'rust', '0', ['opaque']),
        endpoint('l-opaque', 'lean', '0', ['opaque']),
    ]}


ROW = {'original': 'r1', 'lean': 'l1', 'behavior': 'Returns the input divided by two, rounded down.',
       'original_quote': 'n / 2', 'lean_quote': 'n / 2'}


def model(monkeypatch, raw, extra_events=()):
    requests = []

    def run(command, *, cwd, input, stdout, **kwargs):
        assert Path(cwd).is_dir() and not list(Path(cwd).iterdir())
        assert 'exec' in command and '--ephemeral' in command and '--ignore-user-config' in command
        assert 'read-only' in command and 'web_search="disabled"' in command
        requests.append(input)
        Path(command[command.index('-o') + 1]).write_bytes(raw)
        for event in (*extra_events, {'type': 'turn.completed'}):
            stdout.write(json.dumps(event).encode() + b'\n')

    monkeypatch.setattr(pair_match.subprocess, 'run', run)
    return requests


def test_proposals_have_grounded_bodies_and_reproducible_receipt(inventory, tmp_path, monkeypatch):
    raw = json.dumps({'pairs': [ROW]}).encode()
    requests = model(monkeypatch, raw)
    result = pair_match.match(inventory, tmp_path)
    assert result['pairs'] == [ROW]
    assert result['candidate_count'] == result['presented_candidate_count'] == 3
    assert result['abstention_count'] == 2
    prompt = (tmp_path / 'match-prompt.txt').read_bytes()
    assert requests == [prompt]
    assert all(x in prompt for x in (b'n % 2', b'n / 3'))
    assert b'r-unused' not in prompt and b'opaque' not in prompt
    assert (tmp_path / 'match-response.json').read_bytes() == raw
    assert result['receipt']['prompt_sha256'] == hashlib.sha256(prompt).hexdigest()
    assert result['receipt']['response_sha256'] == hashlib.sha256(raw).hexdigest()


def test_unpaired_local_helper_explains_candidate_without_entering_pair_space():
    caller = endpoint('r', 'rust', 'if gate(n) { n } else { 0 }')
    helper = dict(endpoint('h', 'rust', 'n > 2', output='bool'), name='gate', path=caller['path'])
    helper['source'] = helper['source'].replace('fn t(', 'fn gate(')
    other = dict(helper, id='other', path='elsewhere.rs', source=helper['source'].replace('> 2', '> 5'))
    rows = [caller, helper, other, endpoint('l', 'lean', 'if n > 2 then n else 0')]
    _, presented, counts = pair_match._packet({'endpoints': rows})
    assert presented['r']['possible_local_helpers'] == [helper['source']]
    assert counts['candidate_count'] == 1 and set(presented) == {'r', 'l'}


@pytest.mark.parametrize('raw', [
    b'not json', b'{"pairs":[],"pairs":[]}', b'{"pairs": [], "action":"run"}',
    json.dumps({'pairs': [ROW, ROW]}).encode(),
    json.dumps({'pairs': [{**ROW, 'lean': 'l-unknown'}]}).encode(),
    json.dumps({'pairs': [{**ROW, 'lean': 'l2'}]}).encode(),
    json.dumps({'pairs': [{**ROW, 'original_quote': 'pub fn t'}]}).encode(),
    json.dumps({'pairs': [{**ROW, 'original_quote': 'n'}]}).encode(),
    json.dumps({'pairs': [{k: v for k, v in ROW.items() if k != 'behavior'}]}).encode(),
])
def test_invalid_proposal_rejects_entire_answer(raw, inventory, tmp_path, monkeypatch):
    model(monkeypatch, raw)
    with pytest.raises(ValueError):
        pair_match.match(inventory, tmp_path)
    assert (tmp_path / 'match-response.json').read_bytes() == raw


def test_incompatible_pair_when_both_ids_present(inventory, tmp_path, monkeypatch):
    inventory['endpoints'].extend([endpoint('r4', 'rust', '!n', ['bool'], 'bool'),
                                   endpoint('l4', 'lean', '!n', ['bool'], 'bool')])
    row = {**ROW, 'lean': 'l4', 'lean_quote': '!n'}
    model(monkeypatch, json.dumps({'pairs': [row]}).encode())
    with pytest.raises(ValueError):
        pair_match.match(inventory, tmp_path)


def test_tool_event_invalidates_answer(inventory, tmp_path, monkeypatch):
    model(monkeypatch, b'{"pairs":[]}', [{'type': 'item.started', 'item': {'type': 'command_execution'}}])
    with pytest.raises(ValueError):
        pair_match.match(inventory, tmp_path)


def test_no_compatible_peer_does_not_call_codex(inventory, tmp_path, monkeypatch):
    requests = model(monkeypatch, b'')
    inventory['endpoints'] = inventory['endpoints'][-3:]
    result = pair_match.match(inventory, tmp_path)
    assert result['pairs'] == [] and result['candidate_count'] == 0
    assert result['abstention_count'] == 0 and requests == []


def test_budget_does_not_count_unseen_pairs_as_abstentions(inventory, tmp_path, monkeypatch):
    model(monkeypatch, b'{"pairs":[]}')
    monkeypatch.setattr(pair_match, 'MAX_ENDPOINTS', 2)
    result = pair_match.match(inventory, tmp_path)
    assert result['pairs'] == [] and result['candidate_count'] == 3
    assert result['presented_candidate_count'] == result['abstention_count'] == 1
    assert result['omitted_candidate_count'] == 2


def test_ranking_preserved_across_comparable_shapes(inventory, tmp_path, monkeypatch):
    other = {**ROW, 'original': 'r4', 'lean': 'l4', 'behavior': 'Returns the negation of its input.',
             'original_quote': '!n', 'lean_quote': '!n'}
    inventory['endpoints'].extend([endpoint('r4', 'rust', '!n', ['bool'], 'bool'),
                                   endpoint('l4', 'lean', '!n', ['bool'], 'bool')])
    for row in inventory['endpoints']:
        del row['body']  # The public inventory contract only requires source.
    model(monkeypatch, json.dumps({'pairs': [other, ROW]}).encode())
    assert pair_match.match(inventory, tmp_path)['pairs'] == [other, ROW]


def test_duplicate_inventory_id_is_not_silently_overwritten(inventory, tmp_path, monkeypatch):
    requests = model(monkeypatch, b'')
    inventory['endpoints'].append(inventory['endpoints'][0])
    with pytest.raises(ValueError, match='unique'):
        pair_match.match(inventory, tmp_path)
    assert not requests


def test_word_packet_counts_both_original_languages_and_rejects_other_go_shapes():
    shape = {'inputs': ['list<u32>', 'u32'], 'output': 'word32', 'path': 'calc', 'name': 'Mix'}
    entries = [
        dict(shape, id='g', language='go', source='func Mix(v []uint32, k uint32) int32 { return int32(k) }',
             body='return int32(k)'),
        dict(shape, id='r', language='rust', source='pub fn Mix(v: &[u32], k: u32) -> u32 { k }', body='k'),
        dict(shape, id='l', language='lean', source='def Mix (v : List UInt32) (k : UInt32) : UInt32 := k',
             body='k'),
        dict(shape, id='unsupported', language='go', inputs=['nat'], output='nat',
             source='func Mix(k int) int { return k }', body='return k'),
    ]
    _, rows, counts = pair_match._packet({'endpoints': entries})
    assert set(rows) == {'g', 'r', 'l'} and counts['presented_candidate_count'] == 2
    assert counts['unsupported_endpoint_count'] == 1
    proposal = {**ROW, 'original': 'g', 'lean': 'l', 'original_quote': 'return int32(k)', 'lean_quote': 'k'}
    assert pair_match._validate(json.dumps({'pairs': [proposal]}).encode(), rows) == [proposal]
    with pytest.raises(ValueError, match='misassigned'):
        pair_match._validate(json.dumps({'pairs': [{**proposal, 'lean': 'r'}]}).encode(), rows)


def test_numeric_packet_uses_only_exact_shapes_and_supplies_literal_context():
    shape = dict(inputs=['u64', 'u64'], output='tuple<u64,i128,i128>', path='module', name='w')
    helper = 'fn local(n: u64) -> u64 { n % 7 }'
    r = dict(shape, id='r', language='rust', source='pub fn w(a: u64, b: u64) -> (u64,i128,i128) { (local(a),1,0) }',
             body='(local(a),1,0)', possible_local_helpers=[helper], source_inputs=['u64', 'u64'],
             source_output='(u64,i128,i128)')
    l = dict(shape, id='l', language='lean', source='def w (a b : Nat) : Nat × Int × Int := (a % 7,1,0)',
             body='(a % 7,1,0)', source_inputs=['Nat', 'Nat'], source_output='Nat × Int × Int')
    entries = [r, l, dict(r, id='g', language='go'), dict(l, id='wrong', inputs=['nat', 'nat'])]
    _, rows, counts = pair_match._packet({'endpoints': entries})
    assert set(rows) == {'r', 'l'} and counts['candidate_count'] == 1
    assert rows['r']['possible_local_helpers'] == [helper]
    assert rows['l']['source_inputs'] == ['Nat', 'Nat']
    assert '2^64-1' in rows['l']['comparison_domain']
