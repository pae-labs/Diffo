"""Validate and compare Diffo's required record fields and their allowed wire tags."""

import argparse
import json
from pathlib import Path
import re
import sys
import tomllib


PILOT_UNITS = frozenset(('new', 'len', 'bool', 'get', 'search', 'slice', 'errors'))
WIRE_TAGS = frozenset(('int', 'none', 'bool', 'bytes', 'str', 'float', 'list', 'tuple', 'record'))
NAME = re.compile(r'[A-Za-z_][A-Za-z_0-9-]*')
MAX_SCHEMA_BYTES = 64 * 1024


def load_schema(path: Path, expected_units=None) -> dict[str, dict[str, frozenset[str]]]:
    with path.open('rb') as source:
        data = source.read(MAX_SCHEMA_BYTES + 1)
    if len(data) > MAX_SCHEMA_BYTES:
        raise ValueError(f'{path}: input schema exceeds {MAX_SCHEMA_BYTES} bytes')
    try:
        tables = tomllib.loads(data.decode('utf-8'))
    except (ValueError, RecursionError) as exc:
        raise ValueError(f'{path}: invalid TOML') from exc
    if not tables or (expected_units is not None and tables.keys() != set(expected_units)):
        raise ValueError(f'{path}: missing or unexpected units')

    schema = {}
    for unit, fields in tables.items():
        if not NAME.fullmatch(unit) or type(fields) is not dict or not fields:
            raise ValueError(f'{path}: expected a named, nonempty unit table')
        schema[unit] = {}
        for name, tags in fields.items():
            if not NAME.fullmatch(name) or not isinstance(tags, list) or not tags or not all(
                    type(tag) is str and tag in WIRE_TAGS for tag in tags):
                raise ValueError(f'{path}: {unit}.{name} must list known wire tags')
            allowed = frozenset(tags)
            if len(allowed) != len(tags):
                raise ValueError(f'{path}: {unit}.{name} repeats a wire tag')
            schema[unit][name] = allowed
    return schema


def check_fixture_fields(schema, fixture_file):
    for example in json.loads(fixture_file.read_bytes())['fixtures']:
        unit = example['unit']
        fields = example['value']['record']
        expected = schema.get(unit, {})
        if expected.keys() != fields.keys():
            raise ValueError(f'{unit}: declared fields do not match an upstream example')
        for name, value in fields.items():
            if not isinstance(value, dict) or len(value) != 1 or next(iter(value)) not in expected[name]:
                raise ValueError(f'{unit}.{name}: handoff rejects an upstream example')


def differences(independent, driver):
    for unit in sorted(independent):
        if unit not in driver:
            yield f'{unit}: missing unit'
            continue
        for field in sorted(independent[unit]):
            if field not in driver[unit]:
                yield f'{unit}.{field}: missing field'
            elif missing := independent[unit][field] - driver[unit][field]:
                yield f'{unit}.{field}: missing tags: {", ".join(sorted(missing))}'
        for field in sorted(driver[unit].keys() - independent[unit].keys()):
            yield f'{unit}.{field}: extra required field'


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='action', required=True)
    validate = commands.add_parser('validate', help='validate one schema, without seeing another')
    validate.add_argument('--pilot', action='store_true', help='require the seven pyform-range units')
    validate.add_argument('--fixtures', type=Path, help='also check input fields and tags of trusted examples')
    validate.add_argument('file', type=Path)
    compare = commands.add_parser('compare', help='report where the driver omits or narrows original inputs')
    compare.add_argument('--independent', required=True, type=Path)
    compare.add_argument('--driver', required=True, type=Path)
    args = parser.parse_args(argv)
    try:
        if args.action == 'validate':
            schema = load_schema(args.file, expected_units=PILOT_UNITS if args.pilot else None)
            if args.fixtures:
                check_fixture_fields(schema, args.fixtures)
            return 0
        issues = list(differences(load_schema(args.independent), load_schema(args.driver)))
    except (ValueError, OSError, KeyError, TypeError) as exc:
        print(exc, file=sys.stderr)
        return 2
    if issues:
        print('\n'.join(issues))
        return 1
    print('driver covers the independent schema')
    return 0


if __name__ == '__main__':
    sys.exit(main())
