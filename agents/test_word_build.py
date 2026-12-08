import hashlib
import subprocess
import tempfile
import unittest
from pathlib import Path

from pair_inventory import inventory
from text_adapter_build import _sandbox
from word_build import _observations, _sources, build


class WordBuildTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.repo = Path(tmp.name)
        self.target = self.repo / 'out'
        self.target.mkdir()
        (self.repo / 'lean-toolchain').write_text('leanprover/lean4:v4.18.0\n')
        (self.repo / 'lib.rs').write_text('''pub mod sample {
    pub fn choose(xs: &[u32], key: u32) -> i32 {
        if xs.is_empty() { -1 } else { (xs[0] ^ key) as i32 }
    }
}
''')
        (self.repo / 'choose.go').write_text('''package tokens
func Choose(xs []uint32, key uint32) uint32 {
    if len(xs) == 0 { return ^uint32(0) }
    return xs[0] ^ key
}
''')
        (self.repo / 'Value.lean').write_text('''namespace Sample
private def miss : UInt32 := 4294967295
def choose (xs : List UInt32) (key : UInt32) : UInt32 :=
  match xs with
  | [] => miss
  | v :: _ => v ^^^ key
end Sample
''')
        for args in [('init', '-q'), ('add', 'lib.rs', 'choose.go', 'Value.lean', 'lean-toolchain'),
                     ('-c', 'user.name=Test', '-c', 'user.email=t@example.org', '-c', 'commit.gpgsign=false',
                      'commit', '-qm', 'fixture')]:
            subprocess.run(['git', *args], cwd=self.repo, check=True)
        self.catalog = inventory(self.repo)
        self.endpoints = {e['language']: e for e in self.catalog['endpoints']}

    def compile(self, language):
        return build(self.target, self.repo, self.catalog, self.endpoints[language], self.endpoints['lean'],
                     [([], 0), ([0, 7], 4294967295), ([7], 3)])

    def check_wire(self, side, absent):
        exe = self.target / 'build' / f'{side}-worker'
        box = _sandbox() + ['--ro-bind', str(exe), '/worker', '--tmpfs', '/tmp', '--chdir', '/tmp',
                            '--remount-ro', '/', '--', '/worker']
        output = subprocess.run(box, input=b'e 2 0 4294967295\nr 0\nr 3 7\n', env={}, check=True,
                                capture_output=True, timeout=15)
        self.assertEqual(output.stdout, f'2 0 4294967295\n{absent}\n4\n'.encode())

    def test_pinned_rust_signed_and_lean_unsigned_direct_observations(self):
        (self.repo / 'lib.rs').unlink()
        (self.repo / 'Value.lean').write_text('uncommitted garbage')
        (self.repo / 'lean-toolchain').write_text('uncommitted version')
        metadata = self.compile('rust')
        self.assertEqual(metadata['original_result'], 'i32')
        self.assertEqual(metadata['lean_result'], 'u32')
        self.assertEqual(metadata['direct'], {'original': [-1, -1, 4], 'lean': [4294967295, 4294967295, 4]})
        self.assertEqual(metadata['lean_toolchain'], 'leanprover/lean4:v4.18.0')
        self.check_wire('original', -1)
        self.check_wire('lean', 4294967295)
        for artifact, digest in metadata['artifacts_sha256'].items():
            self.assertEqual(hashlib.sha256((self.target / 'build' / artifact).read_bytes()).hexdigest(), digest)

    def test_stdlib_only_go_standalone_unsigned(self):
        metadata = self.compile('go')
        self.assertEqual(metadata['original_result'], 'u32')
        self.assertEqual(metadata['direct']['original'], [4294967295, 4294967295, 4])
        self.check_wire('original', 4294967295)

    def test_uninventoried_selection_rejected_before_compilation(self):
        with self.assertRaisesRegex(ValueError, 'inventory endpoint'):
            build(self.target, self.repo, self.catalog, {'id': 'other'}, self.endpoints['lean'], [])
        self.assertFalse((self.target / 'build').exists())

    def test_exact_word_signatures_exclude_other_widths_and_owned_lists(self):
        for language, old, new in [('rust', '&[u32]', 'Vec<u32>'), ('rust', '-> i32', '-> i64'),
                                   ('go', '[]uint32', '[]int32'), ('lean', 'List UInt32', 'List UInt64')]:
            with self.subTest(language=language, replacement=new):
                altered = {**self.endpoints[language], 'source': self.endpoints[language]['source'].replace(old, new)}
                original = self.endpoints['rust'] if language == 'lean' else altered
                lean = altered if language == 'lean' else self.endpoints['lean']
                with self.assertRaisesRegex(ValueError, 'signature'):
                    _sources(original, lean, lean['source'], [])

    def test_catalog_source_cannot_change_pinned_declaration(self):
        self.endpoints['rust']['source'] = self.endpoints['rust']['source'].replace('-1', '-2')
        with self.assertRaisesRegex(ValueError, 'pinned'):
            self.compile('rust')

    def test_direct_output_is_one_native_range_decimal_per_probe(self):
        for data, count, form in [(b'-1\n', 1, 'u32'), (b'2147483648\n', 1, 'i32'),
                                  (b'1', 1, 'i32'), (b'01\n', 1, 'u32'), (b'0\n1\n', 1, 'u32')]:
            with self.subTest(data=data, count=count, form=form), self.assertRaises(ValueError):
                _observations(data, count, form)
