"""Native toolchain integration for the ABI, independent of the survey project and Codex."""
import shutil
import subprocess

import pytest

from auto_prepare import configure
from pair_inventory import inventory
from text_adapter_accept import accept
from text_adapter_build import build


@pytest.mark.skipif(not all(shutil.which(c) for c in ('bwrap', 'rustc', 'elan')), reason='native toolchains required')
def test_non_greeting_native_options_and_corrupt_binding(tmp_path):
    if 'leanprover/lean4:v4.18.0' not in subprocess.check_output(['elan','toolchain','list'], text=True):
        pytest.skip('requires the pinned Lean toolchain')
    project = tmp_path/'local'
    project.mkdir()
    (project/'lib.rs').write_text('pub fn label(s: &str) -> Option<String> {\n'
        '    if s.is_empty() { None } else { Some(format!("{}\\n", s)) }\n}\n')
    (project/'Marker.lean').write_text('def annotate (s : String) : Option String :=\n'
        '  if s.isEmpty then some "" else some (s ++ "\\n")\n')
    def git(*args):
        subprocess.run(['git','-C',project,*args], check=True, capture_output=True)
    git('init','-q'); git('add','.'); git('-c','user.name=test','-c','user.email=test@invalid',
                                          '-c','commit.gpgsign=false','commit','-qm','neutral text functions')
    catalog = inventory(project)
    sides = {e['language']:e for e in catalog['endpoints']}
    target = tmp_path/'target'; target.mkdir()
    configure(target, project, catalog['revision'])
    probes = ['', ' ', 'é界🙂']
    built = build(target, catalog, sides['rust'], sides['lean'], probes)
    expected = {'original':[None,' \n','é界🙂\n'], 'lean':['',' \n','é界🙂\n']}
    assert built['direct'] == expected
    assert accept(target, probes, expected)['mismatch_count'] == 1
    # Swapping the generated binaries must not pass even if the classifier would still see a mismatch.
    shutil.copyfile(target/'build/lean-worker', target/'build/original-worker')
    with pytest.raises(ValueError):
        accept(target, probes, expected)
