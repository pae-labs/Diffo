from pathlib import PurePosixPath
import subprocess

import pytest

from interval_discovery import _models, _remote, historical_pin
from pair_inventory import _mask, inventory
from pair_match import _packet
from test_julia_discovery import repo


MODEL = '''structure Segment where
  lower : Int
  upper : Int
abbrev Valid := { r : Segment // r.lower ≤ r.upper }
structure Store where
  spans : List Valid
  invariant : List.Pairwise separated spans
namespace Algo
section Inner
end Inner
/- This mirrors the production Rust insertion logic. -/
def grow (s : Store) (r : Segment) : Store :=
  if r.upper < r.lower then s else
    match s.spans with
    | [] => singleton r
    | _ => combine s r
theorem grow_semantics (s : Store) (r : Segment) :
    (grow s r).toSet = s.toSet ∪ r.toSet := by exact grow_correct s r
end Algo
'''

RUST = '''pub struct Buckets<T: Number> { size: usize, ordered: BTreeMap<T,T> }
impl<T: Number> Buckets<T> {
    /// Make an empty collection.
    pub fn blank() -> Self { Self { ordered: BTreeMap::new(), size: usize::zero() } }
    /// Visit all intervals in ascending order.
    pub fn entries(&self) -> Chunks<'_, T> { Chunks { source: self.ordered.iter() } }
    /// Add a range, reporting whether any values were newly included.
    pub fn extend_by(&mut self, input: RangeInclusive<T>) -> bool {
        let old = self.size;
        self.place(input);
        self.size != old
    }
    fn place(&mut self, input: RangeInclusive<T>) {
        let (a,b) = input.clone().into_inner();
        if b < a { return; }
        let old = self.ordered.range_mut(..=a);
        self.grow(&input);
        self.size += 1;
    }
    fn grow(&mut self, input: &RangeInclusive<T>) {
        self.ordered.remove(input.start());
        self.ordered.insert(*input.start(), *input.end());
    }
}
impl<T: Number> Iterator for Chunks<'_, T> {
    type Item = RangeInclusive<T>;
}
'''


def git(root, *args):
    return subprocess.check_output(['git', '-C', str(root), *args], text=True).strip()


def catalog(tmp_path, monkeypatch, rust=RUST):
    original, model = tmp_path / 'external', tmp_path / 'model'
    pin = repo(original, {'Cargo.toml': '[package]\nname="bags"', 'src/lib.rs': rust})
    rev = repo(model, {'lakefile.toml': 'name="Algo"', 'Puzzle/Insertion.lean': MODEL})
    git(model, 'remote', 'add', 'origin', 'git@example.org:team/bags-lean.git')
    git(original, 'remote', 'add', 'origin', 'https://example.org/team/bags.git')
    git(original, 'update-ref', 'refs/remotes/origin/main', pin)
    git(original, 'symbolic-ref', 'refs/remotes/origin/HEAD', 'refs/remotes/origin/main')
    monkeypatch.setenv('DIFFO_INTERVAL_SOURCE', str(original))
    return model, rev, original, pin


def test_interval_discovery_uses_declarations_and_keeps_revision_one_sided(tmp_path, monkeypatch):
    model, _, _, pin = catalog(tmp_path, monkeypatch)
    result = inventory(model)
    original, lean = [x for x in result['endpoints'] if x['output'] == 'interval-trace']
    assert (original['name'], original['observer'], original['constructor']) == ('Buckets::extend_by', 'entries', 'blank')
    assert original['upstream_revision'] == pin and 'upstream_revision' not in lean
    assert (lean['name'], lean['module'], lean['lo_field'], lean['ranges_field']) == ('Algo.grow', 'Puzzle.Insertion', 'lower', 'spans')
    prompt, rows, _ = _packet(result)
    assert original['id'] in rows and lean['id'] in rows and pin.encode() in prompt
    monkeypatch.delenv('DIFFO_INTERVAL_SOURCE')
    assert not any(x['output'] == 'interval-trace' for x in inventory(model)['endpoints'])


