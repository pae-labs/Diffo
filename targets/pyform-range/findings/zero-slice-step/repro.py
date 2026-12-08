"""A public, modeled exception is a result; no successful slice is claimed."""
r = range(0, 0)
s = slice(None, None, 0)
try:
    r[s]
except ValueError as error:
    assert str(error) == 'slice step cannot be zero'
    print(f'ValueError: {error}')
else:
    raise AssertionError('expected zero slice step to raise ValueError')
