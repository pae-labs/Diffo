"""Generators for Diffo.

A thin layer over Hypothesis: declared restrictions, encoding values into the
Diffo message format, and the generator process. See docs/system-design.md.

This package imports cleanly without Hypothesis installed: the parts below
are eager, the Hypothesis-backed parts (`Generator`, `fuzz_one_input`,
`violating`) load on first use. A target's pinned CPython checkout
relies on that to run its own restriction self-check through this library.
"""

from diffo_hypothesis.encoding import (
    DECIMAL,
    ProtocolError,
    decode_row,
    decode_value,
    encode_row,
    encode_value,
)
from diffo_hypothesis.protocol import (
    HEX,
    Units,
    handle_request,
    samples,
    serve,
)
from diffo_hypothesis.restrictions import KINDS, Restriction, applicable

_HYPOTHESIS_BACKED = ("Generator", "fuzz_one_input", "violating")


def __getattr__(name):
    if name in _HYPOTHESIS_BACKED:
        from diffo_hypothesis import generator

        return getattr(generator, name)
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")


def __dir__():
    return sorted(set(globals()) | set(_HYPOTHESIS_BACKED))


__all__ = (
    "DECIMAL",
    "HEX",
    "KINDS",
    "ProtocolError",
    "Restriction",
    "Units",
    "applicable",
    "decode_row",
    "decode_value",
    "encode_row",
    "encode_value",
    "handle_request",
    "samples",
    "serve",
) + _HYPOTHESIS_BACKED
