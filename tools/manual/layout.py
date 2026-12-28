"""The reportlab layout both manuals share: styles, pages, boxes, screenshots and lists."""

from __future__ import annotations

import datetime
import re
from pathlib import Path

from reportlab.lib import colors
from reportlab.lib.enums import TA_CENTER
from reportlab.lib.pagesizes import A4
from reportlab.lib.styles import ParagraphStyle, getSampleStyleSheet
from reportlab.lib.units import mm
from reportlab.platypus import (CondPageBreak, Image, KeepTogether, ListFlowable, ListItem, PageTemplate,
                                Paragraph, Table, TableStyle)
from reportlab.platypus.doctemplate import BaseDocTemplate
from reportlab.platypus.frames import Frame
from reportlab.platypus.tableofcontents import TableOfContents

ACCENT = colors.HexColor("#2457c5")
INK = colors.HexColor("#1d2330")
MUTED = colors.HexColor("#5b6475")
RULE = colors.HexColor("#d5dae3")
TIP_BG = colors.HexColor("#eef3fc")
WARN_BG = colors.HexColor("#fdf3e7")
HEAD_BG = colors.HexColor("#f2f4f8")

base = getSampleStyleSheet()
S = {
    "body": ParagraphStyle("body", parent=base["BodyText"], fontName="Helvetica", fontSize=10,
                           leading=14.5, textColor=INK, spaceAfter=6),
    "h1": ParagraphStyle("h1", parent=base["Heading1"], fontName="Helvetica-Bold", fontSize=20,
                         leading=24, textColor=INK, spaceBefore=0, spaceAfter=10),
    "h2": ParagraphStyle("h2", parent=base["Heading2"], fontName="Helvetica-Bold", fontSize=13,
                         leading=17, textColor=ACCENT, spaceBefore=12, spaceAfter=6),
    "h3": ParagraphStyle("h3", fontName="Helvetica-Bold", fontSize=10.5, leading=14,
                         textColor=INK, spaceBefore=8, spaceAfter=3),
    "kicker": ParagraphStyle("kicker", fontName="Helvetica-Bold", fontSize=9, leading=12,
                             textColor=ACCENT, spaceAfter=2),
    "caption": ParagraphStyle("caption", fontName="Helvetica-Oblique", fontSize=8.5, leading=11,
                              textColor=MUTED, alignment=TA_CENTER, spaceBefore=4, spaceAfter=10),
    "box": ParagraphStyle("box", fontName="Helvetica", fontSize=9.5, leading=13.5, textColor=INK),
    "cell": ParagraphStyle("cell", fontName="Helvetica", fontSize=8.8, leading=12, textColor=INK),
    "cover_title": ParagraphStyle("ct", fontName="Helvetica-Bold", fontSize=34, leading=40,
                                  textColor=colors.white),
    "cover_sub": ParagraphStyle("cs", fontName="Helvetica", fontSize=14, leading=20,
                                textColor=colors.HexColor("#dbe5fb")),
    "toc_title": ParagraphStyle("tt", fontName="Helvetica-Bold", fontSize=20, leading=24,
                                textColor=INK, spaceAfter=14),
}

PAGE_W, PAGE_H = A4
MARGIN = 20 * mm
TEXT_W = PAGE_W - 2 * MARGIN


