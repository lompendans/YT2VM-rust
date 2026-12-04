"""Extract the overlay HTML pages from yt2vm.py into assets/web/ (run with the path to yt2vm.py)."""
import ast, re, sys, os
src = open(sys.argv[1], encoding="utf-8").read()
tree = ast.parse(src)
ns = {}
def try_assign(node):
    if isinstance(node, ast.Assign) and len(node.targets) == 1 and isinstance(node.targets[0], ast.Name):
        try:
            v = eval(compile(ast.Expression(node.value), "x", "eval"), {}, ns)
        except Exception:
            return
        if isinstance(v, str):
            ns[node.targets[0].id] = v
for n in tree.body:
    if isinstance(n, ast.If) and 8440 <= n.lineno < 8460:
        for s in n.body:
            try_assign(s)
        break
    try_assign(n)
names = ["html_index", "html_template", "html_template_2", "html_template_new", "html_template_oldnew", "html_debugchat",
         "html_stats", "html_ultradebug", "html_clock", "html_ogchat", "html_pulse"]
flash = ns["FLASH_BANNER_APP"]
for n in ("html_pulse", "html_ogchat", "html_template", "html_template_2", "html_template_new", "html_template_oldnew",
          "html_debugchat", "html_stats", "html_ultradebug"):
    v = ns[n]
    if "</body>" in v and "ytpFlash" not in v:
        ns[n] = v.replace("</body>", flash + "</body>", 1)
os.makedirs("assets/web", exist_ok=True)
for n in names:
    v = ns[n]
    jinja = sorted(set(re.findall(r"\{\{.*?\}\}|\{%.*?%\}", v)))
    print(n, len(v), "jinja:", jinja[:8])
    open(f"assets/web/{n[5:]}.html", "w", encoding="utf-8", newline="").write(v)
