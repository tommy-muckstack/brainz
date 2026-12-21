#!/usr/bin/env python3
"""Export selected Paper Canvas files into the current brain's wiki."""

import argparse
import datetime
import html
import json
import re
import subprocess
from pathlib import Path

COLORS = ("white", "cream", "gold", "lime", "blue", "brown", "blush", "red",
          "lavender", "purple", "sage", "teal", "sky", "orange")


def one(text):
    return " ".join(text.split())


def slug(title):
    return re.sub(r"[^\w]+", "-", title.casefold()).strip("-") or "untitled"


def escape(text):
    return html.escape(text).replace(chr(96), "&#96;").replace("[", "&#91;").replace("]", "&#93;")


def convert(board):
    if board.get("format") != "brainz-whiteboard" or board.get("version") != 3:
        raise ValueError("Open this board in Brainz to convert it to Paper Canvas first")
    title = one(board["title"]) or "Untitled canvas"
    boxes, lines = board["boxes"], board["lines"]
    day = datetime.datetime.fromtimestamp(board["updatedAt"] / 1000, datetime.timezone.utc).date()
    order = sorted(boxes, key=lambda box: (round(box["y"] / 80), box["x"]))
    names = {b["id"]: escape(one(b["text"]) or ("(image)" if b.get("img") else "(empty box)"))
             for b in order}
    ids = {b["id"]: f"n{i}" for i, b in enumerate(order)}
    if len(ids) != len(boxes):
        raise ValueError("Duplicate box id")
    md = ["---", f"title: {json.dumps(title, ensure_ascii=False)}",
          f"summary: Paper Canvas with {len(boxes)} boxes and {len(lines)} connections.",
          "tags: [canvas]", f"updated: {day}", "---", "", f"# {escape(title)}", "",
          "## Diagram", "", "```mermaid", "flowchart LR"]
    for key, node in ids.items():
        md.append(f'  {node}["{names[key]}"]')
    for line in lines:
        edge = "-->" if line.get("arrow", True) else "---"
        md.append(f'  {ids[line["a"]]} {edge} {ids[line["b"]]}')
    md += ["```", "", "## Boxes", ""]
    for box in order:
        color = box.get("fc") or COLORS[box["c"]]
        md.append(f'- {names[box["id"]]} ({color})')
    md += ["", "## Connections", ""]
    for line in lines:
        edge = "→" if line.get("arrow", True) else "—"
        md.append(f'- {names[line["a"]]} {edge} {names[line["b"]]}')
    if not lines:
        md.append("- None")
    return slug(title), "\n".join(md) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("boards", type=Path, nargs="+")
    parser.add_argument("--track", action="store_true",
                        help="Also stage these exact v3 files, including embedded images, even in ignored folders")
    args = parser.parse_args()
    root = Path.cwd().resolve()
    exports = {}
    paths = []
    for path in args.boards:
        if path.is_symlink() or path.suffix != ".brainzboard":
            parser.error("Choose regular .brainzboard documents")
        paths.append(str(path.resolve(strict=True).relative_to(root)))
        name, markdown = convert(json.loads(path.read_text(encoding="utf-8")))
        if name in exports:
            parser.error("Two boards would export to the same file")
        exports[name] = markdown
    out = root / "wiki" / "canvases"
    out.resolve().relative_to(root)
    out.mkdir(parents=True, exist_ok=True)
    for name, markdown in exports.items():
        dest = out / f"{name}.md"
        if dest.is_symlink():
            parser.error("Refusing to overwrite a symlink")
        dest.write_text(markdown, encoding="utf-8")
        print(dest.relative_to(root))
    if args.track:
        subprocess.run(["git", "--literal-pathspecs", "add", "-f", "--", *paths], check=True)


if __name__ == "__main__":
    main()
