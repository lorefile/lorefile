#!/usr/bin/env python3
"""Write the answer types of the Python and Node packages from stability/api.txt (#65 and #64,
section 4 of the Python and Node libraries' plan), so a field added in Rust reaches both in the same
pull request, and nobody copies the answer types by hand:

- bindings/python/python/lorefile/_answers.py: one frozen dataclass for each answer type the Rust
  library serializes, with `from_dict()` and `to_dict()`, and a `str` enum for each of its unit enums
  (`Verdict.FAIL == "fail"`);
- npm/answers.d.ts: one TypeScript interface for each, its fields as the answer's JSON has them (a
  field serde may leave out is optional), and a union of strings for each unit enum
  (`type Verdict = "fail" | "pass" | …`).

    python3 scripts/gen-answers.py           # write the files
    python3 scripts/gen-answers.py --check   # fail when a file is not what api.txt makes

Run it after `LOREFILE_BLESS=1 cargo test surface` rewrote stability/api.txt. CI runs `--check`, and
bindings/python/tests/test_package.py and npm/test/package.test.js do too.

A field is named as in the answer's JSON (a `serde(rename)` is followed), and `to_dict()` leaves out
what serde leaves out (`skip_serializing_if`), so `to_dict()` equals the Rust answer's JSON as a value.
A serde attribute it doesn't model (`rename_all`, `flatten`, `serialize_with`, …) stops it.
Fields that carry rows or free JSON (`serde_json::Value`: `record`, `detail`, `value`) stay plain
dicts. A type this script can't map stops it, so a new kind of field is mapped on purpose.
"""
import json
import keyword
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
API = ROOT / "stability" / "api.txt"
OUT = ROOT / "bindings" / "python" / "python" / "lorefile" / "_answers.py"
OUT_TS = ROOT / "npm" / "answers.d.ts"

# Methods a Rust answer type has, in Python: the generated class inherits them. Keep them to what the
# Rust type's own public methods do (stability/api.txt lists those as `fn Type::name`).
EXTRAS = {
    "Report": '''
    @property
    def ok(self) -> bool:
        """No diagnostic is an error (Rust `Report::ok`)."""
        return not any(d.level == Level.ERROR for d in self.diagnostics)

    def errors(self) -> List[Diagnostic]:
        """The diagnostics that are errors (Rust `Report::errors`)."""
        return [d for d in self.diagnostics if d.level == Level.ERROR]

    def warnings(self) -> List[Diagnostic]:
        """The diagnostics that are warnings (Rust `Report::warnings`)."""
        return [d for d in self.diagnostics if d.level == Level.WARNING]
''',
}

# What serde leaves out of the JSON, by the `skip_serializing_if` function named in api.txt.
SKIPS = {
    "Option::is_none": "is None",
    "Vec::is_empty": "== []",
    "String::is_empty": '== ""',
    "std::ops::Not::not": "is False",
}
# The value a left-out field has, by the same function.
SKIP_DEFAULTS = {
    "Option::is_none": "None",
    "Vec::is_empty": "field(default_factory=list)",
    "String::is_empty": '""',
    "std::ops::Not::not": "False",
}
PLAIN = {
    "String": "str",
    "bool": "bool",
    "usize": "int",
    "u64": "int",
    "u32": "int",
    "u16": "int",
    "i64": "int",
    "f64": "float",
    "std::path::PathBuf": "str",
    "serde_json::Value": "Any",
    # serialized by hand, as team.json keeps it: {"every": {"role": …}} or {"spaces": {id: {"role": …}}}
    "Access": "Any",
}


# The serde attributes a field may carry for this script to say its JSON truly; any other stops it.
FIELD_ATTRS = re.compile(r'^serde\((?:rename = "[^"]+"|skip_serializing_if = "[^"]+"|skip)(?:, (?:rename = "[^"]+"|skip_serializing_if = "[^"]+"))*\)$')


