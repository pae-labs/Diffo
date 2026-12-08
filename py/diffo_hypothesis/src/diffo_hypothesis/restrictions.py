"""Declared restrictions on a generator's inputs.

A restriction says when a condition holds on a plain input row. `check`
describes success conditions, not a filter: violating a checked condition is
useful input, and only budget violations are excluded
(docs/system-design.md, "The message format").
"""

from collections.abc import Callable
from dataclasses import dataclass

#: `budget` limits what we chose to sample; `checked` labels a property the
#: port claims and the generator can violate on purpose; `documented` quotes
#: upstream documentation (confirmed by a string search, never violated).
KINDS = ("budget", "checked", "documented")


@dataclass(frozen=True)
class Restriction:
    """One declared input-domain restriction.

    `holds` receives a plain input row and answers whether the condition
    holds; it never raises for a row of the unit's input type.
    """

    id: str
    kind: str
    source: str
    quote: str
    units: tuple[str, ...]
    holds: Callable[[dict], bool]

    def __post_init__(self):
        if type(self.id) is not str or not self.id:
            raise ValueError("restriction id must be a nonempty string")
        if self.kind not in KINDS:
            raise ValueError(f"restriction kind must be one of {KINDS}, got {self.kind!r}")
        if type(self.source) is not str or type(self.quote) is not str:
            raise ValueError("restriction source and quote must be strings")
        if (type(self.units) is not tuple or not self.units
                or not all(type(unit) is str for unit in self.units)):
            raise ValueError("restriction units must be a nonempty tuple of unit names")
        if not callable(self.holds):
            raise ValueError("restriction holds must be callable")

    def describe(self):
        """The wire form a `describe` answer lists; `holds` stays local."""
        return {key: getattr(self, key) for key in ("id", "kind", "source", "quote", "units")}


def applicable(restrictions, unit):
    """The restrictions that apply to `unit`; all of them when None."""
    return (r for r in restrictions if unit is None or unit in r.units)
