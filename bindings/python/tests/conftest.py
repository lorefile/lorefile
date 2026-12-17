"""Shared helpers for the Python package's tests. They read the repository's own examples and pinned
verdicts (tests/fixtures/verdicts/), the same list tests/library_pins.rs reads."""

import pathlib
import shutil
import socket
import sys

import pytest

REPO = pathlib.Path(__file__).resolve().parents[3]
SHOP = REPO / "examples" / "ecommerce"
# the card ORD-1007 was paid with, as an app fetched it from the payments warehouse (the pins' row)
CARD = {"payment_method_id": "PM-88213", "customer_id": "CUS-0107", "kind": "card", "brand": "visa", "last4": "4242", "expires": "2028-09", "status": "active"}
# the pins' clock: `today()` in a rule reads it
NOW = "2026-12-02T12:00:00Z"


@pytest.fixture
def clock(monkeypatch):
    monkeypatch.setenv("LOREFILE_NOW", NOW)


@pytest.fixture
def shop(tmp_path):
    """A copy of examples/ecommerce that a test may write to."""
    dst = tmp_path / "shop"
    shutil.copytree(SHOP, dst, ignore=shutil.ignore_patterns(".lorefile", ".git"))
    return dst


def write(folder: pathlib.Path, files: dict) -> pathlib.Path:
    for rel, text in files.items():
        p = folder / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)
    return folder


def program(*args: str) -> list:
    """The `lorefile` program this package carries, as `python -m lorefile`."""
    return [sys.executable, "-m", "lorefile", *args]


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]
