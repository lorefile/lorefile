#!/usr/bin/env python3
"""Draw Lorefile's chat card (src/ui/card.html) the way an MCP Apps host does, and take pictures of it.

A small page plays the host (Claude or ChatGPT): it puts the card in a sandboxed frame, answers
`ui/initialize` with a host context (theme, a few style variables), sends `ui/notifications/tool-result`
with a sample's text and `structuredContent`, sizes the frame from `ui/notifications/size-changed`, and
records every message the card sent. Headless Chrome takes a 1440x1000 picture of a chat column with the
card in it ("after"), or with the AI retelling the text as a paragraph ("before").

    python3 scripts/card-shots.py SAMPLES.json OUTDIR [--dark]

SAMPLES.json: {"name": {"structuredContent": {...}, "text": "...", "user": "...", "reply": "...",
"before": "..."}, ...}. Standard library only; needs Google Chrome.
"""
import html, json, os, subprocess, sys, tempfile

CHROME = os.environ.get("CHROME", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome")
HERE = os.path.dirname(os.path.abspath(__file__))
CARD = os.path.join(HERE, "..", "src", "ui", "card.html")

HOST = r"""<!doctype html><html><head><meta charset="utf-8"><style>
:root{--bg:#faf9f6;--fg:#1f1e1c;--mute:#6b6862;--bubble:#efece6;--line:#e2ded6}
html[data-theme=dark]{--bg:#1f1e1d;--fg:#ecebe8;--mute:#a19e98;--bubble:#2c2b29;--line:#3a3936}
body{margin:0;background:var(--bg);color:var(--fg);font:15px/1.55 ui-sans-serif,system-ui,-apple-system,"Segoe UI",sans-serif}
.col{max-width:720px;margin:0 auto;padding:40px 24px}
.user{background:var(--bubble);border-radius:18px;padding:10px 16px;margin:0 0 22px auto;max-width:70%;width:fit-content}
.tool{color:var(--mute);font-size:13px;margin:0 0 10px}
.tool b{font-weight:600}
.frame{border:1px solid var(--line);border-radius:12px;overflow:hidden;margin:0 0 14px}
iframe{display:block;width:100%;border:0;height:60px}
.text{white-space:pre-wrap;font:12.5px/1.5 ui-monospace,Menlo,monospace;color:var(--mute);background:var(--bubble);border-radius:10px;padding:10px 12px;max-height:180px;overflow:hidden;margin:0 0 14px}
p{margin:0 0 12px}
</style></head><body><div class="col">
<div class="user">__USER__</div>
<div class="tool">▸ Used <b>lorefile</b> · __TOOL__</div>
__BODY__
<p>__REPLY__</p>
</div>
<script>
const SAMPLE = __SAMPLE__, THEME = '__THEME__';
document.documentElement.setAttribute('data-theme', THEME);
window.__sent = [];
const f = document.getElementById('card');
if (f) {
  const vars = THEME === 'dark'
    ? {'--color-background-primary':'#262624','--color-text-primary':'#ecebe8','--color-text-secondary':'#a19e98','--color-border-primary':'#3a3936','--font-sans':'ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif'}
    : {'--color-background-primary':'#ffffff','--color-text-primary':'#1f1e1c','--color-text-secondary':'#6b6862','--color-border-primary':'#e2ded6','--font-sans':'ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif'};
  window.addEventListener('message', (ev) => {
    if (ev.source !== f.contentWindow) return;
    const m = ev.data; window.__sent.push(m && m.method);
    if (m.method === 'ui/initialize') f.contentWindow.postMessage({ jsonrpc: '2.0', id: m.id, result: { protocolVersion: '2026-01-26', hostInfo: { name: 'card-shots', version: '1' }, hostCapabilities: { openLinks: {} }, hostContext: { theme: THEME, displayMode: 'inline', containerDimensions: { width: 720, maxHeight: 900 }, styles: { variables: vars } } } }, '*');
    if (m.method === 'ui/notifications/initialized') f.contentWindow.postMessage({ jsonrpc: '2.0', method: 'ui/notifications/tool-result', params: { content: [{ type: 'text', text: SAMPLE.text || '' }], structuredContent: SAMPLE.structuredContent } }, '*');
    if (m.method === 'ui/notifications/size-changed' && m.params) f.style.height = Math.ceil(m.params.height) + 'px';
    if (m.method === 'ui/open-link') f.contentWindow.postMessage({ jsonrpc: '2.0', id: m.id, result: {} }, '*');
  });
}
</script></body></html>"""


def page(name, sample, card, theme, before):
    tool = sample.get("tool", name.split("-")[0])
    if before:
        body = '<div class="text">' + html.escape(sample.get("text", "")[:900]) + "</div><p>" + html.escape(sample.get("before", "")) + "</p>"
        reply = ""
    else:
        body = '<div class="frame"><iframe id="card" sandbox="allow-scripts" srcdoc="' + html.escape(card, quote=True) + '"></iframe></div>'
        reply = sample.get("reply", "")
    out = HOST.replace("__USER__", html.escape(sample.get("user", ""))).replace("__TOOL__", html.escape(tool)).replace("__BODY__", body).replace("__REPLY__", html.escape(reply))
    return out.replace("__SAMPLE__", json.dumps(sample).replace("</", "<\\/")).replace("__THEME__", theme)


def main():
    if len(sys.argv) < 3:
        print(__doc__)
        sys.exit(2)
    samples = json.load(open(sys.argv[1]))
    out = sys.argv[2]
    theme = "dark" if "--dark" in sys.argv else "light"
    os.makedirs(out, exist_ok=True)
    card = open(CARD, encoding="utf-8").read()
    tmp = tempfile.mkdtemp(prefix="card-shots-")
    for name, sample in samples.items():
        for before in ([False, True] if sample.get("before") else [False]):
            f = os.path.join(tmp, f"{name}-{'before' if before else theme}.html")
            open(f, "w", encoding="utf-8").write(page(name, sample, card, theme, before))
            png = os.path.join(out, f"{name}-{'before' if before else theme}.png")
            subprocess.run([CHROME, "--headless=new", "--disable-gpu", "--hide-scrollbars", "--window-size=1440,1000", "--virtual-time-budget=8000", "--run-all-compositor-stages-before-draw", f"--screenshot={png}", "file://" + f], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
            print(png)


if __name__ == "__main__":
    main()
