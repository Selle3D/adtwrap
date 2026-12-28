"""Application_Reference_Manual.pdf: the text in reference_content.py on the layout in
layout.py, with the screenshots reference_tour.py took."""

from __future__ import annotations

import datetime
import json
import re
from pathlib import Path

from reportlab.lib.units import mm
from reportlab.platypus import NextPageTemplate, PageBreak, Paragraph, Spacer

from layout import (S, TEXT_W, Manual, box, bullets, captured_line, captured_version, contents,
                    grid, pairs, screenshot, steps)
from reference_content import CHAPTERS, CONVENTIONS, GLOSSARY, INTRO, SUBTITLE, TITLE

HERE = Path(__file__).resolve().parent
PDF = HERE / "Application_Reference_Manual.pdf"

# A step panel is shown at this width; a taller shot than fits a page is split.
PANEL_W = 128 * mm
PART_H = 215 * mm


def parts(path: Path, out: Path, max_w: float) -> list[Path]:
    """`path` cut into pieces that each fit PART_H at `max_w`, cut on an empty row so no
    line of text is split. Short pictures come back whole."""
    from PIL import Image
    img = Image.open(path).convert("RGB")
    scale = min(1.0, (max_w - 2) / img.width)
    limit = int(PART_H / scale)
    # A little too tall is shown a little smaller rather than with a sliver on its own.
    if img.height <= limit * 1.25:
        return [path]
    bg = img.getpixel((img.width - 2, img.height - 2))
    pieces, top, n = [], 0, 0
    while top < img.height:
        # The last piece takes a short rest along instead of leaving it on its own.
        bottom = img.height if img.height - top <= limit * 1.25 else top + limit
        if bottom < img.height:
            # Up from the limit to a row without text: all background between cards, or
            # a card's fill and its borders (text brings many anti-aliased colours).
            for y in range(bottom, top + int(limit * 0.6), -1):
                row = img.crop((0, y, img.width, y + 1)).getcolors(3)
                if row and (len(row) > 1 or row[0][1] == bg):
                    bottom = y
                    break
        n += 1
        piece = out / f"{path.stem}_part{n}.png"
        img.crop((0, top, img.width, bottom)).save(piece)
        pieces.append(piece)
        top = bottom
    return pieces


def figure(story: list, shot: Path, caption: str, number: int, work: Path) -> None:
    """One picture, or a tall one in parts that each get the caption with "part n of m"."""
    from PIL import Image
    if not shot.is_file():
        story += screenshot(shot, caption)
        return
    w = Image.open(shot).width
    max_w = PANEL_W if w < 1000 else TEXT_W
    pieces = parts(shot, work, max_w)
    for i, piece in enumerate(pieces, 1):
        more = f" (part {i} of {len(pieces)})" if len(pieces) > 1 else ""
        story += screenshot(piece, f"Figure {number}. {caption}{more}", max_h=PART_H, max_w=max_w)


def build_pdf(screens: Path, out: Path, captured: datetime.date | None = None) -> None:
    try:
        report = json.loads((screens / "run_report.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        report = {}
    legends = report.get("legends", {})
    work = screens / "_parts"
    work.mkdir(exist_ok=True)

    story: list = [
        Paragraph(TITLE, S["cover_title"]), Spacer(1, 6 * mm),
        Paragraph(SUBTITLE, S["cover_sub"]), Spacer(1, 4 * mm),
        Paragraph(f"adtwrap {captured_version(screens)}", S["cover_sub"]),
        NextPageTemplate("body"), PageBreak(),
        Paragraph("Contents", S["toc_title"]), contents(2), PageBreak(),
        Paragraph("About this manual", S["h1"]),
    ]
    story += [Paragraph(p, S["body"]) for p in INTRO]
    story += [Paragraph("How to read it", S["h2"]), pairs(CONVENTIONS, key_w=45 * mm, pad=4), PageBreak()]

    number = 0
    index: list[tuple[str, str]] = []
    for i, ch in enumerate(CHAPTERS, 1):
        story += [Paragraph(f"CHAPTER {i}", S["kicker"]), Paragraph(ch["title"], S["h1"])]
        story += [Paragraph(p, S["body"]) for p in ch.get("intro", [])]
        for sec in ch["sections"]:
            if sec.get("heading"):
                story.append(Paragraph(sec["heading"], S["h2"]))
            story += [Paragraph(p, S["body"]) for p in sec.get("text", [])]
            if sec.get("steps"):
                story += [steps(sec["steps"]), Spacer(1, 4)]
            if sec.get("bullets"):
                story += [bullets(sec["bullets"]), Spacer(1, 4)]
            if sec.get("legend"):
                number += 1
                name = sec["legend"]
                figure(story, screens / f"{name}.png", sec["caption"], number, work)
                marks = sec["marks"]
                rows = [[str(n), f"<b>{label}</b>", marks.get(label, "")] for n, label in legends.get(name, [])]
                if rows:
                    story.append(grid(["#", "Part", "What it does"], rows, [10 * mm, 38 * mm, TEXT_W - 48 * mm]))
                else:
                    story.append(pairs(list(marks.items())))
                story.append(Spacer(1, 8))
                index += [(label, ch["title"]) for label in marks]
            if sec.get("shot"):
                number += 1
                figure(story, screens / f"{sec['shot']}.png", sec["caption"], number, work)
            if sec.get("fields"):
                story += [pairs(sec["fields"], key_w=48 * mm, style="cell", pad=4), Spacer(1, 8)]
                index += [(k, ch["title"]) for k, _ in sec["fields"]]
            if sec.get("commands"):
                story.append(grid(["Command", "What it does"],
                                  [[f"<font face='Courier' size='8'>{c}</font>", d] for c, d in sec["commands"]],
                                  [95 * mm, TEXT_W - 95 * mm]))
            for kind in ("tip", "note", "warn"):
                if sec.get(kind):
                    story += [box(sec[kind], kind), Spacer(1, 6)]
        story.append(PageBreak())

    story += [Paragraph("Glossary", S["h1"]), pairs(GLOSSARY), PageBreak()]

    # Every named part, button and field, and the chapter that explains it.
    def plain(s: str) -> str:
        return re.sub(r"<[^>]+>", "", s).replace("&lt;", "<").replace("&gt;", ">")
    seen: dict[str, str] = {}
    for name, chapter in index:
        seen.setdefault(plain(name), chapter)
    entries = [[k.replace("<", "&lt;"), v] for k, v in sorted(seen.items(), key=lambda kv: kv[0].lower().lstrip("+.% "))]
    # Two columns, read down the left one first.
    half = (len(entries) + 1) // 2
    rows = [entries[i] + (entries[i + half] if i + half < len(entries) else ["", ""]) for i in range(half)]
    col = TEXT_W / 2
    story += [Paragraph("Index", S["h1"]),
              Paragraph("Every part, button and field this manual explains, and the chapter it is in.", S["body"]),
              grid(["Part, button or field", "Chapter"] * 2, rows,
                   [col - 30 * mm, 30 * mm, col - 30 * mm, 30 * mm])]

    Manual(out, title=TITLE, subtitle=SUBTITLE, footer="adtwrap reference manual",
           cover_lines=["Screenshots show the fictional company Contoso Ltd. and a package of 7-Zip 24.09.",
                        captured_line(captured)], toc_levels=2).multiBuild(story)
