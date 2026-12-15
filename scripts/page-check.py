#!/usr/bin/env python3
"""The page at size, timed in a real browser (readiness spec, Part 1 and work package 5).

Starts `lorefile serve` on one space, opens the page in Chrome (Playwright) at 1440 x 900 and
measures, from a cold server:

  * first open until the Overview is drawn (the budget: 2 s at 2,000 entities, 4 s at 5,000);
  * each screen: the time until it is drawn and how many elements it put in the page (a list
    screen may draw at most 2,000: a page of rows, not the whole list);
  * the first answer's size (`/api/summary`, at most 300 KB) and errors the page threw;
  * with `--layers`, one Layers view opened from its link (readiness WP 6): the time until the
    Overview is drawn from the server's tiles, the List and the Graph under the same choice, and
    whether each shows the same set as `/api/list` (the names MCP's `list` gives too).
  * with `--review`, a large waiting proposal (a bundle or an import, readiness WP 10): from
    clicking its Review button on Agents until its picture is drawn (the Picture tab it opens on,
    0.4.13), cold (the server checks it for the first time) and warm, then its Details tab's
    summary and one area opened to its first page of cards. The budget is 2 s, cold
    (`--review-budget`).

Run by hand, with any build; it changes nothing in the space:

    python3 scripts/page-check.py target/release/lorefile <space-folder> [--port 7810]
        [--label a2000] [--screens home,graph,list,...] [--overview-budget 2] [--shots DIR]
        [--layers "show=guardrails&grade=not_accepted" [--layers-area auto|Baggage]]
        [--review [--review-budget 2]]

A space with a large proposal waiting, for `--review`: `LOREFILE_REVIEW_COPY=<dir> cargo test
--release --test review_big -- --ignored` leaves one in <dir> (a folder of spaces: pass
`--path /s/airport/`).

A space to try it on: the scale tests write one (`LOREFILE_KEEP_SYNTH=1 cargo test --release
--test scale -- --ignored a2000::validate`), or any folder of YAML. Needs `pip install
playwright` and Google Chrome. Exits 1 when a budget is missed. Ports 7800-7849 are the ones
this repository's checks use.
"""
import argparse, json, subprocess, sys, time, urllib.request