class Field:
    def __init__(self, rust, ty, attrs, experimental):
        if attrs and not FIELD_ATTRS.match(attrs):
            sys.exit(f"gen-answers: {rust}: {attrs} is a serde attribute this script doesn't model (it knows rename, skip and skip_serializing_if): teach it, so to_dict() stays the Rust JSON")
        self.rust = rust
        self.ty = ty
        rename = re.search(r'rename = "([^"]+)"', attrs)
        self.json = rename.group(1) if rename else rust
        self.py = self.json + "_" if keyword.iskeyword(self.json) else self.json
        skip = re.search(r'skip_serializing_if = "([^"]+)"', attrs)
        self.skip = skip.group(1) if skip else None
        if self.skip and self.skip not in SKIPS:
            sys.exit(f"gen-answers: {rust}: skip_serializing_if = {self.skip!r} is not one this script knows")
        self.experimental = experimental


def parse(text):
    """The serialized structs and unit enums of api.txt: {name: (kind, attrs, experimental, items)}."""
    types = {}
    for line in text.splitlines():
        if not line or line.startswith("#"):
            continue
        experimental = line.endswith("[experimental]")
        body = line.replace("   [experimental]", "").replace("   [serialized, not public]", "")
        m = re.match(r"^(struct|enum) ([A-Za-z0-9_]+) (.*)$", body)
        if m and "." not in m.group(2) and "::" not in body.split(" ")[1]:
            kind, name, rest = m.groups()
            types[name] = {"kind": kind, "head": rest, "experimental": experimental, "items": [], "public_note": "[serialized, not public]" in line}
            continue
        # a field's type may hold `;` inside brackets (`Option<[String; 2]>`)
        m = re.match(r"^struct ([A-Za-z0-9_]+)\.([a-z_0-9]+): ((?:\[[^\]]*\]|[^;\[])+?)(?:; (serde\(.*\)))?$", body)
        if m:
            owner, field, ty, attrs = m.groups()
            if attrs and re.search(r"serde\((?:[^)]*, )?skip\)|serde\(skip\)", attrs):
                continue  # never in the JSON
            types[owner]["items"].append(Field(field, ty.strip(), attrs or "", experimental))
            continue
        if re.match(r"^struct [A-Za-z0-9_]+\.", body):
            sys.exit(f"gen-answers: a field line this script can't read: {line!r}: teach it, so no field is left out of the answers")
        m = re.match(r"^enum ([A-Za-z0-9_]+)::([A-Za-z0-9_]+)(.*)$", body)
        if m:
            owner, variant, rest = m.groups()
            types[owner]["items"].append((variant, rest.strip()))
    return types


def wanted(types):
    """The answer types: serialized structs, and the enums they name."""
    structs = {n: t for n, t in types.items() if t["kind"] == "struct" and "Serialize" in t["head"]}
    for n, t in structs.items():
        if "serde(" in t["head"]:
            sys.exit(f"gen-answers: struct {n} carries {t['head']}: a serde attribute on a struct (rename_all, …) is one this script doesn't model")
    enums = {}
    for n, t in types.items():
        if t["kind"] != "enum" or "Serialize" not in t["head"]:
            continue
        if 'serde(into = "String")' in t["head"]:
            continue  # serialized as a str (ToolSet)
        if "tag =" in t["head"]:
            continue  # an enum with fields (Event): not an answer this package returns
        if not re.search(r'rename_all = "lowercase"', t["head"]) or any(rest for _, rest in t["items"]):
            sys.exit(f"gen-answers: enum {n} is not a lowercase unit enum, which this script maps to a str enum")
        enums[n] = t
    return structs, enums