def test_original_must_be_related_and_historically_selected(tmp_path, monkeypatch):
    model, rev, original, pin = catalog(tmp_path, monkeypatch)
    git(original, 'remote', 'set-url', 'origin', 'https://example.org/other/bags.git')
    with pytest.raises(ValueError, match='unrelated'):
        historical_pin(model, rev, original)
    git(original, 'remote', 'set-url', 'origin', 'https://example.org/team/bags.git')
    git(original, '-c', 'user.name=Test', '-c', 'user.email=t@test.org', '-c', 'commit.gpgsign=false', 'commit', '--allow-empty', '-qm', 'wrong checkout')
    with pytest.raises(ValueError, match='historical'):
        historical_pin(model, rev, original)
    assert _remote('https://example.org/team/bags.git') == ('example.org', 'team', 'bags')


@pytest.mark.parametrize('text', [MODEL.replace('∪', '∩'),
                                  MODEL.replace('upper : Int', 'upper : Nat'), MODEL.replace('singleton r', 'unsafeCast r')
                                  .replace('def grow', 'unsafe def grow')])
def test_unbound_or_unsupported_model_is_not_a_candidate(text):
    assert not list(_models({'A.lean': (text, _mask(text, 'lean'))}, {PurePosixPath('.')}))


def test_effectful_helper_rejected(tmp_path, monkeypatch):
    model, *_ = catalog(tmp_path, monkeypatch, RUST.replace('self.ordered.remove', 'std::process::abort(); self.ordered.remove'))
    assert not any(x['output'] == 'interval-trace' for x in inventory(model)['endpoints'])


def test_alternative_implementations_without_internal_fingerprints(tmp_path, monkeypatch):
    rust = '''use std::ops::RangeInclusive;
pub trait Number: Ord + Copy { fn successor(self) -> Option<Self>; }
pub struct Buckets<T: Number> { runs: Vec<RangeInclusive<T>> }
impl<T: Number> Buckets<T> {
    /// An empty set.
    pub fn fresh() -> Self { Self { runs: Vec::new() } }
    /// Yield every interval in ascending order.
    pub fn scan(&self) -> impl Iterator<Item = RangeInclusive<T>> { self.runs.iter().cloned() }
    /// Insert the range, returning whether the set changed.
    pub fn absorb(&mut self, r: RangeInclusive<T>) -> bool {
        let (mut lo, mut hi) = r.into_inner();
        if hi < lo || self.runs.iter().any(|x| *x.start() <= lo && hi <= *x.end()) { return false; }
        self.runs.retain(|x| {
            let apart = x.end().successor().is_some_and(|v| v < lo)
                || hi.successor().is_some_and(|v| v < *x.start());
            if !apart { lo = lo.min(*x.start()); hi = hi.max(*x.end()); }
            apart
        });
        self.runs.push(lo..=hi);
        self.runs.sort_by_key(|x| *x.start());
        true
    }
}
'''
    model, *_ = catalog(tmp_path, monkeypatch, rust)
    alt = MODEL[MODEL.index('def grow'):].replace('grow', 'addOther')
    alt = alt[:alt.index('  if')] + '  combine s r\n' + alt[alt.index('theorem'):]
    (model / 'Alternative.lean').write_text('import Puzzle.Insertion\nnamespace Algo\n' + alt)
    git(model, 'add', 'Alternative.lean')
    git(model, '-c', 'user.name=Test', '-c', 'user.email=t@test.org', '-c', 'commit.gpgsign=false', 'commit', '-qm', 'alternative')
    result = inventory(model)
    originals = [e for e in result['endpoints'] if e['language'] == 'rust' and e['output'] == 'interval-trace']
    assert [e['method'] for e in originals] == ['absorb']
    models = {e['name']: e for e in result['endpoints'] if e['language'] == 'lean' and e['output'] == 'interval-trace'}
    assert set(models) == {'Algo.grow', 'Algo.addOther'}
    assert 'mirrors' in models['Algo.grow']['binding_evidence']
    assert 'mirrors' not in models['Algo.addOther']['binding_evidence']
    _, rows, _ = _packet(result)
    assert all(e['id'] in rows for e in [*models.values(), *originals])
