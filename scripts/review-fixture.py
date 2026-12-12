#!/usr/bin/env python3
"""Suggestions waiting for review, at three sizes, for the review screen's Picture tab (0.4.13, #139).

Copies the shipped example `examples/ecommerce` once per size into <out>/review-<n>/ and has an
agent (`lorefile mcp` over stdio, which queues and never writes) suggest exactly <n> changes there:

  * 13: two new areas, six entities and five links, one link reaching into the other new area and
    one to an entity already in the space. Sent as `propose_patch` ops, so the review shows it whole.
  * 200 and 1,000 (or any other size): new areas full of entities linked inside their area, some
    links across areas and to entities already there, two existing entities changed and one
    removed with its link (LegacyCoupon, which the fixture puts in its copy of the example first).
    Sent as one `propose_bundle`, so the review opens summary first, as any suggestion over about
    50 changes does.

The changes are generated from a fixed seed: the same sizes give the same suggestions every time.
Then serve the folder and open each review:

    python3 scripts/review-fixture.py target/debug/lorefile /tmp/review-spaces [--sizes 13,200,1000]
    lorefile serve --dir /tmp/review-spaces --allow-edit --no-auth --port 7830
    # http://127.0.0.1:7830/s/review-200/#review/<id>   (the ids are printed, and kept in ids.json)

It prints each suggestion's id and the number of changes its review counts; it exits 1 when a
count is not the one asked for. Needs the lorefile program; changes nothing outside <out>.
"""
import argparse, json, os, random, re, shutil, subprocess, sys, time, urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
EXAMPLE = os.path.join(HERE, "..", "examples", "ecommerce")

# words the generated names are made of: neutral, made up, no company in them
NOUNS = ["Supplier", "Contract", "Shipment", "Invoice", "Ledger", "Budget", "Forecast", "Survey", "Ticket", "Visit",
         "Route", "Depot", "Batch", "Lot", "Permit", "Audit", "Claim", "Quote", "Tender", "Asset", "Meter", "Reading",
         "Schedule", "Shift", "Crew", "Vehicle", "Tariff", "Rebate", "Coupon", "Bundle", "Listing", "Review", "Rating",
         "Campaign", "Segment", "Channel", "Placement", "Store", "Region", "Zone", "Bin", "Pallet", "Label", "Manifest"]
QUALIFIERS = ["Daily", "Monthly", "Draft", "Approved", "Pending", "Regional", "Local", "Partner", "Inbound", "Outbound",
              "Summary", "Line", "Item", "Version", "Status", "Note", "Event", "Record", "Plan", "Entry"]
AREAS = ["Suppliers", "Purchasing", "Field service", "Store operations", "Loyalty", "Finance", "Logistics planning",
         "Quality", "Marketplace", "Workforce", "Energy", "Facilities", "Risk", "Pricing", "Content", "Research"]
TYPES = ["string", "integer", "number", "boolean", "date", "datetime"]
# an old entity the fixture's copy of the example has, for the suggestion to remove
LEGACY = """entity: LegacyCoupon
description: A paper coupon from the old till system, kept until the last ones expire.
area: Marketing
properties:
  coupon_code: { type: string, key: true, description: "The printed code" }
  expires_on: { type: date, description: "The last day it is taken" }
relationships:
  replaced_by: { to: Promotion, cardinality: many-to-one, description: "The discount code that replaced it." }
"""
EXISTING = ["Customer", "Order", "Product", "Variant", "Warehouse", "Shipment", "Carrier", "Promotion"]


def mcp(binary, root, calls):
    """An agent over stdio: initialize, then the tool calls; each result's text."""
    lines = [json.dumps({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "Fixture agent", "version": "1"}}})]
    for i, (name, args) in enumerate(calls):
        lines.append(json.dumps({"jsonrpc": "2.0", "id": i + 1, "method": "tools/call", "params": {"name": name, "arguments": args}}))
    out = subprocess.run([binary, "mcp", "--dir", root, "--no-examples"], input="\n".join(lines) + "\n", capture_output=True, text=True, timeout=600)
    got = []
    for line in out.stdout.splitlines()[1:]:
        j = json.loads(line)
        got.append(((j.get("result") or {}).get("content") or [{}])[0].get("text", "") or json.dumps(j.get("error")))
    return got


def queued(text):
    try:
        j = json.loads(text)
    except ValueError:
        sys.exit("not queued: " + text[:2000])
    if not j.get("queued"):
        sys.exit("not queued: " + text[:2000])
    return j["queued"]


