# Prints, for every range on an attribute line (`#[template` / `#[choice`) of src/lib.rs, the
# definition rust-analyzer's LSIF dump resolves it to. Usage: lsif_defs.py <dump> <lib.rs>
import json, os, sys
dump, src = sys.argv[1], os.path.realpath(sys.argv[2])
lines = open(src).read().split("\n")
V, out_edges = {}, {}
docs = {}
for l in open(dump):
    o = json.loads(l)
    if o["type"] == "vertex":
        V[o["id"]] = o
        if o["label"] == "document": docs[o["id"]] = o["uri"]
    else:
        ins = o.get("inVs") or [o.get("inV")]
        out_edges.setdefault(o["outV"], []).append((o["label"], ins, o))
range_doc = {}
for v, es in out_edges.items():
    for lab, ins, o in es:
        if lab == "contains" and v in docs:
            for r in ins: range_doc[r] = docs[v]
def follow(v, label):
    for lab, ins, o in out_edges.get(v, []):
        if lab == label: return ins
    return []
for rid, r in V.items():
    if r["label"] != "range" or range_doc.get(rid, "") != "file://" + src: continue
    ln = r["start"]["line"]
    if ln >= len(lines) or not lines[ln].lstrip().startswith("#["): continue
    word = lines[ln][r["start"]["character"]:r["end"]["character"]]
    rs = follow(rid, "next")
    tgt = "none"
    if rs:
        dr = follow(rs[0], "textDocument/definition")
        if dr:
            items = follow(dr[0], "item")
            tgt = ", ".join(f'{range_doc.get(i,"?").split("/")[-1]}:{V[i]["start"]["line"]+1}:"{open(range_doc[i][7:]).read().split(chr(10))[V[i]["start"]["line"]][V[i]["start"]["character"]:V[i]["end"]["character"]]}"' if range_doc.get(i,"").startswith("file://") else "?" for i in items) or "none"
    print(f"line {ln+1} `{word}` -> {tgt}")
