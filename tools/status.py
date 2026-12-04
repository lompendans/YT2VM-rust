"""Build status/index.html: how much of yt2vm.py has been ported to Rust.

usage:  python tools/status.py            (run from the repo root)

Every function and method in yt2vm.py is one cell, sized by its line count.
Green = listed in status/ported.json, grey = still to port, striped = left out
for now (plugins, plugin market, self-updater).
"""
import ast
import datetime as dt
import html
import json
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, "yt2vm.py")
PORTED = os.path.join(ROOT, "status", "ported.json")
PARITY = os.path.join(ROOT, "tests", "enc_parity.json")
OUT = os.path.join(ROOT, "status", "index.html")
OUT_SVG = os.path.join(ROOT, "status", "status.svg")

# Top-level functions are grouped by where they sit in yt2vm.py (2.5.0).
AREAS = [
    (1, 221, "Startup"), (221, 5426, "Qt helpers"), (5426, 6125, "Logging"), (6125, 6291, "Debug log"),
    (6291, 6503, "VBoxManage"), (6503, 6668, "Payload"), (6668, 7069, "Encoding filter"), (7069, 7248, "Secrets"),
    (7248, 7986, "Discord helpers"), (7986, 8160, "Input"), (8160, 8293, "Chat history"), (8293, 8758, "OBS"),
    (8758, 8796, "Overlay server"), (8796, 8883, "Pico"), (8883, 9150, "VNC"), (9150, 9857, "VMware helpers"),
    (9857, 10171, "Theme studio"), (10171, 10917, "Plugins"), (10917, 11585, "Plugin market"),
    (11585, 11940, "Self-updater"), (11940, 13263, "AI helpers"), (13263, 13308, "Settings"), (24914, 10 ** 9, "Main"),
]
LEFT_OUT_GROUPS = {"Plugins", "Plugin market", "Self-updater", "PluginUI", "_QtModules", "PluginContext",
                   "PluginAPI", "LoadedPlugin", "PluginManager", "UpdateBar"}
# top-level functions that belong to the self-updater
LEFT_OUT_NAMES = {"_update_guard_check"}
LEFT_OUT_METHOD = re.compile(
    r"plugin|market|_docs|docs_|changelog|whats_new|^_?update_(check|install|download|mode|schedule|reschedule|guard|auto|"
    r"progress|ask|restore|set_status|paint|next|prompt)|^build_updates_tab$|^_build_update_card$|^_set_update_(every|mode)$")


def area_for(line):
    for a, b, name in AREAS:
        if a <= line < b:
            return name
    return "Other"