def annotation(ty, structs, enums, strs):
    ty = ty.strip()
    if ty in PLAIN:
        return PLAIN[ty]
    if ty in strs:
        return "str"
    if ty in structs or ty in enums:
        return ty
    m = re.match(r"^Option<(.*)>$", ty)
    if m:
        return f"Optional[{annotation(m.group(1), structs, enums, strs)}]"
    m = re.match(r"^Vec<(.*)>$", ty)
    if m:
        return f"List[{annotation(m.group(1), structs, enums, strs)}]"
    m = re.match(r"^\[(.*); (\d+)\]$", ty)
    if m:
        return f"List[{annotation(m.group(1), structs, enums, strs)}]"
    m = re.match(r"^std::collections::BTreeMap<String, (.*)>$", ty)
    if m:
        return f"Dict[str, {annotation(m.group(1), structs, enums, strs)}]"
    sys.exit(f"gen-answers: no Python type for the Rust type {ty!r}: add it to this script")


def convert(ty, expr, structs, enums, strs, out):
    """An expression turning `expr` (JSON in, when `out` is False; the field's value, when True)."""
    ty = ty.strip()
    if ty in PLAIN or ty in strs:
        return expr
    if ty in structs:
        return f"{expr}.to_dict()" if out else f"{ty}.from_dict({expr})"
    if ty in enums:
        return f"{expr}.value" if out else f"{ty}({expr})"
    m = re.match(r"^Option<(.*)>$", ty)
    if m:
        inner = convert(m.group(1), expr, structs, enums, strs, out)
        return expr if inner == expr else f"(None if {expr} is None else {inner})"
    m = re.match(r"^(?:Vec<(.*)>|\[(.*); \d+\])$", ty)
    if m:
        item = m.group(1) or m.group(2)
        inner = convert(item, "x", structs, enums, strs, out)
        return f"list({expr})" if inner == "x" else f"[{inner} for x in {expr}]"
    m = re.match(r"^std::collections::BTreeMap<String, (.*)>$", ty)
    if m:
        inner = convert(m.group(1), "v", structs, enums, strs, out)
        return f"dict({expr})" if inner == "v" else f"{{k: {inner} for k, v in {expr}.items()}}"
    sys.exit(f"gen-answers: no conversion for the Rust type {ty!r}")


def generate(text):
    types = parse(text)
    structs, enums = wanted(types)
    strs = {n for n, t in types.items() if t["kind"] == "enum" and 'serde(into = "String")' in t["head"]}
    lines = [
        "# GENERATED by scripts/gen-answers.py from stability/api.txt: do not edit. After a change to the",
        "# Rust answers (`LOREFILE_BLESS=1 cargo test surface`), run `python3 scripts/gen-answers.py`.",
        '"""The answers Lorefile gives, as frozen dataclasses (one for each answer type of the Rust library).',
        "",
        "Each field is named as the Rust answer serializes it (for a check, MCP `validate`'s and `--json`'s",
        "names). `to_dict()` gives the Rust answer's JSON as a value (its keys in alphabetical order), and",
        "`from_dict()` reads it. Rows and free JSON (`record`, `detail`, `value`) stay plain dicts. A type or",
        "field marked [experimental] may change in any 0.4.x release, as in Rust (STABILITY.md, rule 11);",
        "every name of this package is experimental in 0.4.x.",
        '"""',
        "",
        "from __future__ import annotations",
        "",
        "import enum",
        "from dataclasses import dataclass, field",
        "from typing import Any, Dict, List, Optional",
        "",
        "__all__ = [" + ", ".join(f'"{n}"' for n in sorted(list(structs) + list(enums))) + "]",
        "",
    ]
    for name in sorted(enums):
        t = enums[name]
        tag = " [experimental]" if t["experimental"] else ""
        lines += [
            "",
            f"class {name}(str, enum.Enum):",
            f'    """Rust `lorefile::{name}`{tag}, as its JSON says it. A str: `{name}.{t["items"][0][0].upper()} == "{t["items"][0][0].lower()}"`."""',
            "",
        ]
        for variant, _ in t["items"]:
            lines.append(f'    {variant.upper()} = "{variant.lower()}"')
        lines += ["", "    def __str__(self) -> str:", "        return self.value", ""]
    for name in sorted(structs):
        t = structs[name]
        tag = " [experimental]" if t["experimental"] else ""
        fields = t["items"]
        lines += [
            "",
            "@dataclass(frozen=True, kw_only=True)",
            f"class {name}:",
            f'    """Rust `lorefile::{name}`{tag}: https://docs.rs/lorefile/latest/lorefile/struct.{name}.html"""',
            "",
        ]
        for f in fields:
            ann = annotation(f.ty, structs, enums, strs)
            note = "  # [experimental]" if f.experimental and not t["experimental"] else ""
            default = f" = {SKIP_DEFAULTS[f.skip]}" if f.skip else ""
            lines.append(f"    {f.py}: {ann}{default}{note}")
        if not fields:
            lines.append("    pass")
        extra = EXTRAS.get(name)
        if extra:
            lines.append(extra.rstrip("\n"))
        lines += ["", "    @classmethod", f"    def from_dict(cls, d: Dict[str, Any]) -> {name}:", '        """The answer from its JSON."""', "        return cls("]
        for f in fields:
            value = f'd["{f.json}"]' if not f.skip else f'd.get("{f.json}", {default_value(f)})'
            if f.skip:
                lines.append(f"            {f.py}={convert_get(f, structs, enums, strs)},")
            else:
                lines.append(f"            {f.py}={convert(f.ty, value, structs, enums, strs, False)},")
        lines += ["        )", "", "    def to_dict(self) -> Dict[str, Any]:", '        """The answer\'s JSON, as the Rust library serializes it."""', "        out: Dict[str, Any] = {}"]
        for f in fields:
            value = convert(f.ty, f"self.{f.py}", structs, enums, strs, True)
            if f.skip:
                lines += [f"        if not (self.{f.py} {SKIPS[f.skip]}):", f'            out["{f.json}"] = {value}']
            else:
                lines.append(f'        out["{f.json}"] = {value}')
        lines += ["        return out", ""]
    return "\n".join(lines).rstrip("\n") + "\n"


