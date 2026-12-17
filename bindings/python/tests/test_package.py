"""The package as a whole: one version everywhere, the generated answers current, the licence files the
repository's own, and the type stub saying what the package has."""

import ast
import dataclasses
import json
import re
import subprocess
import sys

import lorefile
from conftest import REPO

HERE = REPO / "bindings" / "python"
PACKAGE = HERE / "python" / "lorefile"


def toml_version(path):
    """The first `version = "…"` of a TOML file: its package's (Cargo.toml, pyproject.toml)."""
    return re.search(r'(?m)^version = "([^"]+)"', path.read_text()).group(1)


def locked_version(lock, name):
    return re.search(r'\[\[package\]\]\nname = "%s"\nversion = "([^"]+)"' % re.escape(name), lock.read_text()).group(1)


def test_one_version_everywhere():
    crate = toml_version(REPO / "Cargo.toml")
    assert lorefile.VERSION == lorefile.__version__ == crate
    assert toml_version(HERE / "pyproject.toml") == crate, "pyproject.toml's version is the crate's (RELEASING.md)"
    assert toml_version(HERE / "Cargo.toml") == crate, "bindings/python/Cargo.toml's version is the crate's"
    assert json.loads((REPO / "npm" / "package.json").read_text())["version"] == crate
    for lock in (REPO / "Cargo.lock", HERE / "Cargo.lock"):
        assert locked_version(lock, "lorefile") == crate, f"{lock}: run cargo update -p lorefile there"


def locked(lock):
    """Every package of a Cargo.lock: name → its versions."""
    out = {}
    for name, version in re.findall(r'\[\[package\]\]\nname = "([^"]+)"\nversion = "([^"]+)"', lock.read_text()):
        out.setdefault(name, set()).add(version)
    return out


def test_the_wheel_compiles_the_versions_the_program_does():
    # bindings/python/Cargo.lock is its own: a fix to a dependency in the crate's lock (DuckDB,
    # OpenSSL) reaches the wheel only if this one moves too (`cargo update -p <crate>
    # --manifest-path bindings/python/Cargo.toml`)
    # (every version the wheel compiles of a crate the program also uses is one the program's lock has;
    # a second version only the crate's dev-dependencies bring in may stay out of the wheel's)
    crate, wheel = locked(REPO / "Cargo.lock"), locked(HERE / "Cargo.lock")
    differ = {n: (sorted(crate[n]), sorted(wheel[n])) for n in crate.keys() & wheel.keys() if not wheel[n] <= crate[n] and n != "lorefile"}
    assert not differ, f"bindings/python/Cargo.lock compiles other versions than Cargo.lock: {differ}"


def test_the_generated_answers_are_current():
    out = subprocess.run([sys.executable, str(REPO / "scripts" / "gen-answers.py"), "--check"], capture_output=True, text=True)
    assert out.returncode == 0, out.stderr + out.stdout


def test_the_licence_files_are_the_repositorys_own():
    for name in ("LICENSE", "NOTICE"):
        assert (HERE / name).read_bytes() == (REPO / name).read_bytes(), f"bindings/python/{name} differs: copy the repository's"


def stub():
    return ast.parse((PACKAGE / "__init__.pyi").read_text())


def test_the_stub_names_everything_the_package_has():
    tree = stub()
    named = set()
    for node in tree.body:
        if isinstance(node, ast.ClassDef):
            named.add(node.name)
        elif isinstance(node, ast.ImportFrom):
            named |= {a.asname or a.name for a in node.names}
        elif isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name):
            named.add(node.target.id)
    missing = set(lorefile.__all__) - named
    assert not missing, f"__init__.pyi lacks {sorted(missing)}"


def test_the_stubs_classes_have_the_methods_the_package_has():
    classes = {n.name: n for n in stub().body if isinstance(n, ast.ClassDef)}
    for name in ("Space", "Decider"):
        declared = {n.name for n in classes[name].body if isinstance(n, ast.FunctionDef)}
        public = {a for a in dir(getattr(lorefile, name)) if not a.startswith("_")}
        assert declared == public, f"{name}: the stub says {sorted(declared ^ public)} wrongly"
    # a Proposal shows Waiting's fields: the stub lists the same ones
    fields = {n.target.id for n in classes["Proposal"].body if isinstance(n, ast.AnnAssign)}
    assert fields == {f.name for f in dataclasses.fields(lorefile.Waiting)}


def test_the_errors_are_one_family():
    for name in ("NotFoundError", "IoError", "NewerFormatError", "RefusedError", "InvalidError", "ConflictError"):
        cls = getattr(lorefile, name)
        assert issubclass(cls, lorefile.LorefileError) and cls.__module__ == "lorefile", name
    assert issubclass(lorefile.LorefileError, Exception)