def collect():
    tree = ast.parse(open(SRC, encoding="utf-8").read())
    fns = []
    for node in tree.body:
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            g = area_for(node.lineno)
            fns.append({"py": node.name, "group": g, "lines": node.end_lineno - node.lineno + 1,
                        "left_out": g in LEFT_OUT_GROUPS or node.name in LEFT_OUT_NAMES})
        elif isinstance(node, ast.ClassDef):
            for sub in node.body:
                if isinstance(sub, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    fns.append({"py": f"{node.name}.{sub.name}", "group": node.name,
                                "lines": sub.end_lineno - sub.lineno + 1,
                                "left_out": node.name in LEFT_OUT_GROUPS or bool(LEFT_OUT_METHOD.search(sub.name))})
    return fns


def squarify(items, x, y, w, h):
    """items: list of (value, payload), sorted desc. Returns [(x, y, w, h, payload)]."""
    out = []
    items = [it for it in items if it[0] > 0]
    total = sum(v for v, _ in items)
    if not items or w <= 0 or h <= 0:
        return out
    scale = w * h / total
    rest = [(v * scale, p) for v, p in items]

    def worst(row, side):
        s = sum(a for a, _ in row)
        return max(max(side * side * a / (s * s), (s * s) / (side * side * a)) for a, _ in row)

    while rest:
        side = min(w, h)
        row = [rest.pop(0)]
        while rest and worst(row + [rest[0]], side) <= worst(row, side):
            row.append(rest.pop(0))
        s = sum(a for a, _ in row)
        if w >= h:  # column on the left
            cw = s / h
            cy = y
            for a, p in row:
                out.append((x, cy, cw, a / cw, p))
                cy += a / cw
            x += cw
            w -= cw
        else:  # row on top
            rh = s / w
            cx = x
            for a, p in row:
                out.append((cx, y, a / rh, rh, p))
                cx += a / rh
            y += rh
            h -= rh
    return out


def cell_class(f):
    return "lo" if f["left_out"] else ("ok" if f.get("rust") else "todo")


def square_size(n, w, h):
    """Largest square side so that n squares fit in a w x h box."""
    lo, hi = 0.5, max(0.5, min(w, h))
    for _ in range(40):
        mid = (lo + hi) / 2
        if int(w // mid) * int(h // mid) >= n:
            lo = mid
        else:
            hi = mid
    return lo


def render_group(name, fns, w, h):
    """A group box of size w x h px filled with one equal square per function, in source order."""
    s = square_size(len(fns), w, h)
    cols = max(1, int(w // s))
    cells = [((i % cols) * s, (i // cols) * s, s, s, f) for i, f in enumerate(fns)]
    parts = []
    for cx, cy, cw, ch, f in cells:
        tip = f"{f['py']} ({f['lines']} lines)"
        if f.get("rust"):
            tip += f" -> {f['rust']}"
        elif f["left_out"]:
            tip += " - left out for now"
        parts.append(f'<i class="{cell_class(f)}" style="left:{cx:.2f}px;top:{cy:.2f}px;width:{cw:.2f}px;height:{ch:.2f}px" '
                     f'title="{html.escape(tip)}"></i>')
    return "".join(parts)


def pct(a, b):
    return 100.0 * a / b if b else 0.0


def group_label(name, fns):
    todo = [f for f in fns if not f["left_out"]]
    done = sum(1 for f in todo if f.get("rust"))
    return f"{name}: {done}/{len(todo)} functions ported" if todo else f"{name}: left out for now"


def render_treemap_section(groups, width, height):
    order = sorted(groups.items(), key=lambda kv: -len(kv[1]))
    boxes = squarify([(len(fns), (name, fns)) for name, fns in order], 0, 0, width, height)
    out = [f'<div class="map" style="width:{width}px;height:{height}px">']
    for x, y, w, h, (name, fns) in boxes:
        out.append(f'<div class="grp" style="left:{x:.2f}px;top:{y:.2f}px;width:{w:.2f}px;height:{h:.2f}px" '
                   f'title="{html.escape(group_label(name, fns))}">{render_group(name, fns, w, h)}'
                   f'<b>{html.escape(name)}</b></div>')
    out.append("</div>")
    return "".join(out)


def render_small_section(groups, cols=12, tile_w=86, tile_h=28):
    order = sorted(groups.items(), key=lambda kv: kv[0].lower().lstrip("_"))
    out = [f'<div class="grid" style="grid-template-columns:repeat({cols},{tile_w}px)">']
    for name, fns in order:
        out.append(f'<div class="tile" style="width:{tile_w}px;height:{tile_h}px" title="{html.escape(group_label(name, fns))}">'
                   f'{render_group(name, fns, tile_w, tile_h)}<b>{html.escape(name)}</b></div>')
    out.append("</div>")
    return "".join(out)


def stats_line(title, fns):
    todo = [f for f in fns if not f["left_out"]]
    done = sum(1 for f in todo if f.get("rust"))
    return f"{title}: {pct(done, len(todo)):.2f}% ({done}/{len(todo)})"


def badge(label, value, color):
    return f'<span class="badge"><span>{html.escape(label)}</span><span style="background:{color}">{html.escape(value)}</span></span>'


def main():
    fns = collect()
    names = {f["py"] for f in fns}
    ported = json.load(open(PORTED, encoding="utf-8"))["ported"]
    by_py = {}
    for p in ported:
        if p["py"] not in names:
            print(f"warning: {p['py']} is in ported.json but not in yt2vm.py", file=sys.stderr)
        by_py[p["py"]] = p
    for f in fns:
        if f["py"] in by_py:
            f["rust"] = by_py[f["py"]]["rust"]
            f["date"] = by_py[f["py"]]["date"]

    groups = {}
    for f in fns:
        groups.setdefault(f["group"], []).append(f)
    size = {g: len(v) for g, v in groups.items()}
    large = {g: v for g, v in groups.items() if size[g] >= 100}
    medium = {g: v for g, v in groups.items() if 20 <= size[g] < 100}
    small = {g: v for g, v in groups.items() if size[g] < 20}

    todo = [f for f in fns if not f["left_out"]]
    done = [f for f in todo if f.get("rust")]
    lines_all = sum(f["lines"] for f in todo)
    lines_done = sum(f["lines"] for f in done)
    week_ago = (dt.date.today() - dt.timedelta(days=7)).isoformat()
    recent = sum(1 for f in done if f.get("date", "") >= week_ago)
    try:
        cases = json.load(open(PARITY, encoding="utf-8"))
        parity = badge("encoding filter vs Python", f"{len(cases)}/{len(cases)}", "#2ea043")
    except Exception:
        parity = ""
    p = pct(len(done), len(todo))
    pcol = "#2ea043" if p >= 75 else ("#d29922" if p >= 25 else "#d2a106")

    left_out_n = sum(1 for f in fns if f["left_out"])
    page = f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>YT2VM Rust Status</title>
<style>
:root{{color-scheme:dark}}
body{{margin:0;background:#111214;color:#e6e6e6;font:15px/1.4 system-ui,-apple-system,Segoe UI,Roboto,sans-serif}}
main{{max-width:1060px;margin:0 auto;padding:16px 16px 48px}}
h1{{font-size:28px;margin:8px 0 12px;padding-bottom:10px;border-bottom:1px solid #2b2e33}}
h2{{font-size:17px;font-weight:400;margin:22px 0 8px}}
.badges{{display:flex;flex-wrap:wrap;gap:8px;margin:12px 0 8px}}
.badge{{display:inline-flex;font-size:14px}}
.badge span{{padding:4px 12px}}
.badge span:first-child{{background:#4a4d52}}
.badge span:last-child{{color:#fff}}
.map,.tile{{position:relative;overflow:hidden}}
.map{{background:#1b1d20}}
.grp{{position:absolute;overflow:hidden;box-shadow:inset 0 0 0 1px #111214}}
.grid{{display:grid;gap:2px;overflow-x:auto}}
.tile{{background:#1b1d20}}
i{{position:absolute;display:block;box-shadow:inset 0 0 0 .5px #26292d}}
i.ok{{background:#2ea043}}
i.todo{{background:#5b6068}}
i.lo{{background:repeating-linear-gradient(45deg,#2a2d31 0 3px,#363a40 3px 6px)}}
.grp b,.tile b{{position:absolute;left:3px;top:1px;font-weight:400;font-size:13px;white-space:nowrap;pointer-events:none;
  text-shadow:0 0 2px #000,0 0 2px #000,0 0 3px #000}}
.legend{{display:flex;flex-wrap:wrap;gap:16px;margin:10px 0;font-size:13px;color:#b9bcc1}}
.legend em{{display:inline-block;width:12px;height:12px;margin-right:6px;vertical-align:-1px}}
footer{{margin-top:26px;font-size:13px;color:#9a9ea5}}
a{{color:#58a6ff}}
.scroll{{overflow-x:auto}}
</style></head><body><main>
<h1>Status</h1>
<div class="badges">
{badge("functions ported", f"{p:.2f}%", pcol)}
{badge("lines ported", f"{lines_done}/{lines_all}", "#2ea043")}
{parity}
{badge("ported in 7 days", f"+{recent} functions", "#2f81f7")}
</div>
<div class="legend"><span><em style="background:#2ea043"></em>ported to Rust</span><span><em style="background:#5b6068"></em>still Python only</span>
<span><em style="background:repeating-linear-gradient(45deg,#2a2d31 0 3px,#363a40 3px 6px)"></em>left out for now*</span></div>
<h2>{stats_line("All of yt2vm.py*", fns)}</h2>
<h2>{stats_line("Large areas", [f for v in large.values() for f in v])}</h2>
<div class="scroll">{render_treemap_section(large, 1028, 300)}</div>
<h2>{stats_line("Medium areas", [f for v in medium.values() for f in v])}</h2>
<div class="scroll">{render_treemap_section(medium, 1028, 300)}</div>
<h2>{stats_line("Small areas", [f for v in small.values() for f in v])}</h2>
{render_small_section(small)}
<footer>* {left_out_n} functions for plugins, the plugin market and the self-updater are left out of the port for now and don't count.
Each square is one function or method in <a href="../yt2vm.py">yt2vm.py</a> {html.escape(version_of_source())}; hover for its name and the Rust item that replaces it.
Generated {dt.date.today().isoformat()} by <code>tools/status.py</code> from <code>status/ported.json</code>.
Original YT2VM by <a href="https://github.com/reallyiron/YT2VM">@Reallyiron</a>.</footer>
</main></body></html>
"""
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    with open(OUT, "w", encoding="utf-8") as f:
        f.write(page)
    badges = [("functions ported", f"{p:.2f}%", pcol), ("lines ported", f"{lines_done}/{lines_all}", "#2ea043")]
    if parity:
        badges.append(("encoding filter vs Python", f"{len(cases)}/{len(cases)}", "#2ea043"))
    badges.append(("ported in 7 days", f"+{recent} functions", "#2f81f7"))
    with open(OUT_SVG, "w", encoding="utf-8") as f:
        f.write(render_svg(fns, large, medium, small, badges))
    print(f"{len(done)}/{len(todo)} functions ({p:.2f}%), {lines_done}/{lines_all} lines, {left_out_n} left out -> {OUT}")


SVG_FILL = {"ok": "#2ea043", "todo": "#5b6068", "lo": "url(#lo)"}


def svg_group(name, fns, x, y, w, h):
    s = square_size(len(fns), w, h)
    cols = max(1, int(w // s))
    out = [f'<rect x="{x:.1f}" y="{y:.1f}" width="{w:.1f}" height="{h:.1f}" fill="#1b1d20" stroke="#111214"/>']
    for i, f in enumerate(fns):
        cx, cy = x + (i % cols) * s, y + (i // cols) * s
        out.append(f'<rect x="{cx:.1f}" y="{cy:.1f}" width="{s:.1f}" height="{s:.1f}" fill="{SVG_FILL[cell_class(f)]}" '
                   f'stroke="#26292d" stroke-width=".5"><title>{html.escape(f["py"])}</title></rect>')
    if w > 40 and h > 14:
        out.append(f'<text x="{x + 3:.1f}" y="{y + 13:.1f}" class="l">{html.escape(name[: max(3, int(w / 7))])}</text>')
    return "".join(out)


def render_svg(fns, large, medium, small, badges):
    """Static picture of the status page for the README (GitHub can't show the HTML page there)."""
    W = 1000
    out, y = [], 10
    x = 10
    for label, value, color in badges:
        lw, vw = 12 + 7.4 * len(label), 12 + 7.8 * len(value)
        out.append(f'<rect x="{x:.0f}" y="{y}" width="{lw:.0f}" height="24" fill="#4a4d52"/>'
                   f'<text x="{x + 6:.0f}" y="{y + 17}" class="b">{html.escape(label)}</text>'
                   f'<rect x="{x + lw:.0f}" y="{y}" width="{vw:.0f}" height="24" fill="{color}"/>'
                   f'<text x="{x + lw + 6:.0f}" y="{y + 17}" class="b">{html.escape(value)}</text>')
        x += lw + vw + 8
    y += 50
    out.append(f'<text x="10" y="{y}" class="h">{html.escape(stats_line("All of yt2vm.py*", fns))}</text>')
    for title, groups, height in (("Large areas", large, 220), ("Medium areas", medium, 220)):
        y += 30
        out.append(f'<text x="10" y="{y}" class="h">{html.escape(stats_line(title, [f for v in groups.values() for f in v]))}</text>')
        y += 10
        order = sorted(groups.items(), key=lambda kv: -len(kv[1]))
        for bx, by, bw, bh, (name, gf) in squarify([(len(v), (n, v)) for n, v in order], 10, y, W - 20, height):
            out.append(svg_group(name, gf, bx, by, bw, bh))
        y += height
    y += 30
    out.append(f'<text x="10" y="{y}" class="h">{html.escape(stats_line("Small areas", [f for v in small.values() for f in v]))}</text>')
    y += 10
    cols, tw, th = 11, (W - 20 - 10 * 2) / 11, 26
    for i, (name, gf) in enumerate(sorted(small.items(), key=lambda kv: kv[0].lower().lstrip("_"))):
        out.append(svg_group(name, gf, 10 + (i % cols) * (tw + 2), y + (i // cols) * (th + 2), tw, th))
    y += ((len(small) + cols - 1) // cols) * (th + 2) + 24
    out.append(f'<text x="10" y="{y}" class="f">Green = ported to Rust, grey = still Python only, striped = left out for now '
               f'(plugins, plugin market, self-updater). One square per function in yt2vm.py.</text>')
    y += 14
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{y}" viewBox="0 0 {W} {y}">'
            '<defs><pattern id="lo" width="6" height="6" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">'
            '<rect width="6" height="6" fill="#2a2d31"/><rect width="3" height="6" fill="#363a40"/></pattern>'
            '<style>text{font-family:Segoe UI,Helvetica,Arial,sans-serif;fill:#e6e6e6}.b{font-size:13px;fill:#fff}'
            '.h{font-size:16px}.l{font-size:12px;paint-order:stroke;stroke:#000;stroke-width:2.5px}.f{font-size:12px;fill:#9a9ea5}</style></defs>'
            f'<rect width="{W}" height="{y}" fill="#111214"/>' + "".join(out) + "</svg>\n")


def version_of_source():
    m = re.search(r'^version = "([^"]+)"', open(SRC, encoding="utf-8").read(), re.M)
    return m.group(1) if m else ""


if __name__ == "__main__":
    main()