def default_value(f):
    return {"Option::is_none": "None", "Vec::is_empty": "[]", "String::is_empty": '""', "std::ops::Not::not": "False"}[f.skip]


def convert_get(f, structs, enums, strs):
    """`from_dict` for a field serde may leave out: its default when it is not there."""
    got = f'd.get("{f.json}")'
    inner = convert(f.ty, got, structs, enums, strs, False)
    if f.skip == "Option::is_none":
        return inner
    if inner == got:
        return f'd.get("{f.json}", {default_value(f)})'
    return f'({inner} if "{f.json}" in d else {default_value(f)})'


# The TypeScript of a Rust type, as its JSON has it.
TS_PLAIN = {
    "String": "string",
    "bool": "boolean",
    "usize": "number",
    "u64": "number",
    "u32": "number",
    "u16": "number",
    "i64": "number",
    "f64": "number",
    "std::path::PathBuf": "string",
    "serde_json::Value": "Json",
    "Access": "Json",  # as PLAIN says
}

# Members a Rust answer type has in Node besides its fields: npm/index.js gives the object them, on
# its prototype, so JSON.stringify leaves them out. Keep them to what the Rust type's own public
# methods do, as EXTRAS does for Python.
TS_EXTRAS = {
    "Report": [
        "/** No diagnostic is an error (Rust `Report::ok`). */",
        "readonly ok: boolean;",
        "/** The diagnostics that are errors (Rust `Report::errors`). */",
        "errors(): Diagnostic[];",
        "/** The diagnostics that are warnings (Rust `Report::warnings`). */",
        "warnings(): Diagnostic[];",
    ],
}


def ts_type(ty, structs, enums, strs):
    ty = ty.strip()
    if ty in TS_PLAIN:
        return TS_PLAIN[ty]
    if ty in strs:
        return "string"
    if ty in structs or ty in enums:
        return ty
    m = re.match(r"^Option<(.*)>$", ty)
    if m:
        return f"{ts_type(m.group(1), structs, enums, strs)} | null"
    m = re.match(r"^(?:Vec<(.*)>|\[(.*); \d+\])$", ty)
    if m:
        inner = ts_type(m.group(1) or m.group(2), structs, enums, strs)
        return f"({inner})[]" if "|" in inner else f"{inner}[]"
    m = re.match(r"^std::collections::BTreeMap<String, (.*)>$", ty)
    if m:
        return f"Record<string, {ts_type(m.group(1), structs, enums, strs)}>"
    sys.exit(f"gen-answers: no TypeScript type for the Rust type {ty!r}: add it to this script")


