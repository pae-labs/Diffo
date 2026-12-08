from pathlib import Path
import subprocess
import sys

import pytest

from input_types import load_schema, main


@pytest.fixture
def schemas(tmp_path):
    independent = tmp_path / 'independent.toml'
    independent.write_text('[new]\na=["int"]\ns=["int", "none"]\n[get]\ni=["int"]\n')
    return independent, tmp_path / 'driver.toml'


def test_cli_accepts_driver_superset_and_ignores_tag_order(schemas):
    independent, driver = schemas
    driver.write_text('[get]\ni=["int"]\n[new]\ns=["none","int"]\na=["int","bool"]\n[len]\na=["int"]\n')
    result = subprocess.run([sys.executable, Path(__file__).with_name('input_types.py'),
                             'compare', '--driver', driver, '--independent', independent],
                            capture_output=True, text=True)
    assert result.returncode == 0, result.stderr


def test_driver_narrowing_lists_unit_field_and_tag_together(schemas, capsys):
    independent, driver = schemas
    driver.write_text('[new]\ns=["int"]\n')
    assert main(['compare', '--driver', str(driver), '--independent', str(independent)]) == 1
    assert capsys.readouterr().out.splitlines() == [
        'get: missing unit', 'new.a: missing field', 'new.s: missing tags: none']


def test_driver_cannot_require_another_argument(schemas, capsys):
    independent, driver = schemas
    driver.write_text(independent.read_text() + 'n=["int"]\n')
    assert main(['compare', '--independent', str(independent), '--driver', str(driver)]) == 1
    assert 'get.n: extra required field' in capsys.readouterr().out


@pytest.mark.parametrize('invalid', ['', '[new]', 'new=[]', '[new]\na="int"', '[new]\na=[]',
                                     '[new]\na=["nat"]', '[new]\na=["int","int"]',
                                     '[new]\na=[["int"]]', '[new]\na=[true]', '[new.a]\ns=["int"]',
                                     '[new]\na=["int"]\na=["none"]'])
def test_invalid_schema_is_not_a_success_or_comparison(schemas, invalid):
    independent, driver = schemas
    driver.write_text(invalid)
    assert main(['compare', '--independent', str(independent), '--driver', str(driver)]) == 2
    assert main(['validate', str(driver)]) == 2


def test_validate_before_reveal_requires_all_pilot_units(schemas):
    independent, _ = schemas
    assert load_schema(independent)['new']['s'] == {'int', 'none'}
    assert main(['validate', str(independent)]) == 0
    assert main(['validate', '--pilot', str(independent)]) == 2
    with pytest.raises(ValueError, match='unit'):
        load_schema(independent, expected_units={'new'})


def test_reference_schema_has_all_pilot_units():
    path = Path(__file__).resolve().parents[1] / 'targets/pyform-range/driver/input-type.toml'
    assert main(['validate', '--pilot', str(path)]) == 0


def test_handoff_must_accept_upstream_example_types(schemas, tmp_path):
    independent, driver = schemas
    fixtures = tmp_path / 'fixtures.json'
    fixtures.write_text('{"fixtures":[{"unit":"new","value":{"record":{"a":{"int":"0"},"s":{"none":null}}}}]}')
    args = ['validate', '--fixtures', str(fixtures)]
    assert main([*args, str(independent)]) == 0
    driver.write_text(independent.read_text().replace(',"none"', '').replace(', "none"', ''))
    assert main([*args, str(driver)]) != 0