class Manual(BaseDocTemplate):
    """A4 pages: a full-bleed cover, then body pages with a header and page numbers.
    `toc_levels` says which headings go into the contents: 1 (h1) or 2 (h1 and h2)."""

    def __init__(self, path: Path, *, title: str, subtitle: str, footer: str,
                 cover_lines: list[str], toc_levels: int = 1) -> None:
        self.manual_title, self.manual_subtitle = title, subtitle
        self.footer, self.cover_lines, self.toc_levels = footer, cover_lines, toc_levels
        super().__init__(str(path), pagesize=A4, leftMargin=MARGIN, rightMargin=MARGIN,
                         topMargin=MARGIN + 6 * mm, bottomMargin=MARGIN,
                         title=title, author="Contoso Ltd. IT Packaging (fictional)",
                         subject=subtitle)
        # No side padding, so tables and screenshots sized to TEXT_W fit.
        frame = Frame(self.leftMargin, self.bottomMargin, self.width, self.height, id="f",
                      leftPadding=0, rightPadding=0)
        self.addPageTemplates([
            PageTemplate("cover", [Frame(0, 0, PAGE_W, PAGE_H, id="c", leftPadding=MARGIN,
                                         rightPadding=MARGIN, topPadding=90 * mm)],
                         onPage=self._cover),
            PageTemplate("body", [frame], onPage=self._chrome),
        ])

    def multiBuild(self, story: list, **kw):
        # The frame keeps 6 pt free at the top and the bottom.
        return super().multiBuild(keep_headings(story, self.height - 12), **kw)

    def afterFlowable(self, f) -> None:
        if not isinstance(f, Paragraph) or f.style.name not in ("h1", "h2"):
            return
        level = 0 if f.style.name == "h1" else 1
        if level >= self.toc_levels and level > 0:
            return
        text = f.getPlainText()
        key = f"{f.style.name}-{self.seq.nextf(f.style.name)}"
        self.canv.bookmarkPage(key)
        self.canv.addOutlineEntry(text, key, level=level, closed=level == 0 and self.toc_levels > 1)
        self.notify("TOCEntry", (level, text, self.page, key))

    def _cover(self, canvas, doc) -> None:
        canvas.saveState()
        canvas.setFillColor(ACCENT)
        canvas.rect(0, 0, PAGE_W, PAGE_H, stroke=0, fill=1)
        canvas.setFillColor(colors.HexColor("#1c46a3"))
        canvas.rect(0, 0, PAGE_W, 70 * mm, stroke=0, fill=1)
        canvas.setFillColor(colors.HexColor("#dbe5fb"))
        canvas.setFont("Helvetica", 10)
        for i, line in enumerate(self.cover_lines):
            canvas.drawString(MARGIN, (30 - 6 * i) * mm, line)
        canvas.restoreState()

    def _chrome(self, canvas, doc) -> None:
        canvas.saveState()
        canvas.setStrokeColor(RULE)
        canvas.setLineWidth(0.6)
        top = PAGE_H - MARGIN + 2 * mm
        canvas.line(MARGIN, top, PAGE_W - MARGIN, top)
        canvas.line(MARGIN, MARGIN - 6 * mm, PAGE_W - MARGIN, MARGIN - 6 * mm)
        canvas.setFont("Helvetica", 8)
        canvas.setFillColor(MUTED)
        canvas.drawString(MARGIN, top + 2 * mm, self.manual_title)
        canvas.drawRightString(PAGE_W - MARGIN, top + 2 * mm, self.manual_subtitle)
        canvas.drawRightString(PAGE_W - MARGIN, MARGIN - 10 * mm, f"Page {doc.page}")
        canvas.drawString(MARGIN, MARGIN - 10 * mm, self.footer)
        canvas.restoreState()


def keep_headings(story: list, page_h: float) -> list:
    """`story` with no heading left on its own at the foot of a page: a heading stays with
    its text and the picture after it, which is shown a little smaller when that is what it
    takes to fit them on one page."""
    def style(f) -> str:
        return f.style.name if isinstance(f, Paragraph) else ""

    def height(f) -> float:
        return f.wrap(TEXT_W, page_h)[1] + f.getSpaceBefore() + f.getSpaceAfter()

    out, i = [], 0
    while i < len(story):
        end = i
        while end < len(story) and style(story[end]) in ("kicker", "h1", "h2", "h3"):
            end += 1
        if end == i:
            out.append(story[i])
            i += 1
            continue
        while end < len(story) and style(story[end]) == "body":
            end += 1
        head, i = story[i:end], end
        shot = getattr(story[end], "shot", None) if end < len(story) else None
        if shot:
            path, caption, max_h, max_w = shot
            text_h = sum(map(height, head))
            picture, caption_p = screenshot_parts(path, caption, max_h, max_w)
            room = page_h - text_h - height(caption_p) - 4
            if height(picture) > room >= height(picture) * 0.75:
                picture, caption_p = screenshot_parts(path, caption, room - 4, max_w)
            if height(picture) <= room:
                out.append(KeepTogether([*head, picture, caption_p]))
                i += 1
                continue
        # Followed by a list or a table, which may go on over the page: room for its start.
        out += [CondPageBreak(45 * mm), *head]
    return out


def captured_version(screens: Path) -> str:
    """The version of adtwrap in the screenshots, from the foot of its Settings in their run
    report."""
    try:
        text = (screens / "run_report.json").read_text(encoding="utf-8")
    except OSError:
        text = ""
    found = set(re.findall(r"adtwrap (\d+\.\d+\.\d+) (?:·|\\u00b7)", text))
    if len(found) != 1:
        raise SystemExit(f"{screens.name}: the run report names {sorted(found) or 'no version'}; "
                         "take the screenshots again")
    return found.pop()


def captured_line(captured: datetime.date | None) -> str:
    taken = f"on {captured:%d %B %Y}" if captured else "in an earlier run"
    return f"Built {datetime.date.today():%d %B %Y} from screenshots of adtwrap taken {taken}."