def ts_field(f, structs, enums, strs):
    """A field's line: one serde may leave out is optional, and then never null."""
    name = f.json if re.match(r"^[A-Za-z_$][A-Za-z0-9_$]*$", f.json) else json_string(f.json)
    if f.skip == "Option::is_none":
        inner = re.match(r"^Option<(.*)>$", f.ty.strip()).group(1)
        return f"{name}?: {ts_type(inner, structs, enums, strs)};"
    if f.skip:
        return f"{name}?: {ts_type(f.ty, structs, enums, strs)};"
    return f"{name}: {ts_type(f.ty, structs, enums, strs)};"


def json_string(s):
    return json.dumps(s)


def generate_ts(text):
    types = parse(text)
    structs, enums = wanted(types)
    strs = {n for n, t in types.items() if t["kind"] == "enum" and 'serde(into = "String")' in t["head"]}
    lines = [
        "// GENERATED by scripts/gen-answers.py from stability/api.txt: do not edit. After a change to the",
        "// Rust answers (`LOREFILE_BLESS=1 cargo test surface`), run `python3 scripts/gen-answers.py`.",
        "//",
        "// The answers Lorefile gives in Node: one interface for each answer type of the Rust library. Each",
        "// field is named as the Rust answer serializes it (for a check, MCP `validate`'s and `--json`'s",
        "// names), so an answer is that JSON as a plain object, and JSON.stringify(answer) gives it back. A",
        "// field the answer leaves out when it is empty is optional here. Rows and free JSON (`record`,",
        "// `detail`, `value`) are `Json`. A type or field marked [experimental] may change in any 0.4.x",
        "// release, as in Rust (STABILITY.md, rule 11); every name of this package is experimental in 0.4.x.",
        "",
        "/** Any JSON value: rows and free JSON in an answer. */",
        "export type Json = null | boolean | number | string | Json[] | { [key: string]: Json };",
    ]
    for name in sorted(enums):
        t = enums[name]
        tag = " [experimental]" if t["experimental"] else ""
        lines += [
            "",
            f"/** Rust `lorefile::{name}`{tag}, as its JSON says it. */",
            f"export type {name} = " + " | ".join(f'"{v.lower()}"' for v, _ in t["items"]) + ";",
        ]
    for name in sorted(structs):
        t = structs[name]
        tag = " [experimental]" if t["experimental"] else ""
        lines += ["", f"/** Rust `lorefile::{name}`{tag}: https://docs.rs/lorefile/latest/lorefile/struct.{name}.html */", f"export interface {name} {{"]
        for f in t["items"]:
            if f.experimental and not t["experimental"]:
                lines.append("  /** [experimental] */")
            lines.append("  " + ts_field(f, structs, enums, strs))
        for extra in TS_EXTRAS.get(name, []):
            lines.append("  " + extra)
        lines.append("}")
    return "\n".join(lines) + "\n"


def main():
    api = API.read_text()
    made = {OUT: generate(api), OUT_TS: generate_ts(api)}
    if "--check" in sys.argv[1:]:
        stale = [out for out, text in made.items() if (out.read_text(encoding="utf-8") if out.exists() else "") != text]
        if stale:
            sys.exit(" and ".join(str(out.relative_to(ROOT)) for out in stale) + " not what stability/api.txt makes: run `python3 scripts/gen-answers.py` and commit it")
        for out in made:
            print(f"{out.relative_to(ROOT)} is current")
        return
    for out, text in made.items():
        out.write_text(text, encoding="utf-8")
        print(f"wrote {out.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
