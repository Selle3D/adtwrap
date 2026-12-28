"""Application_Tutorial_Manual.pdf: the text in content.py on the layout in layout.py."""

from __future__ import annotations

import datetime
from pathlib import Path

from reportlab.lib.units import mm
from reportlab.platypus import NextPageTemplate, PageBreak, Paragraph, Spacer

from content import CHAPTERS, GLOSSARY, INTRO, PREREQUISITES, SCENARIO, TITLE, SUBTITLE
from layout import (S, Manual, box, bullets, captured_line, captured_version, contents,
                    pairs, screenshot, steps)


def build_pdf(screens: Path, out: Path, captured: datetime.date | None = None) -> None:
    figure = 0
    story: list = [
        Paragraph(TITLE, S["cover_title"]), Spacer(1, 6 * mm),
        Paragraph(SUBTITLE, S["cover_sub"]), Spacer(1, 4 * mm),
        Paragraph(f"adtwrap {captured_version(screens)}", S["cover_sub"]),
        NextPageTemplate("body"), PageBreak(),
    ]
    story += [Paragraph("Contents", S["toc_title"]), contents(), PageBreak()]

    story += [Paragraph("About this tutorial", S["h1"])]
    story += [Paragraph(p, S["body"]) for p in INTRO]
    story += [Paragraph("The scenario", S["h2"])]
    story += [Paragraph(p, S["body"]) for p in SCENARIO["text"]]
    story += [pairs(SCENARIO["facts"], key_w=45 * mm, pad=4),
              Paragraph("Before you start", S["h2"]), bullets(PREREQUISITES), PageBreak()]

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
            if sec.get("shot"):
                figure += 1
                story += screenshot(screens / f"{sec['shot']}.png", f"Figure {figure}. {sec['caption']}")
            for kind in ("tip", "note", "warn"):
                if sec.get(kind):
                    story += [box(sec[kind], kind), Spacer(1, 6)]
        story.append(PageBreak())

    story += [Paragraph("Glossary", S["h1"]), pairs(GLOSSARY)]

    Manual(out, title=TITLE, subtitle=SUBTITLE, footer="adtwrap tutorial · Contoso scenario",
           cover_lines=["Fictional scenario for training purposes: Contoso Ltd. is not a real company.",
                        captured_line(captured)]).multiBuild(story)
