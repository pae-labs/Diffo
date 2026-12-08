import hashlib
import subprocess
import tempfile
import unittest
from pathlib import Path

from pair_inventory import inventory
from text_adapter_build import build, _sources


class TextAdapterBuildTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.repo = Path(tmp.name)
        self.target = self.repo / 'generated'
        (self.repo / 'lib.rs').write_text('''pub mod words {
    pub fn prefix(s: &str) -> String { format!("\\0{}\\n", s) }
    pub fn unused(s: &str) -> String { s.to_uppercase() }
    pub fn choose(s: &str) -> Option<String> {
        if s.is_empty() { None } else { Some(prefix(s)) }
    }
    pub fn owned(s: String) -> Option<String> { Some(s) }
}
''')
        (self.repo / 'Words.lean').write_text('''namespace Library
def Other.observe? (s : String) : Option String :=
  if s.isEmpty then some "" else some (s ++ "\\n")
end Library
''')
        for args in [('init', '-q'), ('add', '.'), ('-c', 'user.name=Fixture', '-c', 'user.email=f@example.org',
                    '-c', 'commit.gpgsign=false', 'commit', '-qm', 'initial')]:
            subprocess.run(['git', *args], cwd=self.repo, check=True)
        self.catalog = inventory(self.repo)
        self.entries = {entry['name']: entry for entry in self.catalog['endpoints']}
        self.rust = self.entries['words::choose']
        self.lean = self.entries['Library.Other.observe?']

    def test_only_raw_selected_source_and_referenced_sibling_are_emitted(self):
        fake = {**self.rust, 'source': 'arbitrary model output'}
        rust, lean, selected = _sources(self.catalog, fake, self.lean, [''])
        self.assertIn(self.rust['source'], rust)
        self.assertIn(self.entries['words::prefix']['source'], rust)
        self.assertNotIn('arbitrary model output', rust)
        self.assertNotIn('fn unused', rust)
        self.assertIn(self.lean['source'], lean)
        self.assertEqual([item['name'] for item in selected], ['words::choose', 'Library.Other.observe?', 'words::prefix'])

    def test_owned_string_is_rejected_despite_identical_discovery_shape(self):
        with self.assertRaisesRegex(ValueError, 'Rust signature'):
            _sources(self.catalog, self.entries['words::owned'], self.lean, [])

    def test_compiled_direct_results_use_full_option_and_pinned_sources(self):
        (self.repo / 'lib.rs').write_text('uncommitted garbage')
        probes = ['', '界🙂', ' "\\ ']
        evidence = build(self.target, self.catalog, self.rust, self.lean, probes)
        self.assertEqual(evidence['direct'], {
            'original': [None, '\0界🙂\n', '\0 "\\ \n'],
            'lean': ['', '界🙂\n', ' "\\ \n'],
        })
        self.assertEqual(evidence['revision'], self.catalog['revision'])
        for name, digest in evidence['artifacts_sha256'].items():
            self.assertEqual(hashlib.sha256((self.target / 'build' / name).read_bytes()).hexdigest(), digest)

    def test_missing_local_dependency_is_reported_by_the_compiler(self):
        self.catalog['endpoints'].remove(self.entries['words::prefix'])
        with self.assertRaisesRegex(ValueError, r'(?s)Rust compilation.*prefix'):
            build(self.target, self.catalog, self.rust, self.lean, [])
        self.assertFalse((self.target / 'build' / 'original-worker').exists())