def small_ops():
    """13 changes: 2 areas, 6 entities, 5 links (one across the two areas, one to Variant)."""
    p = lambda key, *fields: {**{key: {"type": "string", "key": True}}, **{f: t for f, t in fields}}
    return [
        {"op": "add_area", "name": "Suppliers", "description": "The companies we buy from, who to call there, and what they are certified for."},
        {"op": "add_area", "name": "Purchasing", "description": "Purchase orders and their lines, from request to receipt."},
        {"op": "add_type", "name": "Supplier", "domain": "Suppliers", "description": "A company we buy goods from. Create one only once its tax id is confirmed.",
         "properties": p("supplier_id", ("name", "string"), ("country", "string"), ("tax_id", {"type": "string", "description": "Checked against the registry before the first order"}), ("status", "string"))},
        {"op": "add_type", "name": "SupplierContact", "domain": "Suppliers", "description": "A person we talk to at a supplier.",
         "properties": p("contact_id", ("supplier_id", "string"), ("name", "string"), ("role", "string"), ("email_domain", "string"))},
        {"op": "add_type", "name": "SupplierCertificate", "domain": "Suppliers", "description": "A certificate a supplier holds, such as a safety or quality standard. One row per certificate and supplier.",
         "properties": {"supplier_id": "string", "standard": "string", "valid_until": {"type": "date", "description": "The day the certificate lapses"}}},
        {"op": "add_type", "name": "PurchaseOrder", "domain": "Purchasing", "description": "An order we place with one supplier.",
         "properties": p("po_id", ("supplier_id", "string"), ("ordered_on", "date"), ("currency", "string"), ("total", {"type": "number", "description": "Order total in the order's currency"}), ("status", "string"))},
        {"op": "add_type", "name": "PurchaseOrderLine", "domain": "Purchasing", "description": "One variant and quantity on a purchase order.",
         "properties": p("line_id", ("po_id", "string"), ("variant_id", "string"), ("quantity", "integer"), ("unit_cost", "number"))},
        {"op": "add_type", "name": "SupplyContract", "domain": "Purchasing", "description": "The terms a supplier agreed to: prices, lead times and penalties.",
         "properties": p("contract_id", ("supplier_id", "string"), ("starts_on", "date"), ("ends_on", "date"), ("lead_time_days", "integer"))},
        {"op": "add_relationship", "type": "SupplierContact", "name": "works_for", "to": "Supplier", "cardinality": "many-to-one", "description": "The supplier this person works for."},
        {"op": "add_relationship", "type": "SupplierCertificate", "name": "held_by", "to": "Supplier", "cardinality": "many-to-one", "description": "The supplier holding the certificate."},
        {"op": "add_relationship", "type": "PurchaseOrder", "name": "placed_with", "to": "Supplier", "cardinality": "many-to-one", "description": "The supplier the order goes to."},
        {"op": "add_relationship", "type": "PurchaseOrderLine", "name": "part_of", "to": "PurchaseOrder", "cardinality": "many-to-one", "description": "The order this line is on."},
        {"op": "add_relationship", "type": "PurchaseOrderLine", "name": "orders", "to": "Variant", "cardinality": "many-to-one", "description": "The sellable variant being bought."},
    ]


def snake(name):
    return re.sub(r"(?<!^)(?=[A-Z])", "_", name).lower()


