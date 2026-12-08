import json

import pytest

from pair_inventory import inventory
from pair_match import _packet, _validate
from test_julia_discovery import repo


RECORD = '''from dataclasses import dataclass
@dataclass(frozen=True)
class Clause:
    label: str
    hinges: tuple[int, ...]
    cover: int | None
    pairs: tuple[tuple[int, int], ...]
'''
ORIGINAL = '''from functools import cached_property
from typing import Sequence
from .types import Clause as Entry
class Circuit:
    def __init__(self, steps: Sequence[int], *, epsilon=0):
        self.points = []
        x = 0
        for j, a in enumerate(steps):
            x = x + a if j % 2 == 0 else x - a
            self.points.append(x)
        if abs(x) > epsilon:
            raise ValueError('not closed')

    @cached_property
    def clauses(self) -> list[Entry]:
        acc = []
        n = len(self.points)
        for i in range(n):
            j = (i + 1) % n
            for k in range(n):
                a, b = sorted((self.points[k - 1], self.points[k]))
                if a < self.points[i] < b:
                    acc.append(Entry('cover', (i,), k, ((i, k), (j, k))))
                if i < k and self.points[i] == self.points[k] and i % 2 == k % 2:
                    l = (k + 1) % n
                    acc.append(Entry('twins', (i, k), None, ((i, k), (j, k), (i, l), (j, l))))
        return acc

    @cached_property
    def partial(self) -> list[Entry]:
        return [x for x in self.clauses if x.label == 'cover']
'''
MODEL = '''import Mathlib
namespace Geo
variable {ι α : Type} [LinearOrder ι] [LinearOrder α]
def before (S : Finset ι) (k : ι) : ι :=
  if h : (S.filter (· < k)).Nonempty then (S.filter (· < k)).max' h else if h' : S.Nonempty then S.max' h' else k
def after (S : Finset ι) (k : ι) : ι :=
  if h : (S.filter (k < ·)).Nonempty then (S.filter (k < ·)).min' h else if h' : S.Nonempty then S.min' h' else k
structure RingShape (ι α : Type) [LinearOrder ι] [LinearOrder α] where
  edges : Finset ι
  height : ι → α
  enough : 2 ≤ edges.card
  turns : ∀ k ∈ edges, (height (before edges k) < height k ∧ height (after edges k) < height k) ∨
    (height k < height (before edges k) ∧ height k < height (after edges k))
inductive Constraint (ι : Type)
  | twins (a b c d : ι)
  | cover (a b c : ι)
  deriving DecidableEq
namespace Constraint
def pairs : Constraint ι → List (ι × ι)
  | cover a b c => [(a,c),(b,c)]
  | twins a b c d => [(a,c),(b,c),(a,d),(b,d)]
end Constraint
namespace RingShape
variable (s : RingShape ι α)
def single : Finset (Constraint ι) :=
  ((s.edges ×ˢ s.edges).filter fun p => min (s.height (before s.edges p.2)) (s.height p.2) < s.height p.1 ∧
    s.height p.1 < max (s.height (before s.edges p.2)) (s.height p.2)).image
    fun p => Constraint.cover p.1 (after s.edges p.1) p.2
def double : Finset (Constraint ι) :=
  ((s.edges ×ˢ s.edges).filter fun p => p.1 < p.2 ∧ s.height p.1 = s.height p.2).image
    fun p => Constraint.twins p.1 (after s.edges p.1) p.2 (after s.edges p.2)
def collect : Finset (Constraint ι) := s.double ∪ s.single
end RingShape
end Geo
'''


def catalog(tmp_path, original=ORIGINAL, model=MODEL, record=RECORD):
    root = tmp_path / 'catalog'
    pin = repo(root, {'logic/lakefile.toml': 'name="Theories"', 'logic/Angles/Local.lean': model,
                      'implementation/shapes/__init__.py': '', 'implementation/shapes/types.py': record,
                      'implementation/shapes/circuit.py': original,
                      'unrelated.py': 'from functools import cached_property\nclass Other:\n'
                                      '    @cached_property\n    def clauses(self): return []\n'})
    (root / 'implementation/shapes/circuit.py').write_text('raise AssertionError("dirty")')
    (root / 'logic/Angles/Local.lean').unlink()
    result = inventory(root)
    assert result['revision'] == pin
    return result


def test_ranked_cycle_has_actual_declarations_and_both_row_families(tmp_path):
    result = catalog(tmp_path)
    models = {e['language']: e for e in result['endpoints'] if e['output'] == 'constraint-rows'}
    orig, lean = models['python'], models['lean']
    assert (orig['module'], orig['source_root'], orig['receiver'], orig['property'], orig['tolerance']) == (
        'shapes.circuit', 'implementation', 'Circuit', 'clauses', 'epsilon')
    assert [orig[k] for k in ('tt_tag', 'tc_tag', 'kind_field', 'creases_field', 'tortilla_field', 'terms_field')] == [
        'cover', 'twins', 'label', 'hinges', 'cover', 'pairs']
    assert [lean[k] for k in ('root', 'module', 'receiver', 'name', 'tt_ctor', 'tc_ctor', 'terms')] == [
        'logic', 'Angles.Local', 'Geo.RingShape', 'Geo.RingShape.collect', 'Geo.Constraint.cover',
        'Geo.Constraint.twins', 'Geo.Constraint.pairs']
    assert [lean[k] for k in ('carrier_field', 'position_field', 'cardinality_field', 'zig_field', 'prv', 'nxt')] == [
        'edges', 'height', 'enough', 'turns', 'Geo.before', 'Geo.after']
    prompt, rows, counts = _packet(result)
    assert counts['presented_candidate_count'] == 1 and set(rows) == {orig['id'], lean['id']}
    assert b'Constraint.twins p.1' in prompt and b'def __init__' in prompt
    pair = dict(original=orig['id'], lean=lean['id'], original_quote='if a < self.points[i] < b:',
                lean_quote='s.double ∪ s.single', behavior='Enumerate both kinds of constraints over cycle positions.')
    assert _validate(json.dumps({'pairs': [pair]}).encode(), rows) == [pair]


@pytest.mark.parametrize(('original', 'model', 'record'), [
    (ORIGINAL, MODEL.replace('s.double ∪ s.single', 's.double ∪ s.double'), RECORD),
    (ORIGINAL, MODEL.replace('s.edges ×ˢ s.edges', 's.edges ×ˢ another'), RECORD),
    (ORIGINAL, MODEL.replace('List (ι × ι)', 'List ι'), RECORD),
    (ORIGINAL, MODEL.replace('(s : RingShape ι α)', '(s : Different ι α)'), RECORD),
    (ORIGINAL.replace('Sequence[int]', 'str'), MODEL, RECORD),
    (ORIGINAL.replace('    @cached_property\n    def clauses', '    def clauses'), MODEL, RECORD),
    (ORIGINAL.replace("Entry('twins'", "Entry('cover'"), MODEL, RECORD),
    (ORIGINAL, MODEL, RECORD.replace('    pairs: tuple[tuple[int, int], ...]\n', '')),
])
def test_incomplete_or_incompatible_cycle_not_ranked(tmp_path, original, model, record):
    _, _, counts = _packet(catalog(tmp_path, original, model, record))
    assert counts['candidate_count'] == 0
