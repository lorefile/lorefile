#!/usr/bin/env python3
"""The page at size, timed in a real browser (readiness spec, Part 1 and work package 5).

Starts `lorefile serve` on one space, opens the page in Chrome (Playwright) at 1440 x 900 and
measures, from a cold server:

  * first open until the Overview is drawn (the budget: 2 s at 2,000 entities, 4 s at 5,000);
  * each screen: the time until it is drawn and how many elements it put in the page (a list
    screen may draw at most 2,000: a page of rows, not the whole list);
  * the first answer's size (`/api/summary`, at most 300 KB) and errors the page threw.

Run by hand, with any build; it changes nothing in the space:

    python3 scripts/page-check.py target/release/lorefile <space-folder> [--port 7810]
        [--label a2000] [--screens home,graph,list,...] [--overview-budget 2] [--shots DIR]

A space to try it on: the scale tests write one (`LOREFILE_KEEP_SYNTH=1 cargo test --release
--test scale -- --ignored a2000::validate`), or any folder of YAML. Needs `pip install
playwright` and Google Chrome. Exits 1 when a budget is missed. Ports 7800-7849 are the ones
this repository's checks use.
"""
import argparse, json, subprocess, sys, time, urllib.request

SCREENS = ["home", "graph", "list", "entities", "links", "rules", "actions", "logic", "sources", "files", "people", "diagnostics"]
LISTS = {"list", "entities", "links", "rules", "actions", "logic", "sources", "files", "people", "diagnostics"}
# what shows when a screen has drawn its content (not just its frame)
READY = {
    "home": "#pl-svg .pl-item",
    "graph": "#gr-rows .gr-rows-in",
    "list": "#pl-list table",
    "entities": "#view .list .item, #view .empty-st",
    "links": "#view .l-row, #view .empty-st",
    "rules": "#view .list .item, #view .empty-st",
    "actions": "#view .list .item, #view .empty-st",
    "logic": "#view .m-row, #view .card.need",
    "sources": "#view .src-row, #view .empty-st",
    "files": "#view .list .item",
    "people": "#view .pp-row, #view .empty-st",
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
    a = ap.parse_args()
    from playwright.sync_api import sync_playwright

    srv = subprocess.Popen([a.binary, "--dir", a.space, "serve", "--port", a.port, "--host", "127.0.0.1", "--no-auth"] + ([] if a.path.startswith("/s/@") else ["--no-examples"]), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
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


if __name__ == "__main__":
    main()
