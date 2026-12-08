from pathlib import Path, PurePosixPath
import subprocess
import tempfile
import unittest

from c_out_build import _modules
from julia_pair_build import _dispatch_proof, _workers
from word_build import _blob


class JuliaPairBuildTests(unittest.TestCase):
    def test_large_imports_use_verbatim_pinned_sources_and_shared_byte_budget(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            subprocess.run(['git', 'init', '-q', tmp], check=True)
            entry = 'module\n/- ignored /- import Fake -/ -/\npublic meta import all\n Model.Prim\npublic section\n'
            # This valid multiline string is outside the restricted declaration inventory grammar.
            prim = 'def example := "lots\nof words\nimport NotAModule"\n' + ('-- prose\n' * 33000)
            (repo / 'Model').mkdir()
            for name, text in [('Subject', entry), ('Prim', prim)]:
                (repo / 'Model' / (name + '.lean')).write_text(text)
            subprocess.run(['git', '-C', tmp, 'add', 'Model'], check=True)
            subprocess.run(['git', '-C', tmp, '-c', 'user.name=test', '-c', 'user.email=test@example.org',
                            '-c', 'commit.gpgsign=false', 'commit', '-qm', 'fixture'], check=True)
            rev = subprocess.check_output(['git', '-C', tmp, 'rev-parse', 'HEAD'], text=True).strip()
            (repo / 'Model/Prim.lean').unlink()
            args = repo, rev, PurePosixPath('.'), {'path': 'Model/Subject.lean'}
            with self.assertRaisesRegex(ValueError, 'bounded pinned blob'):
                _blob(repo, rev, 'Model/Prim.lean')
            name, modules = _modules(*args, max_file_bytes=2**20, max_total_bytes=2**20)
            self.assertEqual(name, 'Model.Subject')
            self.assertEqual(list(modules), ['Model.Prim', 'Model.Subject'])
            self.assertEqual(modules['Model.Prim'][1], prim.encode())
            with self.assertRaisesRegex(ValueError, 'closure byte limit'):
                _modules(*args, max_file_bytes=2**20, max_total_bytes=len(prim))

    def test_runtime_dispatch_proof_checks_commit_owner_method_file_and_line(self):
        pin = 'a' * 40
        entry = {'name': 'gcd', 'path': 'base/renamed.jl', 'line': 81}
        fields = ['1.14.0-DEV.123', pin, 'Base', 'gcd', 'base/renamed.jl', '81']
        frame = lambda parts: ('\n'.join(parts) + '\n').encode()
        self.assertEqual(_dispatch_proof(frame(fields), entry, pin)['line'], 81)
        for i, bad in enumerate(['b' * 40, 'Other', 'lcm', 'base/other.jl', '82'], 1):
            with self.subTest(field=i), self.assertRaisesRegex(ValueError, 'dispatch'):
                _dispatch_proof(frame(fields[:i] + [bad] + fields[i+1:]), entry, pin)

    def test_render_only_admits_public_integer_operations_and_bounded_literals(self):
        lean = {'name': 'Model.Integer.observe'}
        julia, model = _workers('gcd', 'Model.Subject', lean, [(-128, 127)])
        self.assertIn('Base.gcd', julia)
        self.assertIn('Model.Integer.observe', model)
        self.assertIn('import Model.Subject', model)
        for name, module, endpoint, probes in [
                ('include', 'Model.Subject', lean, [(0, 0)]),
                ('gcd(1,2)', 'Model.Subject', lean, [(0, 0)]),
                ('gcd', 'Model\n#eval', lean, [(0, 0)]),
                ('gcd', 'Model.Subject', {'name': 'observe\n#eval'}, [(0, 0)]),
                ('gcd', 'Model.Subject', lean, [(-129, 0)]),
                ('gcd', 'Model.Subject', lean, [(True, 0)])]:
            with self.subTest(name=name, probes=probes), self.assertRaises(ValueError):
                _workers(name, module, endpoint, probes)
        self.assertIn('Base.lcm', _workers('lcm', 'Other.Module', lean, [(0, 1)])[0])
