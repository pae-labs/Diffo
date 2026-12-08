import hashlib
from pathlib import Path
import subprocess
import tempfile
import unittest

from numeric_build import _lean_projection, _observations, _rust_projection, build
from text_adapter_build import _sandbox


def entry(lang, name, decl, file):
    path = 'lib.rs' if lang == 'rust' else 'Model.lean'
    line = file[:file.index(decl)].count('\n') + 1
    return dict(id=f'{lang}:{path}:{line}:{name}', language=lang, name=name, line=line, path=path, source=decl)


class NumericBuildTests(unittest.TestCase):
    def test_only_pinned_root_private_calls_are_copied(self):
        root = 'pub fn calc(a: u64, b: u64) -> (u64,i128,i128) { (inner(a,b), 0, 1) }'
        helper = 'fn inner(a: u64,b: u64) -> u64 { a + b }'
        source = f'#![no_std]\nmod other {{ fn inner() {{ unreachable!() }} }}\n{root}\n{helper}\n'
        selected = entry('rust', 'calc', root, source)
        result, spans = _rust_projection(selected, source, 'u64-bezout')
        self.assertIn(helper, result)
        self.assertNotIn('unreachable', result)
        self.assertEqual({s['name'] for s in spans}, {'calc', 'inner'})
        for invalid in [source.replace(helper, '#[cfg(test)]\n' + helper), source + helper,
                        source.replace(helper, helper.replace('a + b', 'std::process::exit(0)'))]:
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                _rust_projection(selected, invalid, 'u64-bezout')

    def test_proof_dependency_closure_keeps_bodies_and_rejects_placeholders(self):
        lemma = 'lemma bounded (a : ℕ) : a = a := by\n  rfl'
        helper = 'def small (a : ℕ) : ℕ := by\n  have h := bounded a\n  exact a'
        endpoint = 'def certificate (a b : ℕ) : ℕ × ℤ × ℤ :=\n  (small a, b, 0)'
        source = f'import Mathlib.Tactic\nnamespace N\n{lemma}\n{helper}\n{endpoint}\ndef unused := true\nend N\n'
        selected = entry('lean', 'N.certificate', endpoint, source)
        result, evidence = _lean_projection(selected, source, 'u64-bezout')
        for declaration in (lemma, helper, endpoint):
            self.assertIn(declaration, result)
        self.assertNotIn('def unused', result)
        self.assertEqual(evidence['source_imports'], ['Mathlib.Tactic'])
        self.assertEqual(evidence['projection_imports'], ['Std'])
        with self.assertRaises(ValueError):
            _lean_projection(selected, source.replace('  rfl', '  sorry'), 'u64-bezout')

    def test_direct_observations_do_not_narrow_lean_integers_or_normalize(self):
        self.assertEqual(_observations(b'0 0 -340282366920938463463374607431768211456\n', 1, 'u64-bezout'),
                         ['0 0 -340282366920938463463374607431768211456'])
        for data, abi in [(b'18446744073709551616\n', 'i32-f64'), (b'01\n', 'i32-f64'),
                          (b'-1 0 0\n', 'u64-bezout'), (b'0 -0 1\n', 'u64-bezout'), (b'0', 'i32-f64')]:
            with self.subTest(data=data), self.assertRaises(ValueError):
                _observations(data, 1, abi)

    def test_compiled_typed_probes_and_wire_use_pinned_blobs(self):
        fixtures = [
            ('i32-f64', '4.35.0', 'pub fn negative(_: i32) -> f64 { -0.0 }',
             'def negative (_a : Int32) : Float := -0.0', [(-2147483648,)], '9223372036854775808'),
            ('i32-f64', '4.35.0', 'pub fn undefined(a: i32) -> f64 { (a as f64 - a as f64) / 0.0 }',
             'def undefined (a : Int32) : Float := (a.toFloat - a.toFloat) / 0.0', [(7,)], '9221120237041090560'),
            ('u64-bezout', '4.30.0-rc2', 'pub fn any(a: u64, b: u64) -> (u64, i128, i128) { (a, -(b as i128), 1) }',
             'def any (a b : ℕ) : ℕ × ℤ × ℤ :=\n  have _h := bounded a\n  (a, -(b : ℤ), 1)',
             [(18446744073709551615, 18446744073709551614)], '18446744073709551615 -18446744073709551614 1'),
        ]
        for abi, version, rust, lean, probes, expected in fixtures:
            with self.subTest(abi=abi), tempfile.TemporaryDirectory() as tmp:
                repo = Path(tmp)
                name = rust.split('fn ')[1].split('(')[0]
                proof = 'lemma bounded (a : ℕ) : 0 ≤ a := by omega\n' if abi == 'u64-bezout' else ''
                module = f'namespace N\n{proof}{lean}\nend N\n'
                for path, text in [('lib.rs', rust), ('Model.lean', module), ('lean-toolchain', 'leanprover/lean4:v' + version)]:
                    (repo / path).write_text(text)
                def git(*args):
                    return subprocess.check_output(['git', '-C', tmp, *args], text=True).strip()
                git('init', '-q')
                git('add', 'lib.rs', 'Model.lean', 'lean-toolchain')
                git('-c', 'user.name=Test', '-c', 'user.email=t@example.org', '-c', 'commit.gpgsign=false', 'commit', '-qm', 'fixture')
                original = entry('rust', name, rust, rust)
                model = entry('lean', 'N.' + name, lean, module)
                catalog = {'revision': git('rev-parse', 'HEAD'), 'endpoints': [original, model]}
                (repo / 'lib.rs').unlink()
                out = repo / 'out'
                out.mkdir()
                metadata = build(out, repo, catalog, original, model, probes, abi)
                self.assertEqual(metadata['direct'], {'original': [expected], 'lean': [expected]})
                for artifact, digest in metadata['artifacts_sha256'].items():
                    self.assertEqual(hashlib.sha256((out / 'build' / artifact).read_bytes()).hexdigest(), digest)
                args = ' '.join(map(str, probes[0]))
                for side in ('lean', 'original'):
                    binary = out / 'build' / (side + '-worker')
                    cmd = _sandbox() + ['--ro-bind', str(binary), '/worker', '--tmpfs', '/tmp', '--chdir', '/tmp',
                                        '--remount-ro', '/', '--', '/worker']
                    p = subprocess.run(cmd, capture_output=True, text=True, input=f'e {args}\nr {args}\n', timeout=10, check=True)
                    self.assertEqual(p.stdout, f'{args}\n{expected}\n')