def contents(levels: int = 1) -> TableOfContents:
    toc = TableOfContents()
    toc.levelStyles = [
        ParagraphStyle("toc0", fontName="Helvetica-Bold" if levels > 1 else "Helvetica",
                       fontSize=10.5, leading=17 if levels == 1 else 15, textColor=INK,
                       leftIndent=0, spaceBefore=4 if levels > 1 else 0),
        ParagraphStyle("toc1", fontName="Helvetica", fontSize=9, leading=12.5, textColor=MUTED,
                       leftIndent=14),
    ]
    return toc


def box(text: str, kind: str = "tip") -> Table:
    label = {"tip": "Tip", "note": "Note", "warn": "Watch out"}[kind]
    bg = WARN_BG if kind == "warn" else TIP_BG
    edge = colors.HexColor("#d98a1c") if kind == "warn" else ACCENT
    t = Table([[Paragraph(f"<b>{label}.</b> {text}", S["box"])]], colWidths=[TEXT_W])
    t.setStyle(TableStyle([
        ("BACKGROUND", (0, 0), (-1, -1), bg),
        ("LINEBEFORE", (0, 0), (0, -1), 3, edge),
        ("LEFTPADDING", (0, 0), (-1, -1), 10), ("RIGHTPADDING", (0, 0), (-1, -1), 10),
        ("TOPPADDING", (0, 0), (-1, -1), 7), ("BOTTOMPADDING", (0, 0), (-1, -1), 7),
    ]))
    return t


def screenshot(path: Path, caption: str, max_h: float = 120 * mm, max_w: float = TEXT_W) -> list:
    if not path.is_file():
        return [box(f"Screenshot {path.name} was not captured in this run.", "warn")]
    kept = KeepTogether(screenshot_parts(path, caption, max_h, max_w))
    kept.shot = (path, caption, max_h, max_w)  # for keep_headings
    return [kept]


def screenshot_parts(path: Path, caption: str, max_h: float, max_w: float) -> list:
    """The framed picture and its caption."""
    img = Image(str(path))
    w = max_w - 2  # the frame's 1 pt padding on each side
    scale = min(w / img.imageWidth, max_h / img.imageHeight)
    img.drawWidth, img.drawHeight = img.imageWidth * scale, img.imageHeight * scale
    frame = Table([[img]], colWidths=[img.drawWidth + 2])
    frame.setStyle(TableStyle([("BOX", (0, 0), (-1, -1), 0.6, RULE),
                               ("LEFTPADDING", (0, 0), (-1, -1), 1), ("RIGHTPADDING", (0, 0), (-1, -1), 1),
                               ("TOPPADDING", (0, 0), (-1, -1), 1), ("BOTTOMPADDING", (0, 0), (-1, -1), 1)]))
    return [frame, Paragraph(caption, S["caption"])]


def steps(items: list[str]) -> ListFlowable:
    return ListFlowable([ListItem(Paragraph(i, S["body"]), leftIndent=14) for i in items],
                        bulletType="1", bulletFontName="Helvetica-Bold", bulletFontSize=10,
                        bulletColor=ACCENT, leftIndent=14)


def bullets(items: list[str]) -> ListFlowable:
    return ListFlowable([ListItem(Paragraph(i, S["body"]), leftIndent=12) for i in items],
                        bulletType="bullet", start="•", bulletColor=ACCENT, leftIndent=12)


def pairs(rows: list[tuple[str, str]], key_w: float = 42 * mm, style: str = "box",
          pad: float = 5) -> Table:
    """A two-column table of a bold name and its explanation."""
    t = Table([[Paragraph(f"<b>{k}</b>", S[style]), Paragraph(v, S[style])] for k, v in rows],
              colWidths=[key_w, TEXT_W - key_w])
    t.setStyle(TableStyle([("LINEBELOW", (0, 0), (-1, -2), 0.4, RULE),
                           ("VALIGN", (0, 0), (-1, -1), "TOP"),
                           ("TOPPADDING", (0, 0), (-1, -1), pad), ("BOTTOMPADDING", (0, 0), (-1, -1), pad)]))
    return t


def grid(header: list[str], rows: list[list[str]], widths: list[float]) -> Table:
    """A table with a shaded header row; cells are Paragraphs so they wrap."""
    data = [[Paragraph(f"<b>{h}</b>", S["cell"]) for h in header]]
    data += [[Paragraph(c, S["cell"]) for c in r] for r in rows]
    t = Table(data, colWidths=widths, repeatRows=1)
    t.setStyle(TableStyle([("BACKGROUND", (0, 0), (-1, 0), HEAD_BG),
                           ("LINEBELOW", (0, 0), (-1, -1), 0.4, RULE),
                           ("VALIGN", (0, 0), (-1, -1), "TOP"),
                           ("TOPPADDING", (0, 0), (-1, -1), 4), ("BOTTOMPADDING", (0, 0), (-1, -1), 4)]))
    return t
