"""Add entries to status/ported.json.  Usage: python tools/mark_ported.py module "PyName=rust_item" ...
A bare "PyName" maps to module::snake_case(PyName)."""
import datetime, json, re, sys

def snake(n):
    n = n.split(".")[-1].lstrip("_")
    return re.sub(r"(?<!^)(?=[A-Z])", "_", n).lower() if not n.islower() else n

p = "status/ported.json"
d = json.load(open(p, encoding="utf-8"))
have = {e["py"] for e in d["ported"]}
mod = sys.argv[1]
added = 0
for a in sys.argv[2:]:
    py, _, rs = a.partition("=")
    rs = rs or f"{mod}::{snake(py)}"
    if py not in have:
        d["ported"].append({"py": py, "rust": rs, "date": str(datetime.date.today())})
        have.add(py)
        added += 1
json.dump(d, open(p, "w", encoding="utf-8"), indent=2, ensure_ascii=False)
open(p, "a").write("\n")
print("added", added, "total", len(d["ported"]))
