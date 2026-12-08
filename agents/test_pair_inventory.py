import subprocess
import tempfile
import textwrap
import unittest
from pathlib import Path
from unittest.mock import patch

import pair_inventory
from pair_inventory import inventory


class InventoryTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.repo = Path(tmp.name)
        self.git('init', '-q')

    def git(self, *args):
        return subprocess.check_output(['git', '-C', str(self.repo), *args], text=True).strip()

    def put(self, path, contents):
        path = self.repo / path
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(textwrap.dedent(contents).lstrip('\n'), encoding='utf-8')

    def snapshot(self):
        self.git('add', '.')
        self.git('-c', 'user.name=Test', '-c', 'user.email=test@example.org',
                 '-c', 'commit.gpgsign=false', 'commit', '-qm', 'fixture')
        return self.git('rev-parse', 'HEAD')

    def test_documented_digits_out_binding(self):
        from pair_match import _packet

        self.put('native/format.h', '''
            #define ROOM 18
            /* Mode 0. Writes shortest decimal digits of the positive, finite, nonzero
             * double x into buf (at least ROOM bytes); sets *point so that
             * x ~= 0.d1...dn * 10^point; returns n, from 1 to 17. */
            int emit(double x, char *buf, int *point);
        ''')
        self.put('native/impl.c', '''
            #include "format.h"
            /* Lean twin: Format.render bits 0 nd. */
            int emit(double x, char *buf, int *point) {
                return write_decimal(x, buf, point);
            }
        ''')
        self.put('src/Format/Printer.lean', '''
            namespace Format
            structure Decimal where
              ds : String
              position : Int
              negative : Bool
            def render (bits : Nat) (mode : Nat) (nd : Int) : Decimal :=
              if mode = 2 then fixed bits nd else shortest bits
            def alternate (bits : Nat) (mode : Nat) (nd : Int) : Decimal := shortest bits
            def abstractPrinter (f : Nat → Decimal) (bits : Nat) : Decimal := f bits
            end Format
        ''')
        self.put('src/lakefile.toml', 'name = "Format"')
        self.snapshot()
        result = inventory(self.repo)
        c, lean = sorted((x for x in result['endpoints'] if x['output'] == 'decimal-digits-out'),
                         key=lambda x: x['language'])
        self.assertEqual((c['header'], c['capacity_macro'], c['capacity']), ('native/format.h', 'ROOM', 18))
        self.assertEqual((lean['name'], lean['module']), ('Format.render', 'Format.Printer'))
        self.assertEqual(lean['fields'], {'digits': 'ds', 'decpt': 'position', 'sign': 'negative'})
        prompt, _, counts = _packet(result)
        self.assertEqual(counts['presented_candidate_count'], 1)
        self.assertIn(b'Format.render bits 0 nd', prompt)
        self.assertIn(b'at least ROOM bytes', prompt)

    def test_digits_contract_rejects_unbound_capacity_and_unproven_domain(self):
        import digits_discovery as digits

        prototype = 'int emit(double x, char *buf, int *point);'
        header = ('#define ROOM 18\n/* Mode 0. Writes decimal digits of the positive, finite, nonzero '
                  'double x into buf (at least ROOM bytes); sets *point so that x ~= 0.d1...dn * 10^point; '
                  'returns n, from 1 to 17. */\n' + prototype)
        for old, new in [('#define ROOM 18', '#define ROOM 18\n#undef ROOM'),
                         ('ROOM bytes', 'OTHER bytes'), ('ROOM 18', 'ROOM (16+2)'),
                         ('ROOM 18', 'ROOM 17'), ('ROOM 18', 'ROOM 258'), ('nonzero ', ''),
                         ('returns n', 'uses n'), ('sets *point', 'sets *other'),
                         ('/* Mode', 'static\n/* Mode'),
                         ('\n' + prototype, '\nint unrelated(void);\n' + prototype)]:
            with self.subTest(new=new):
                text = header.replace(old, new)
                self.assertEqual(list(digits.contracts(text, pair_inventory._mask(text, 'go'))), [])

    def test_only_committed_regular_sources_at_head(self):
        source = 'pub fn scale(x: u32) -> u32 { x / 8 }'
        self.put('src/lib.rs', source)
        (self.repo / 'alias.rs').symlink_to('src/lib.rs')
        for path in ['fixtures/toy.rs', 'tests/trial.rs', 'Docs/Scale.lean', 'src/bad\npath.rs',
                     'recipes/scale.rs', 'src/test_scale.rs']:
            self.put(path, source if path.endswith('.rs') else 'def two (n : Nat) : Nat := n * 2')
        revision = self.snapshot()
        self.put('src/lib.rs', 'pub fn changed(x: bool) -> bool { !x }')
        self.git('add', 'src/lib.rs')
        self.put('extra.lean', 'def extra (b : Bool) : Bool := !b')
        result = inventory(self.repo)
        self.assertEqual(result['revision'], revision)
        item, = result['endpoints']
        self.assertEqual((item['source'], item['path'], item['line']), (source, 'src/lib.rs', 1))
        self.assertEqual((item['language'], item['name'], item['inputs'], item['output']),
                         ('rust', 'scale', ['nat'], 'nat'))
        self.assertEqual(result, inventory(self.repo))

    def test_names_that_only_contain_a_nonproduction_word_stay_eligible(self):
        rust = 'pub fn {}(x: u32) -> u32 {{ x / 8 }}'
        for path, name in [('crates/numeric-analysis/src/lib.rs', 'mean'), ('build_tree/src/lib.rs', 'grow'),
                           ('target-sum/src/lib.rs', 'reach'), ('src/lib.rs', 'test_bit'),
                           ('bench-utils/src/lib.rs', 'hidden_dir'), ('analysis/src/lib.rs', 'hidden_tree'),
                           ('src/other.rs', 'bench_scale'), ('src/more.rs', 'fuzz_scale')]:
            self.put(path, rust.format(name))
        self.put('Heap.lean', 'namespace BuildHeap\ndef testBit (n : Nat) : Nat := n / 2\nend BuildHeap\n'
                              'namespace HeapTests\ndef hidden (n : Nat) : Nat := n\nend HeapTests')
        self.snapshot()
        self.assertEqual({e['name'] for e in inventory(self.repo)['endpoints']},
                         {'mean', 'grow', 'reach', 'test_bit', 'BuildHeap.testBit'})

    def test_executable_definitions_in_tutorial_trees_are_not_fixtures(self):
        self.put('examples/ops/src/lib.rs', 'pub fn flip(x: bool) -> bool { !x }')
        self.put('experiments/Demo.lean', 'def invert (b : Bool) : Bool := !b\n#eval invert false')
        self.snapshot()
        items = inventory(self.repo)['endpoints']
        self.assertEqual({i['name'] for i in items}, {'flip', 'invert'})
        self.assertNotIn('#eval', next(e['body'] for e in items if e['language'] == 'lean'))

    def test_rust_scopes_attributes_and_literal_braces(self):
        self.put('src/lib.rs', '''
            pub mod optics {
                // pub fn imaginary(x: bool) -> bool { x }
                pub fn polish(
                    value: &str,
                ) -> Option<String> {
                    let edge = r#"} /*"#;
                    value.strip_prefix(edge).map(str::to_owned)
                }
                impl Lens { pub fn method(x: bool) -> bool { !x } }
                fn internal(x: bool) -> bool { x }
                pub(crate) fn narrow(x: bool) -> bool { x }
                #[cfg(any(test, feature = "fixture"))]
                pub mod trial { pub fn hidden(x: bool) -> bool { x } }
                #[test] pub fn scenario() -> bool { true }
                pub fn unknown(x: Lens) -> Lens { x }
                pub fn effect(x: &str) -> String { std::fs::read_to_string(x).unwrap() }
                pub unsafe fn unsound(x: bool) -> bool { x }
                macro_rules! m { () => { pub fn generated(x: bool) -> bool { x } } }
            }
        ''')
        self.snapshot()
        item, = inventory(self.repo)['endpoints']
        self.assertEqual((item['name'], item['inputs'], item['output'], item['line']),
                         ('optics::polish', ['text'], 'option<text>', 3))
        self.assertTrue(item['source'].endswith('map(str::to_owned)\n    }'))
        self.assertNotIn('Lens', item['source'])
        self.assertTrue(item['body'].startswith('let edge = r#"} /*"#;'))
        self.assertTrue(item['body'].endswith('value.strip_prefix(edge).map(str::to_owned)'))

    def test_lean_qualified_multiline_evidence_not_adjacent_commands(self):
        self.put('Optics/Mirror.lean', '''
            namespace Optics
            section
            /- /- nested -/ def fake (s : String) : String := s -/
            def polish
                (s : String) : Option String :=
              if s.isEmpty then none else
                some (s ++ "--/-")
            theorem untouched : True := by trivial
            def predicate (m n : Int) : Bool := m == n
            private def secret (n : Nat) : Nat := n
            def effect (s : String) : IO String := pure s
            def abstract (s : Opaque) : String := s.render
            noncomputable def choice (s : String) : String := s
            end
            end Optics
            def plain (b : Bool) : Bool := !b
        ''')
        self.snapshot()
        items = inventory(self.repo)['endpoints']
        by_name = {i['name']: i for i in items}
        self.assertEqual(set(by_name), {'Optics.polish', 'Optics.predicate', 'plain'})
        item = by_name['Optics.polish']
        self.assertEqual((item['inputs'], item['output'], item['line']), (['text'], 'option<text>', 4))
        self.assertTrue(item['source'].endswith('some (s ++ "--/-")'))
        self.assertTrue(item['body'].startswith('if s.isEmpty then none'))
        self.assertEqual(by_name['Optics.predicate']['inputs'], ['int', 'int'])
        self.assertEqual(len({i['id'] for i in items}), len(items))

    def test_out_of_line_gated_rust_modules_are_not_endpoints(self):
        self.put('src/lib.rs', '''
            #[cfg(test)]
            pub mod fixture_only;
            #[cfg(test)] #[path = "alternate.rs"] pub mod trial;
            pub(crate) mod hidden;
            pub mod metrics;
        ''')
        for name in ['fixture_only/mod.rs', 'alternate.rs', 'hidden.rs', 'metrics.rs']:
            self.put('src/' + name, 'pub fn distance(a: i64, b: i64) -> i64 { a - b }')
        self.snapshot()
        item, = inventory(self.repo)['endpoints']
        self.assertEqual(item['path'], 'src/metrics.rs')

    def test_nested_container_shapes_retain_structure(self):
        self.put('storage.rs', 'pub fn slots(v: Vec<Option<String>>) -> Vec<Option<String>> { v }')
        self.put('Storage.lean', 'def slots (v : List (Option String)) : List (Option String) := v')
        self.snapshot()
        items = inventory(self.repo)['endpoints']
        self.assertEqual({i['language'] for i in items}, {'rust', 'lean'})
        for item in items:
            self.assertEqual((item['inputs'], item['output']), (['list<option<text>>'], 'list<option<text>>'))

    def test_layout_reader_never_returns_half_a_multiline_literal(self):
        self.put('Label.lean', 'def wrap (s : String) : String := "top\nbottom" ++ s')
        self.snapshot()
        result = inventory(self.repo)
        self.assertEqual(result['endpoints'], [])
        self.assertEqual(result['exclusions']['unreadable_syntax_or_encoding'], 1)

    def test_malformed_files_and_nonexecutable_scopes_do_not_spill(self):
        self.put('broken.rs', '/* unclosed\npub fn leak(x: bool) -> bool { x }')
        self.put('broken.lean', '/- unclosed\ndef leak (b : Bool) : Bool := b')
        self.put('inner.rs', '#![cfg(test)]\npub fn leak(x: bool) -> bool { x }')
        self.put('Archive.lean', '''
            noncomputable section
            def hidden (s : String) : String := s
            end
            namespace Tests
            def hidden (s : String) : String := s
            end Tests
            #guard_msgs in
            def hidden (s : String) : String := s
            private section
            def hidden (s : String) : String := s
            end
            def ordinary (s : String) : String := s
        ''')
        self.snapshot()
        result = inventory(self.repo)
        self.assertEqual([e['name'] for e in result['endpoints']], ['ordinary'])
        self.assertEqual(result['exclusions']['unreadable_syntax_or_encoding'], 2)

    def test_word_shape_preserves_exact_input_width_and_output_convention(self):
        self.put('calc.rs', '''
            pub fn mix(xs: &[u32], k: u32) -> i32 { k as i32 }
            pub fn other(xs: &[u32], k: u32) -> u32 { k }
            pub fn narrow(xs: &[u16], k: u32) -> i32 { 0 }
            pub fn wide(xs: &[u32], k: u32) -> i64 { 0 }
            pub fn state(xs: &mut [u32], k: u32) -> i32 { 0 }
        ''')
        self.put('Calc.lean', '''
            def mix (xs : List UInt32) (k : UInt32) : UInt32 := k
            def wider (xs : List UInt64) (k : UInt32) : UInt32 := k
        ''')
        self.snapshot()
        items = inventory(self.repo)['endpoints']
        self.assertEqual({(e['language'], e['name']) for e in items if
                          (e['inputs'], e['output']) == (['list<u32>', 'u32'], 'word32')},
                         {('rust', 'mix'), ('rust', 'other'), ('lean', 'mix')})
        self.assertFalse({'narrow', 'wide', 'state'} & {e['name'] for e in items})

    def test_numeric_profiles_keep_source_types_and_local_evidence(self):
        self.put('src/lib.rs', '''
            //! An arithmetic library.
            #![no_std]
            pub mod calc {
                pub fn stretch(n: i32) -> f64 { f64::from(n) / 32.0 }
                pub fn certificate(a: u64, b: u64) -> (u64, i128, i128) {
                    (fold(a, b), 1, -1)
                }
                fn fold(a: u64, b: u64) -> u64 { if b == 0 { a } else { a % b } }
                #[cfg(test)]
                pub fn conditional(a: i32) -> f64 { 123.0 }
            }
            pub mod other { fn fold(a: u64, b: u64) -> u64 { 345 } }
            pub fn wrong(n: u32) -> f64 { n as f64 }
            pub fn wrong_out(a: u64, b: u64) -> (u64, i128, u128) { (a, 0, 0) }
        ''')
        self.put('Calc.lean', '''
            module
            public import Init.Data.Float.Float
            public import Mathlib.Tactic
            def hidden (n : Int32) : Float := 99
            @[expose] public section
            namespace Numbers
            /-- No namespace qualification is needed at the call site. -/
            def decode (n : Int32) : Float :=
              let q := if n < 0 then -((-(n + 1)).toUInt32 + 1).toFloat else n.toUInt32.toFloat
              q / 32.0
            structure Frame where
              value : ℕ
            lemma witness (n : ℕ) : n = n := by rfl
            def shift {n : ℕ} (s : Frame) : ℕ :=
              have _h := witness n
              s.value
            def descend : ℕ → ℕ
              | 0 => 0
              | n + 1 => shift (n := n) ⟨descend n + 1⟩
              termination_by n => n
            def record (a b : ℕ) : ℕ × ℤ × ℤ :=
              (descend (a % b), 1, -1)
            def swapped (a b : Nat) : Nat × Int × Nat := (a, 1, b)
            def plain (a b : Nat) : Nat := a + b
            end Numbers
        ''')
        self.put('FuzzOracle/Other.lean', 'def distract (n : Int32) : Float := 0.0')
        self.put('src/fuzz.rs', 'pub fn wrapper(n: i32) -> f64 { 123.0 }')
        self.snapshot()
        items = {e['name']: e for e in inventory(self.repo)['endpoints']}
        self.assertEqual(set(items), {'calc::stretch', 'calc::certificate', 'Numbers.decode',
                                      'Numbers.record', 'Numbers.plain'})
        for name in ('calc::stretch', 'Numbers.decode'):
            self.assertEqual((items[name]['inputs'], items[name]['output']), (['i32'], 'f64-bits'))
        for name in ('calc::certificate', 'Numbers.record'):
            self.assertEqual((items[name]['inputs'], items[name]['output']),
                             (['u64', 'u64'], 'tuple<u64,i128,i128>'))
            self.assertIn('2^64-1', items[name]['comparison_domain'])
        self.assertEqual(items['Numbers.record']['source_inputs'], ['ℕ', 'ℕ'])
        self.assertEqual(items['Numbers.record']['source_output'], 'ℕ × ℤ × ℤ')
        self.assertEqual(items['calc::certificate']['source_output'], '(u64, i128, i128)')
        self.assertEqual(items['Numbers.plain']['inputs'], ['nat', 'nat'])
        self.assertEqual(items['calc::certificate']['possible_local_helpers'],
                         ['fn fold(a: u64, b: u64) -> u64 { if b == 0 { a } else { a % b } }'])
        helpers = items['Numbers.record']['possible_local_helpers']
        self.assertEqual([s.split()[1] for s in helpers], ['Frame', 'witness', 'shift', 'descend'])
        self.assertIn('s.value', helpers[2])
        self.assertIn('termination_by n => n', helpers[3])

    def test_no_std_only_at_crate_start_and_attributes_do_not_open_scopes(self):
        for name, prefix in [('gated', '#![no_std]\n#![cfg(test)]'), ('late', 'use core;\n#![no_std]'),
                             ('outer', '#[no_std]'), ('nested', 'pub mod x { #![no_std]')]:
            self.put(name + '.rs', prefix + '\npub fn bad(n: i32) -> f64 { n as f64 }'
                     + ('}' if name == 'nested' else ''))
        self.put('Guarded.lean', '@[unknown] public section\ndef hidden (n : Int32) : Float := 0\nend')
        self.snapshot()
        self.assertEqual(inventory(self.repo)['endpoints'], [])

    def test_go_only_exported_read_only_word_functions(self):
        self.put('calc.go', '''
            package tools
            var global int32
            func Score(xs []uint32, key uint32) int32 {
                for i, v := range xs {
                    if v == key { return int32(i) }
                }
                return -1
            }
            func Fold(xs []uint32, key uint32) uint32 { return key }
            func hidden(xs []uint32, key uint32) int32 { return -1 }
            func (z State) Method(xs []uint32, key uint32) int32 { return -1 }
            func Wrong(xs []uint16, key uint32) int32 { return -1 }
            func WrongResult(xs []uint32, key uint32) int { return -1 }
            func Mutation(xs []uint32, key uint32) int32 { xs[0]++; return 0 }
            func MutateAlias(xs []uint32, key uint32) int32 { ys := xs; ys[0] <<= 2; return 0 }
            func ReadGlobal(xs []uint32, key uint32) int32 { global := global; return global }
            func Escaped(xs []uint32, key uint32) int32 {
                for global := range xs { if global > 2 { break } }
                return global
            }
            func Global(xs []uint32, key uint32) int32 { global++; return global }
            func Wrapper(xs []uint32, key uint32) int32 { return unknown(xs, key) }
            func Effect(xs []uint32, key uint32) int32 { println(key); return 0 }
            var decoy = `func Nope(xs []uint32, k uint32) int32 { return 0 }`
        ''')
        self.put('calc_test.go', 'package tools\nfunc TestFake(xs []uint32, k uint32) int32 { return 0 }')
        self.snapshot()
        items = inventory(self.repo)['endpoints']
        self.assertEqual({e['name'] for e in items}, {'Score', 'Fold'})
        for e in items:
            self.assertEqual((e['language'], e['inputs'], e['output']),
                             ('go', ['list<u32>', 'u32'], 'word32'))
            self.assertFalse(e['body'].endswith('}'))

    def test_lean_dependency_evidence_includes_recursion_and_nullary_constants(self):
        self.put('Math.lean', '''
            namespace Model
            def fallback : UInt32 := 0xFFFF
            def step (k : Nat) : Nat := k - 1
            def descend (n : Nat) : Nat :=
              if h : 0 < n then descend (step n) else 0
            termination_by n
            decreasing_by omega
            def apply (xs : List UInt32) (key : UInt32) : UInt32 :=
              if descend xs.length == 0 then key else fallback
            end Model
            namespace Other
            def fallback : UInt32 := 12
            end Other
        ''')
        self.snapshot()
        catalog = inventory(self.repo)
        item, = [e for e in catalog['endpoints'] if e['name'] == 'Model.apply']
        helpers = '\n'.join(item['possible_local_helpers'])
        for evidence in ('def fallback : UInt32 := 0xFFFF', 'def step ', 'def descend '):
            self.assertIn(evidence, helpers)
        self.assertNotIn(':= 12', helpers)
        self.assertNotIn('def apply ', helpers)
        self.assertNotIn('Model.fallback', {e['name'] for e in catalog['endpoints']})

    def test_rejected_limits_do_not_leak_partial_declarations(self):
        self.put('Large.rs', 'pub fn big(s: &str) -> String { "' + 'A' * 100 + '".to_string() }')
        self.put('Counter.lean', 'def step (n : Nat) : Nat := n + 1')
        self.snapshot()
        with patch.object(pair_inventory, 'MAX_SNIPPET_BYTES', 64):
            result = inventory(self.repo)
        self.assertEqual([e['name'] for e in result['endpoints']], ['step'])
        self.assertEqual(result['exclusions']['snippet_bytes'], 1)


if __name__ == '__main__':
    unittest.main()