def big_files(space, n, seed):
    """A bundle of exactly n changes: areas + entities + links + 2 changed + 1 removed (+ its link)."""
    open(os.path.join(space, "types", "legacy_coupon.yaml"), "w").write(LEGACY)
    rnd = random.Random(seed)
    fixed = 2 + 2  # two existing entities changed; LegacyCoupon removed, with its link `replaced_by`
    a = max(2, min(len(AREAS), round(n / 100)))
    rest = n - fixed - a
    e = max(a, round(rest / 3))
    links = rest - e
    names, used = [], set()
    while len(names) < e:
        nm = rnd.choice(NOUNS) + rnd.choice(QUALIFIERS)
        if nm in used or nm in EXISTING:
            nm = nm + str(len(names))
        used.add(nm)
        names.append(nm)
    areas = AREAS[:a]
    by_area = {x: [] for x in areas}
    for i, nm in enumerate(names):
        by_area[areas[i % a]].append(nm)
    # links: inside the area mostly, some across new areas, some to what is already there
    rel = {nm: [] for nm in names}
    seen = set()
    k = 0
    while k < links:
        area = areas[k % a]
        mine = by_area[area]
        f = mine[rnd.randrange(len(mine))]
        roll = rnd.random()
        if roll < 0.12:
            other = [x for x in names if x not in mine]
            t = rnd.choice(other) if other else rnd.choice(mine)
        elif roll < 0.18:
            t = rnd.choice(EXISTING)
        else:
            t = rnd.choice(mine)
        if t == f:
            continue
        verb = rnd.choice(["belongs_to", "made_for", "covers", "reported_in", "uses", "follows", "checked_by", "part_of", "sent_to", "kept_at"])
        if (f, verb) in seen:
            verb = verb + "_" + snake(t)
            if (f, verb) in seen:
                continue
        seen.add((f, verb))
        rel[f].append((verb, t))
        k += 1
    files = []
    manifest = open(os.path.join(space, "ontology.yaml")).read()
    block = "".join(f"  - name: {x}\n    description: Generated area {i + 1} of {a}, for the review fixture.\n" for i, x in enumerate(areas))
    manifest = re.sub(r"(\nareas:\n)", lambda m: m.group(1) + block, manifest, count=1)
    files.append(("ontology.yaml", manifest))
    for area in areas:
        out = ["entities:\n"]
        for nm in by_area[area]:
            nf = rnd.randint(3, 11)
            key = snake(nm) + "_id"
            out.append(f"  - entity: {nm}\n    description: A generated {re.sub(r'(?<!^)(?=[A-Z])', ' ', nm).lower()} for the review fixture.\n    area: {area}\n    properties:\n")
            out.append(f"      {key}: {{ type: string, key: true, description: \"The {snake(nm).replace('_', ' ')}'s id\" }}\n")
            for j in range(nf):
                t = rnd.choice(TYPES)
                desc = "" if rnd.random() < 0.3 else f", description: \"Generated column {j + 1}\""
                out.append(f"      field_{j + 1}: {{ type: {t}{desc} }}\n")
            if rel[nm]:
                out.append("    relationships:\n")
                for verb, t in rel[nm]:
                    out.append(f"      {verb}: {{ to: {t}, cardinality: many-to-one, description: \"Each {nm} {verb.replace('_', ' ')} one {t}.\" }}\n")
        files.append((f"types/{snake(area.replace(' ', ''))}.yaml", "".join(out)))
    # two existing entities changed, LegacyCoupon removed
    cust = open(os.path.join(space, "types", "customer.yaml")).read()
    files.append(("types/customer.yaml", cust.replace("description:", "description: (Reviewed in the fixture.)", 1) if "description: >" not in cust else cust.replace("description: >\n", "description: >\n  Reviewed in the fixture.\n", 1)))
    prom = open(os.path.join(space, "types", "promotion.yaml")).read()
    files.append(("types/promotion.yaml", prom.replace("description: >\n", "description: >\n  Reviewed in the fixture.\n", 1) if "description: >" in prom else prom.replace("description:", "description: (Reviewed in the fixture.)", 1)))
    files.append(("types/legacy_coupon.yaml", "entities: []\n"))
    return [{"path": p, "content": c} for p, c in files]


def counted(binary, out, ids, port):
    """How many changes each review counts, read from the page's own answer (a short `lorefile serve`)."""
    srv = subprocess.Popen([binary, "serve", "--dir", out, "--no-auth", "--host", "127.0.0.1", "--port", str(port)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        got = {}
        for name, pid in ids.items():
            url = f"http://127.0.0.1:{port}/s/{name}/api/proposals/{pid}/review"
            for _ in range(600):
                try:
                    j = json.load(urllib.request.urlopen(url, timeout=120))
                    break
                except OSError:
                    time.sleep(0.1)
            else:
                sys.exit(f"lorefile serve did not answer on port {port}")
            got[name] = j.get("total") if j.get("large") else len(j.get("changes") or [])
        return got
    finally:
        srv.kill()
        srv.wait()


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("binary")
    ap.add_argument("out")
    ap.add_argument("--sizes", default="13,200,1000")
    ap.add_argument("--port", default="7831", help="for the short serve that counts the changes")
    a = ap.parse_args()
    binary = os.path.abspath(a.binary)
    os.makedirs(a.out, exist_ok=True)
    ids = {}
    for n in [int(x) for x in a.sizes.split(",") if x.strip()]:
        name = f"review-{n}"
        space = os.path.join(a.out, name)
        shutil.rmtree(space, ignore_errors=True)
        shutil.copytree(EXAMPLE, space, ignore=shutil.ignore_patterns(".lorefile", ".git"))
        if n == 13:
            r = mcp(binary, space, [("propose_patch", {"ops": small_ops(), "reason": "Add suppliers and purchasing, so agents can answer who we buy from and what is on order."})])
        else:
            r = mcp(binary, space, [("propose_bundle", {"files": big_files(space, n, seed=n), "reason": f"A generated draft of {n} changes for the review fixture."})])
        pid = queued(r[0])
        ids[name] = pid
        print(f"{name}: {pid}")
    with open(os.path.join(a.out, "ids.json"), "w") as f:
        json.dump(ids, f, indent=2)
    bad = False
    for name, n in counted(binary, a.out, ids, int(a.port)).items():
        want = int(name.split("-")[1])
        print(f"{name}: the review counts {n} changes" + ("" if n == want else f", not {want}"))
        bad = bad or n != want
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