SCREENS = ["home", "graph", "list", "sources", "entities", "links", "logic", "words", "rules", "actions", "people", "files", "diagnostics"]
LISTS = {"list", "entities", "links", "rules", "actions", "logic", "words", "sources", "files", "people", "diagnostics"}
# what shows when a screen has drawn its content (not just its frame)
READY = {
    "home": "#pl-svg .pl-item",
    # Graph opens on Everything (0.4.14): every entity a circle
    "graph": "#wg-svg .wg-n, #gr-rows .gr-rows-in",
    "list": "#pl-list table",
    # every Build page is a list and one item since 0.4.21: drawn when the item's tab panel is in
    "entities": "#view #tab-panel, #view .empty-st",
    "links": "#view #tab-panel, #view .empty-st",
    "rules": "#view #tab-panel, #view .empty-st",
    "actions": "#view #tab-panel, #view .empty-st",
    "logic": "#view #tab-panel, #view .empty-st",
    "words": "#view #tab-panel, #view .empty-st",
    "sources": "#view #tab-panel, #view .empty-st",
    "files": "#view .list .item",
    "people": "#view #tab-panel, #view .empty-st",
    "diagnostics": "#view .d, #view .empty-st",
}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("binary")
    ap.add_argument("space")
    ap.add_argument("--port", default="7810")
    ap.add_argument("--label", default="space")
    ap.add_argument("--screens", default=",".join(SCREENS))
    ap.add_argument("--overview-budget", type=float, default=2.0, help="seconds, first open until the Overview is drawn")
    ap.add_argument("--first-answer-kb", type=float, default=300.0)
    ap.add_argument("--list-nodes", type=int, default=2000)
    ap.add_argument("--shots", default="", help="a folder for a screenshot of each screen")
    ap.add_argument("--path", default="/", help="the page's path, e.g. /s/@ecommerce/ for a shipped example")
    ap.add_argument("--layers", default="", help="a Layers choice as the link carries it, e.g. show=guardrails&grade=not_accepted")
    ap.add_argument("--layers-area", default="auto", help="the area it narrows to: a name, or auto (the area with the most guardrails); none for no area")
    ap.add_argument("--review", action="store_true", help="time a large waiting proposal's review, from the click to the picture drawn, then its summary")
    ap.add_argument("--review-budget", type=float, default=2.0, help="seconds, from clicking Review until the picture is drawn (cold)")
    a = ap.parse_args()
    from playwright.sync_api import sync_playwright

    srv = subprocess.Popen([a.binary, "serve", "--dir", a.space, "--port", a.port, "--host", "127.0.0.1", "--no-auth"] + ([] if a.path.startswith("/s/@") else ["--no-examples"]), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    base = "http://127.0.0.1:" + a.port
    out = {"label": a.label}
    missed = []
    try:
        for _ in range(400):
            try:
                urllib.request.urlopen(base + "/healthz", timeout=1).read()
                break
            except Exception:
                time.sleep(0.05)
        with sync_playwright() as p:
            b = p.chromium.launch(channel="chrome")
            pg = b.new_page(viewport={"width": 1440, "height": 900})
            # a name, as a person using the page has typed one: no sheet asks for it
            pg.add_init_script("try { localStorage.setItem('lorefile-name', 'Checker') } catch (e) {}")
            errs = []
            pg.on("pageerror", lambda e: errs.append(str(e)[:300]))
            sizes = {}

            def seen(resp):
                u = resp.url
                if "/api/summary" in u and "summary.md" not in u:
                    try:
                        sizes["summary"] = len(resp.body())
                    except Exception:
                        pass
            pg.on("response", seen)
            # cold: nothing asked of the server yet
            t = time.time()
            pg.goto(base + a.path + "#home", wait_until="domcontentloaded")
            pg.wait_for_selector(READY["home"], timeout=600000)
            pg.evaluate("new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))")
            out["first_open_to_overview_s"] = round(time.time() - t, 2)
            out["first_answer_kb"] = round(sizes.get("summary", 0) / 1024, 1)
            # warm: the same page opened again
            t = time.time()
            pg.goto(base + a.path + "#home", wait_until="domcontentloaded")
            pg.wait_for_selector(READY["home"], timeout=600000)
            pg.evaluate("new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))")
            out["warm_open_to_overview_s"] = round(time.time() - t, 2)
            for s in a.screens.split(","):
                pg.evaluate("location.hash = 'usage'")
                pg.wait_for_timeout(300)
                pg.evaluate(f"window.__t0 = performance.now(); location.hash = '{s}'")
                try:
                    pg.wait_for_selector(READY.get(s, "#view .main"), timeout=120000)
                    ms = pg.evaluate("new Promise(r => requestAnimationFrame(() => requestAnimationFrame(() => r(performance.now() - window.__t0))))")
                    pg.wait_for_timeout(250)
                    info = pg.evaluate("() => ({ nodes: document.querySelectorAll('#view *').length, svg: document.querySelectorAll('#view svg *').length })")
                    out[s] = {"ms": round(ms), **info}
                    if s in LISTS and info["nodes"] > a.list_nodes:
                        missed.append(f"{s}: {info['nodes']} elements, over {a.list_nodes}")
                    if a.shots:
                        pg.screenshot(path=f"{a.shots}/{a.label}_{s}.png")
                except Exception as e:
                    out[s] = {"error": str(e)[:200]}
                    missed.append(f"{s}: did not draw ({str(e)[:80]})")
            if a.layers:
                out["layers"] = layers_check(pg, base, a, missed)
            if a.review:
                out["review"] = review_check(pg, base, a, missed)
            out["heap_mb"] = pg.evaluate("performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null")
            out["page_errors"] = errs[:5]
            b.close()
    finally:
        srv.terminate()
        srv.wait(5)
    if out.get("first_open_to_overview_s", 1e9) > a.overview_budget:
        missed.append(f"first open to Overview {out.get('first_open_to_overview_s')} s, over {a.overview_budget} s")
    if out.get("first_answer_kb", 0) > a.first_answer_kb:
        missed.append(f"first answer {out['first_answer_kb']} KB, over {a.first_answer_kb} KB")
    if out.get("page_errors"):
        missed.append("the page threw: " + "; ".join(out["page_errors"]))
    out["missed"] = missed
    print(json.dumps(out))
    sys.exit(1 if missed else 0)


def get(base, path):
    return json.loads(urllib.request.urlopen(base + path, timeout=600).read())


def review_check(pg, base, a, missed):
    """A large waiting proposal: from clicking Review on Agents until its picture is drawn; then its summary."""
    api = a.path.rstrip("/") + "/api"
    props = get(base, f"{api}/proposals")
    big = [p for p in props["proposals"] if p.get("slim") and p.get("status") == "pending"]
    if not big:
        missed.append("review: no large proposal is waiting in this space")
        return {"error": "no large proposal waiting"}
    pid = big[0]["id"]
    res = {"id": pid, "files": big[0].get("files_count")}
    drawn = "() => document.querySelector('#pc-cam .region, .seclist .sec')"
    for label in ("cold", "warm"):
        pg.evaluate("location.hash = 'agents'")
        pg.wait_for_selector(f"button[onclick*=\"{pid}\"]", timeout=120000)
        pg.wait_for_timeout(300)
        t = time.time()
        pg.click(f"button[onclick*=\"{pid}\"]")
        pg.wait_for_function(drawn, timeout=600000)
        pg.evaluate("new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))")
        res[f"{label}_s"] = round(time.time() - t, 2)
    res["nodes"] = pg.evaluate("document.querySelectorAll('#view *').length")
    res["picture_nodes"] = pg.evaluate("document.querySelectorAll('#pc-cam *').length")
    res["changes"] = pg.evaluate("RV && RV.total")
    if a.shots:
        pg.screenshot(path=f"{a.shots}/{a.label}_review_picture.png", full_page=True)
    # Details: the summary, as it was before the Picture
    t = time.time()
    pg.click("#pc-tab-details")
    pg.wait_for_function("() => document.querySelector('.bg-summary .bg-stats') && document.querySelector('.bg-summary .bg-sect')", timeout=120000)
    res["details_s"] = round(time.time() - t, 2)
    res["line"] = pg.evaluate("document.querySelector('.bg-line').innerText")
    if a.shots:
        pg.screenshot(path=f"{a.shots}/{a.label}_review.png", full_page=True)
    # the first area, opened: its first page of cards
    t = time.time()
    pg.click(".bg-summary .bg-sect .bg-row button[id^='bg-open-']")
    pg.wait_for_selector("#bg-cards .bg-ent", timeout=120000)
    pg.evaluate("new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))")
    res["area_open_s"] = round(time.time() - t, 2)
    res["area_cards"] = pg.evaluate("document.querySelectorAll('#bg-cards .rv-change').length")
    res["area_nodes"] = pg.evaluate("document.querySelectorAll('#view *').length")
    if a.shots:
        pg.screenshot(path=f"{a.shots}/{a.label}_review_area.png", full_page=True)
        pg.set_viewport_size({"width": 390, "height": 844})
        pg.wait_for_timeout(300)
        pg.screenshot(path=f"{a.shots}/{a.label}_review_phone.png", full_page=True)
        pg.set_viewport_size({"width": 1440, "height": 900})
    if res["cold_s"] > a.review_budget:
        missed.append(f"review: from the click to the picture {res['cold_s']} s, over {a.review_budget} s")
    if res["area_cards"] > 120:
        missed.append(f"review: an area's first page drew {res['area_cards']} cards, over a page")
    return res


def layers_check(pg, base, a, missed):
    """One Layers view opened from its link: timed, and the same set on the Overview, the List and the Graph."""
    import urllib.parse
    q = urllib.parse.parse_qs(a.layers)
    area = a.layers_area
    if area == "auto":
        rows = get(base, a.path.rstrip("/") + "/api/list?kind=area&limit=500")["rows"]
        area = max(rows, key=lambda r: r.get("guardrails", 0))["name"] if rows else ""
    narrow = {k: v[0] for k, v in q.items() if k not in ("show", "hide")}
    if area and area != "none":
        narrow["area"] = area
    nq = urllib.parse.urlencode(narrow)
    show = (q.get("show") or ["guardrails"])[0].split(",")
    kind = {"guardrails": "guardrail", "entities": "entity", "links": "link", "actions": "action", "metrics": "metric", "sources": "source"}.get(show[0], "guardrail")
    api = a.path.rstrip("/") + "/api"
    want = get(base, f"{api}/list?kind={kind}&count=1&{nq}")["total"]
    res = {"view": a.layers + (f"&area={area}" if narrow.get("area") else ""), "kind": kind, "expected": want}
    link = a.path + "#home?" + urllib.parse.urlencode({**{k: v[0] for k, v in q.items()}, **narrow}, safe=",/")
    pg.evaluate("location.hash = 'usage'")
    pg.wait_for_timeout(300)
    t = time.time()
    pg.goto(base + link, wait_until="domcontentloaded")
    pg.wait_for_function("() => typeof LY !== 'undefined' && LY.data && LY.data.tiles && document.querySelector('#pl-svg .pl-item') && !document.querySelector('#ly-line').hidden", timeout=600000)
    pg.evaluate("new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))")
    res["overview_s"] = round(time.time() - t, 2)
    res["overview_nodes"] = pg.evaluate("document.querySelectorAll('#view *').length")
    res["overview_count"] = pg.evaluate(f"LY.data.counts[{json.dumps(kind)}]")
    res["line"] = pg.evaluate("document.querySelector('#ly-line').innerText.replace(/\\n/g, ' ')")
    centre = pg.evaluate("Object.entries(LY.data.tiles).sort((x, y) => y[1][1] - x[1][1]).map(x => x[0])[0] || null")
    if a.shots:
        pg.screenshot(path=f"{a.shots}/{a.label}_layers_home.png")
    # the List
    pg.evaluate("window.__t0 = performance.now(); location.hash = 'list'")
    pg.wait_for_function("() => typeof LISTS !== 'undefined' && LISTS.plist && LISTS.plist.url.includes('show=') && document.querySelector('#pl-list table')", timeout=120000)
    res["list_ms"] = round(pg.evaluate("new Promise(r => requestAnimationFrame(() => r(performance.now() - window.__t0)))"))
    res["list_nodes"] = pg.evaluate("document.querySelectorAll('#view *').length")
    res["list_total"] = pg.evaluate("LISTS.plist.total")
    if a.shots:
        pg.screenshot(path=f"{a.shots}/{a.label}_layers_list.png")
    # the Graph, centred on the tile with the most
    if centre:
        about = get(base, f"{api}/list?kind={kind}&count=1&about={urllib.parse.quote(centre)}&{nq}")["total"]
        pg.evaluate(f"window.__t0 = performance.now(); location.hash = 'graph/' + encodeURIComponent({json.dumps(centre)})")
        pg.wait_for_function("(c) => typeof GR !== 'undefined' && GR.centre === c && LY.graph && document.querySelector('#gr-rows .gr-rows-in')", arg=centre, timeout=120000)
        res["graph_ms"] = round(pg.evaluate("new Promise(r => requestAnimationFrame(() => r(performance.now() - window.__t0)))"))
        res["graph_centre"], res["graph_expected"] = centre, about
        res["graph_count"] = pg.evaluate(f"(LY.graph.names[{json.dumps(kind)}] || []).length")
        if a.shots:
            pg.screenshot(path=f"{a.shots}/{a.label}_layers_graph.png")
        if res["graph_count"] != min(about, 500):
            missed.append(f"layers: the Graph around {centre} keeps {res['graph_count']}, /api/list about it gives {about}")
    for k in ("overview_count", "list_total"):
        if res[k] != want:
            missed.append(f"layers: {k} {res[k]}, /api/list gives {want}")
    if res["list_nodes"] > a.list_nodes:
        missed.append(f"layers: the List drew {res['list_nodes']} elements, over {a.list_nodes}")
    return res


if __name__ == "__main__":
    main()
