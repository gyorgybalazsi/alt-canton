#!/usr/bin/env python3
"""Check every relative Markdown link, and every link to this repository's main branch, in the
tracked Markdown files: each must name a tracked file or folder. CI's docs workflow runs it.

Usage: python3 scripts/check_doc_links.py [repository root]
Anchors (#...) are not checked, and neither are links to other sites. Implementation plans under
docs/superpowers/plans are historical records and are skipped."""
import os
import re
import subprocess
import sys
from urllib.parse import unquote

REPO = "https://github.com/gyorgybalazsi/alt-canton/"
root = sys.argv[1] if len(sys.argv) > 1 else "."
tracked = set(subprocess.check_output(["git", "-C", root, "ls-files"], text=True).split("\n"))
folders = {p.rsplit("/", i)[0] for p in tracked for i in range(1, p.count("/") + 1)}
link = re.compile(r"\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)|^\[[^\]]+\]:\s*(\S+)", re.M)
bad = []
for f in sorted(p for p in tracked if p.endswith(".md")):
    if f.startswith("docs/superpowers/plans/"):
        continue
    text = open(os.path.join(root, f), encoding="utf-8").read()
    text = re.sub(r"(```|~~~).*?\1", "", text, flags=re.S)  # code blocks
    text = re.sub(r"`[^`\n]*`", "", text)  # inline code
    for m in link.finditer(text):
        target = m.group(1) or m.group(2)
        url = unquote(target.split("#")[0])
        if not url:
            continue
        if url.startswith(REPO + "blob/main/") or url.startswith(REPO + "tree/main/"):
            path = url.split("/main/", 1)[1].rstrip("/")
        elif re.match(r"^[a-z]+:", url):
            continue
        elif url.startswith("/"):
            path = url.lstrip("/")
        else:
            path = os.path.normpath(os.path.join(os.path.dirname(f), url))
        if path not in tracked and path not in folders:
            bad.append(f"{f}: {target}")
print("\n".join(bad) if bad else "every link names a tracked file")
sys.exit(1 if bad else 0)
