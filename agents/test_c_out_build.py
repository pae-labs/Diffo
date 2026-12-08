import hashlib
from pathlib import Path
import subprocess
import tempfile
import unittest

from c_out_build import build


class COutBuildTests(unittest.TestCase):
    def test_renamed_pinned_modules_and_independent_c_result(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            (repo / 'c').mkdir()
            (repo / 'Model').mkdir()
            header = '#define SPACE 8\nint render(double x, char *s, int *p);\n'
            cdecl = 'int render(double x, char *s, int *p) { fill(s); *p = (int)x; return 7; }'
            decl = 'def observe (_bits _mode : Nat) (_nd : Int) : Out := ⟨"007", 1, false⟩'
            files = {'lean-toolchain': 'leanprover/lean4:v4.36.0', 'c/api.h': header,
                     'c/helper.h': 'static void fill(char *s) { s[0]=48;s[1]=48;s[2]=55;s[3]=0; }',
                     'c/impl.c': '#include "api.h"\n#include "helper.h"\n' + cdecl + '\n',
                     'Model/Types.lean': 'namespace Other\nstructure Out where\n  text : String\n  point : Int\n  negative : Bool\nend Other\n',
                     'Model/Number.lean': 'import Model.Types\nnamespace Other\n' + decl + '\nend Other\n'}
            for path, data in files.items():
                (repo / path).write_text(data)

            def git(*args):
                return subprocess.check_output(['git', '-C', tmp, *args], text=True).strip()

            git('init', '-q'); git('add', '.')
            git('-c', 'user.name=Test', '-c', 'user.email=test@example.org', '-c', 'commit.gpgsign=false', 'commit', '-qm', 'fixture')
            (repo / 'c/helper.h').unlink()
            (repo / 'Model/Types.lean').unlink()
            shape = dict(inputs=['positive-f64-bits'], output='decimal-digits-out')
            c = dict(id='c', name='render', language='c', path='c/impl.c', line=3, source=cdecl,
                     header='c/api.h', capacity_macro='SPACE', capacity=8, **shape)
            l = dict(id='lean', name='Other.observe', language='lean', path='Model/Number.lean', line=3,
                     source=decl, fields=dict(digits='text', decpt='point', sign='negative'), **shape)
            receipt = build(repo, repo, {'revision': git('rev-parse', 'HEAD'), 'endpoints': [c, l]}, c, l,
                            [(4607182418800017408,)], 'f64-digits-out')
            self.assertEqual(receipt['direct'], {'original': ['7 007 1'], 'lean': ['3 007 1']})
            for path, digest in receipt['artifacts_sha256'].items():
                self.assertEqual(hashlib.sha256((repo / 'build' / path).read_bytes()).hexdigest(), digest)
