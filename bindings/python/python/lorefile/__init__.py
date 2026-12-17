"""Lorefile from Python: a team's business knowledge in plain YAML files, for AI agents.

The same Rust code as the `lorefile` program, MCP and the page, called in your own process:

    >>> from lorefile import Space
    >>> space = Space.load("shop/")
    >>> card = {"payment_method_id": "PM-88213", "customer_id": "CUS-0107", "status": "active"}
    >>> c = space.check("refund_order", order="ORD-1007", rma="RET-501", payment_method=card, customer="CUS-0103")
    >>> c.verdict                     # Verdict.FAIL, a str: c.verdict == "fail"
    >>> c.requires_approval_from      # who must say yes first; '' when nobody

Lorefile never runs an action: your code does, after a check says it may. The `lorefile` command
comes with the same install (`lorefile serve`, `lorefile mcp`, `python -m lorefile`).

Every name here is experimental in 0.4.x; answer fields follow the Rust library's levels
(STABILITY.md, rule 11).
"""

from . import _answers
from ._answers import *  # noqa: F401,F403  the answer dataclasses: Check, Verdict, Report, …
from ._lorefile import (
    FEATURES,
    FORMAT,
    VERSION,
    ConflictError,
    Decider,
    InvalidError,
    IoError,
    LorefileError,
    NewerFormatError,
    NotFoundError,
    Proposal,
    RefusedError,
    Space,
)

__version__ = VERSION

__all__ = [
    "Space",
    "Proposal",
    "Decider",
    "LorefileError",
    "NotFoundError",
    "IoError",
    "NewerFormatError",
    "RefusedError",
    "InvalidError",
    "ConflictError",
    "VERSION",
    "FORMAT",
    "FEATURES",
    *_answers.__all__,
]
