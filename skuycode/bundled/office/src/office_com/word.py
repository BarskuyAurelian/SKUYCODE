"""Advanced Word COM tools: styles, fields, captions, cross-references, equations,
heading numbering, section page numbering, TOC/TOF, and layout inspection.

WordMCP remains the primary Word content server. This module fills the gaps that
the Word MCP tool surface does not expose: native SEQ/REF fields, OMML equations,
multilevel heading numbering, and section-level page-number control.
"""

from __future__ import annotations

import os
from pathlib import Path
from typing import Any

from fastmcp import FastMCP
from fastmcp.exceptions import ToolError
from lxml import etree

from .com import (
    COM,
    office_color,
    require_text,
    safe_path,
    set_word_doc,
    to_plain,
    word_app,
    word_doc,
)

CM_TO_PT = 28.3464567

WRAP_TYPES = {
    "inline": 7,
    "square": 0,
    "tight": 1,
    "through": 2,
    "none": 3,
    "top_bottom": 4,
    "behind": 5,
    "front": 6,
}

PAGE_NUMBER_STYLES = {
    "arabic": 0,
    "upper_roman": 1,
    "lower_roman": 2,
    "upper_letter": 3,
    "lower_letter": 4,
}

ALIGN = {"left": 0, "center": 1, "right": 2, "justify": 3}
LINE_RULES = {"single": 0, "1.5": 1, "double": 2, "at_least": 3, "exactly": 4, "multiple": 5}

XSL_CANDIDATES = [
    os.environ.get("MML2OMML_XSL", ""),
    r"C:\Program Files\Microsoft Office\root\Office16\MML2OMML.XSL",
    r"C:\Program Files\Microsoft Office\Office16\MML2OMML.XSL",
    r"C:\Program Files (x86)\Microsoft Office\root\Office16\MML2OMML.XSL",
]


def _find_xsl() -> str:
    for candidate in XSL_CANDIDATES:
        if candidate and Path(candidate).exists():
            return candidate
    raise ToolError(
        "MML2OMML.XSL was not found. Set MML2OMML_XSL to the Office MathML "
        "transform shipped with Microsoft Office."
    )


def _latex_to_omml(latex: str) -> tuple[str, str]:
    """Return (OMML fragment, wrapped WordprocessingML paragraph)."""
    try:
        from latex2mathml.converter import convert as latex_to_mathml
    except Exception as exc:  # noqa: BLE001
        raise ToolError("latex2mathml is not installed in the office-com environment.") from exc

    try:
        mathml = latex_to_mathml(latex)
    except Exception as exc:  # noqa: BLE001
        raise ToolError(f"Could not parse LaTeX: {exc}") from exc

    try:
        transform = etree.XSLT(etree.parse(_find_xsl()))
        omml_tree = transform(etree.fromstring(mathml.encode("utf-8")))
    except Exception as exc:  # noqa: BLE001
        raise ToolError(f"Could not convert MathML to OMML: {exc}") from exc

    omml = str(omml_tree)
    # The transform normally emits m:oMathPara. A paragraph wrapper lets Word
    # insert the equation as a native, editable equation object.
    if "<m:oMathPara" in omml:
        wrapped = (
            '<w:p xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" '
            'xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">'
            f"{_inner_omml(omml)}</w:p>"
        )
    else:
        wrapped = (
            '<w:p xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" '
            'xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">'
            f'<m:oMathPara><m:oMath>{_inner_omml(omml)}</m:oMath></m:oMathPara></w:p>'
        )
    return omml, wrapped


def _inner_omml(omml: str) -> str:
    """Strip the XML declaration and any outer oMathPara wrapper."""
    text = omml
    if text.startswith("<?xml"):
        text = text.split("?>", 1)[1]
    start = text.find("<m:oMathPara")
    if start >= 0:
        return text[start:]
    start = text.find("<m:oMath")
    if start >= 0:
        return text[start:]
    return text


def _style_value(style: Any, attr: str, default: Any = None) -> Any:
    try:
        return getattr(style, attr)
    except Exception:  # noqa: BLE001
        return default


def register(mcp: FastMCP) -> None:
    @mcp.tool()
    def word_attach(path: str | None = None, visible: bool | None = None) -> dict:
        """Attach to the active Word document, or open a .docx by path.

        Use this before advanced Word tools. WordMCP should finish its edits
        before this bridge is called; do not run both against the same document
        at the same time.
        """
        resolved = safe_path(path, must_exist=True) if path else None

        def work() -> dict:
            app = word_app(create=True)
            if visible is not None:
                app.Visible = bool(visible)
            if resolved:
                doc = None
                for open_doc in app.Documents:
                    try:
                        if str(open_doc.FullName).lower() == resolved.lower():
                            doc = open_doc
                            break
                    except Exception:  # noqa: BLE001
                        continue
                doc = doc or app.Documents.Open(resolved, ReadOnly=False, AddToRecentFiles=False)
                doc.Activate()
            else:
                if app.Documents.Count == 0:
                    raise ToolError("Word is running but no document is open. Pass a path.")
                doc = app.ActiveDocument
            set_word_doc(doc)
            return {
                "document": str(doc.Name),
                "path": str(doc.FullName) if doc.Path else None,
                "paragraphs": int(doc.Paragraphs.Count),
                "pages": int(doc.ComputeStatistics(2)),
                "words": int(doc.ComputeStatistics(0)),
                "sections": int(doc.Sections.Count),
            }

        return COM.run(work)

    @mcp.tool()
    def word_status() -> dict:
        """Return the attached document's identity and counts."""
        def work() -> dict:
            doc = word_doc()
            return {
                "document": str(doc.Name),
                "path": str(doc.FullName) if doc.Path else None,
                "saved": bool(doc.Saved),
                "paragraphs": int(doc.Paragraphs.Count),
                "pages": int(doc.ComputeStatistics(2)),
                "words": int(doc.ComputeStatistics(0)),
                "characters": int(doc.ComputeStatistics(3)),
                "sections": int(doc.Sections.Count),
                "tables": int(doc.Tables.Count),
                "inline_shapes": int(doc.InlineShapes.Count),
                "floating_shapes": int(doc.Shapes.Count),
                "fields": int(doc.Fields.Count),
                "bookmarks": int(doc.Bookmarks.Count),
            }

        return COM.run(work)

    @mcp.tool()
    def word_save(path: str | None = None) -> dict:
        """Save the attached document, optionally as a new .docx."""
        resolved = safe_path(path, create_parent=True) if path else None
        if resolved and Path(resolved).suffix.lower() not in {".docx", ".doc", ".rtf", ".pdf"}:
            raise ToolError("Word saves must use .docx, .doc, .rtf, or .pdf.")

        def work() -> dict:
            doc = word_doc()
            if resolved:
                fmt = 16
                suffix = Path(resolved).suffix.lower()
                if suffix == ".pdf":
                    fmt = 17
                elif suffix == ".rtf":
                    fmt = 6
                elif suffix == ".doc":
                    fmt = 0
                doc.SaveAs2(resolved, FileFormat=fmt)
            else:
                doc.Save()
            return {"saved": str(doc.FullName), "name": str(doc.Name)}

        return COM.run(work)

    @mcp.tool()
    def word_close(save: bool = True) -> dict:
        """Close the attached document without quitting Word."""
        def work() -> dict:
            doc = word_doc()
            name = str(doc.Name)
            doc.Close(SaveChanges=-1 if save else 0)
            set_word_doc(None)
            return {"closed": name, "saved": bool(save)}

        return COM.run(work)

    @mcp.tool()
    def word_set_style(
        style_name: str,
        font_name: str | None = None,
        font_size: float | None = None,
        bold: bool | None = None,
        italic: bool | None = None,
        color: str | None = None,
        alignment: str | None = None,
        line_spacing_rule: str | None = None,
        line_spacing_pt: float | None = None,
        space_before_pt: float | None = None,
        space_after_pt: float | None = None,
        first_line_indent_cm: float | None = None,
        left_indent_cm: float | None = None,
        right_indent_cm: float | None = None,
        keep_with_next: bool | None = None,
        page_break_before: bool | None = None,
    ) -> dict:
        """Modify a named Word style (e.g. Normal, Heading 1, Caption).

        line_spacing_rule: single|1.5|double|at_least|exactly|multiple.
        """
        def work() -> dict:
            doc = word_doc()
            try:
                style = doc.Styles(style_name)
            except Exception as exc:  # noqa: BLE001
                raise ToolError(f"Style '{style_name}' not found.") from exc
            font = style.Font
            para = style.ParagraphFormat
            if font_name:
                font.Name = font_name
            if font_size is not None:
                font.Size = float(font_size)
            if bold is not None:
                font.Bold = -1 if bold else 0
            if italic is not None:
                font.Italic = -1 if italic else 0
            if color:
                font.Color = office_color(color)
            if alignment:
                key = alignment.lower()
                if key not in ALIGN:
                    raise ToolError(f"alignment must be one of {sorted(ALIGN)}")
                para.Alignment = ALIGN[key]
            if line_spacing_rule:
                key = line_spacing_rule.lower()
                if key not in LINE_RULES:
                    raise ToolError(f"line_spacing_rule must be one of {sorted(LINE_RULES)}")
                para.LineSpacingRule = LINE_RULES[key]
            if line_spacing_pt is not None:
                para.LineSpacing = float(line_spacing_pt)
            if space_before_pt is not None:
                para.SpaceBefore = float(space_before_pt)
            if space_after_pt is not None:
                para.SpaceAfter = float(space_after_pt)
            if first_line_indent_cm is not None:
                para.FirstLineIndent = float(first_line_indent_cm) * CM_TO_PT
            if left_indent_cm is not None:
                para.LeftIndent = float(left_indent_cm) * CM_TO_PT
            if right_indent_cm is not None:
                para.RightIndent = float(right_indent_cm) * CM_TO_PT
            if keep_with_next is not None:
                para.KeepWithNext = -1 if keep_with_next else 0
            if page_break_before is not None:
                para.PageBreakBefore = -1 if page_break_before else 0
            return {"style": style_name, "updated": True}

        return COM.run(work)

    @mcp.tool()
    def word_get_style(style_name: str) -> dict:
        """Read the effective font and paragraph values of a style."""
        def work() -> dict:
            doc = word_doc()
            try:
                style = doc.Styles(style_name)
            except Exception as exc:  # noqa: BLE001
                raise ToolError(f"Style '{style_name}' not found.") from exc
            font = style.Font
            para = style.ParagraphFormat
            return {
                "style": style_name,
                "in_use": bool(style.InUse),
                "font": {
                    "name": _style_value(font, "Name"),
                    "size": _style_value(font, "Size"),
                    "bold": int(_style_value(font, "Bold", 0) or 0),
                    "italic": int(_style_value(font, "Italic", 0) or 0),
                    "color": _style_value(font, "Color"),
                },
                "paragraph": {
                    "alignment": _style_value(para, "Alignment"),
                    "line_spacing_rule": _style_value(para, "LineSpacingRule"),
                    "line_spacing": _style_value(para, "LineSpacing"),
                    "space_before": _style_value(para, "SpaceBefore"),
                    "space_after": _style_value(para, "SpaceAfter"),
                    "first_line_indent": _style_value(para, "FirstLineIndent"),
                    "left_indent": _style_value(para, "LeftIndent"),
                    "right_indent": _style_value(para, "RightIndent"),
                    "keep_with_next": int(_style_value(para, "KeepWithNext", 0) or 0),
                },
            }

        return COM.run(work)

    @mcp.tool()
    def word_insert_caption(
        label: str = "Figure",
        text: str = "",
        position: str = "below",
        at_cursor: bool = True,
    ) -> dict:
        """Insert a native Word caption with a SEQ field. label: Figure|Table|Equation|Tabel|Gambar|Rumus."""
        require_text(label, "label", max_len=60)
        key = position.lower()
        if key not in {"above", "below"}:
            raise ToolError("position must be 'above' or 'below'.")
        if not at_cursor:
            raise ToolError("Only at_cursor=true is supported; position the cursor first.")

        def work() -> dict:
            app = word_app(create=True)
            doc = word_doc()
            # Ensure caption label exists in Word
            existing = [str(l.Name).lower() for l in app.CaptionLabels]
            if label.lower() not in existing:
                try:
                    app.CaptionLabels.Add(label)
                except Exception:
                    pass
            selection = app.Selection
            selection.Collapse(1)  # wdCollapseStart
            selection.InsertCaption(
                Label=label,
                Title=text,
                Position=1 if key == "below" else 0,
                ExcludeLabel=False,
            )
            paragraph = selection.Paragraphs(1)
            return {
                "caption": str(paragraph.Range.Text).strip(),
                "label": label,
            }

        return COM.run(work)

    @mcp.tool()
    def word_caption_after_shape(shape_index: int, label: str = "Figure", text: str = "") -> dict:
        """Insert a caption paragraph immediately after an inline shape."""
        def work() -> dict:
            app = word_app(create=True)
            doc = word_doc()
            try:
                shape = doc.InlineShapes(int(shape_index))
            except Exception as exc:  # noqa: BLE001
                raise ToolError(f"Inline shape {shape_index} not found.") from exc
            rng = shape.Range
            rng.Collapse(0)  # wdCollapseEnd
            rng.InsertParagraphAfter()
            rng.Collapse(0)
            app.Selection.SetRange(rng.Start, rng.End)
            app.Selection.InsertCaption(Label=label, Title=text, Position=1, ExcludeLabel=False)
            return {"shape": int(shape_index), "caption": str(app.Selection.Paragraphs(1).Range.Text).strip()}

        return COM.run(work)

    @mcp.tool()
    def word_add_bookmark_at_caption(caption_index: int, bookmark_name: str) -> dict:
        """Wrap a caption paragraph in a bookmark so it can be cross-referenced with REF."""
        require_text(bookmark_name, "bookmark_name", max_len=40)
        if " " in bookmark_name:
            raise ToolError("Word bookmark names cannot contain spaces.")

        def work() -> dict:
            doc = word_doc()
            captions = [
                p
                for p in doc.Paragraphs
                if "caption" in str(p.Style.NameLocal).lower()
            ]
            if caption_index < 1 or caption_index > len(captions):
                raise ToolError(f"Caption index must be 1..{len(captions)}.")
            para = captions[caption_index - 1]
            if doc.Bookmarks.Exists(bookmark_name):
                doc.Bookmarks(bookmark_name).Delete()
            doc.Bookmarks.Add(Name=bookmark_name, Range=para.Range)
            return {"bookmark": bookmark_name, "caption": str(para.Range.Text).strip()}

        return COM.run(work)

    @mcp.tool()
    def word_insert_ref(bookmark_name: str, hyperlink: bool = True) -> dict:
        """Insert a live REF cross-reference to a bookmark at the cursor."""
        require_text(bookmark_name, "bookmark_name", max_len=40)

        def work() -> dict:
            app = word_app(create=True)
            doc = word_doc()
            if not doc.Bookmarks.Exists(bookmark_name):
                raise ToolError(f"Bookmark '{bookmark_name}' does not exist.")
            selection = app.Selection
            selection.Collapse(1)
            code = f"REF {bookmark_name}" + (" \\h" if hyperlink else "")
            field = selection.Fields.Add(
                Range=selection.Range, Type=-1, Text=code, PreserveFormatting=False
            )
            selection.Collapse(0)
            return {"bookmark": bookmark_name, "field": code, "result": str(field.Result.Text)}

        return COM.run(work)

    @mcp.tool()
    def word_insert_toc(
        upper_level: int = 3,
        at: str = "start",
        right_align_pages: bool = True,
        hyperlinks: bool = True,
    ) -> dict:
        """Insert a native Table of Contents built from Heading 1..N. at: start|end|cursor."""
        def work() -> dict:
            doc = word_doc()
            if at == "start":
                rng = doc.Range(0, 0)
            elif at == "end":
                rng = doc.Range(doc.Content.End - 1, doc.Content.End - 1)
            elif at == "cursor":
                rng = word_app(create=True).Selection.Range
            else:
                raise ToolError("at must be start|end|cursor.")
            toc = doc.TablesOfContents.Add(
                Range=rng,
                UseHeadingStyles=True,
                UpperHeadingLevel=1,
                LowerHeadingLevel=int(upper_level),
                UseFields=False,
                RightAlignPageNumbers=bool(right_align_pages),
                IncludePageNumbers=True,
                UseHyperlinks=bool(hyperlinks),
                UseOutlineLevels=True,
            )
            toc.Update()
            return {"toc_index": int(toc.Index), "entries": int(toc.Range.Paragraphs.Count)}

        return COM.run(work)

    @mcp.tool()
    def word_insert_list_of(label: str = "Figure", at: str = "end", include_label: bool = True) -> dict:
        """Insert a native list of figures/tables/equations. label: Figure|Table|Equation."""
        def work() -> dict:
            doc = word_doc()
            if at == "start":
                rng = doc.Range(0, 0)
            elif at == "end":
                rng = doc.Range(doc.Content.End - 1, doc.Content.End - 1)
            elif at == "cursor":
                rng = word_app(create=True).Selection.Range
            else:
                raise ToolError("at must be start|end|cursor.")
            tof = doc.TablesOfFigures.Add(
                Range=rng,
                Caption=label,
                IncludeLabel=bool(include_label),
                RightAlignPageNumbers=True,
                UseHeadingStyles=False,
                UseFields=True,
            )
            tof.Update()
            return {"label": label, "index": int(tof.Index), "entries": int(tof.Range.Paragraphs.Count)}

        return COM.run(work)

    @mcp.tool()
    def word_insert_equation(latex: str, numbered: bool = True, align: str = "center") -> dict:
        """Insert a native Word equation from LaTeX (OMML, editable in Word).

        Example: latex='\\frac{-b \\pm \\sqrt{b^2-4ac}}{2a}'
        """
        require_text(latex, "latex", max_len=20_000)

        def work() -> dict:
            app = word_app(create=True)
            doc = word_doc()
            selection = app.Selection
            selection.Collapse(0)
            
            # Type latex and convert to native 2D equation via Word OMaths
            selection.TypeText(latex)
            try:
                selection.OMaths.Add(selection.Range)
                selection.OMaths.BuildUp()
            except Exception:
                pass

            if numbered:
                selection.Collapse(0)
                selection.TypeText("\t(")
                selection.Fields.Add(
                    Range=selection.Range,
                    Type=-1,
                    Text="SEQ Equation \\* ARABIC",
                    PreserveFormatting=False,
                )
                selection.Collapse(0)
                selection.TypeText(")")

            return {
                "inserted": True,
                "numbered": bool(numbered),
                "omaths": int(doc.OMaths.Count),
                "fields": int(doc.Fields.Count),
            }

        return COM.run(work)

    @mcp.tool()
    def word_apply_heading_numbering(
        level1_format: str = "BAB %1",
        level2_format: str = "%1.%2",
        level3_format: str = "%1.%2.%3",
        level4_format: str = "%1.%2.%3.%4",
        level1_style: str = "upper_roman",
        start_at: int = 1,
    ) -> dict:
        """Create a multilevel list linked to Heading 1..4, then apply it to headings.

        Default produces BAB I, 1.1, 1.1.1, 1.1.1.1 and updates automatically
        when headings are added or moved.
        """
        if level1_style.lower() not in PAGE_NUMBER_STYLES:
            raise ToolError("level1_style must be arabic|upper_roman|lower_roman|upper_letter|lower_letter")

        def work() -> dict:
            app = word_app(create=True)
            doc = word_doc()
            gallery = app.ListGalleries(3)  # wdOutlineNumberGallery
            template = gallery.ListTemplates(1)
            formats = [level1_format, level2_format, level3_format, level4_format]
            for idx, fmt in enumerate(formats, start=1):
                level = template.ListLevels(idx)
                level.NumberFormat = fmt
                if idx == 1:
                    level.NumberStyle = PAGE_NUMBER_STYLES[level1_style.lower()]
                    level.StartAt = int(start_at)
                else:
                    level.NumberStyle = 0
                level.LinkedStyle = f"Heading {idx}"

            # Apply the template to every heading paragraph
            for para in doc.Paragraphs:
                try:
                    name = str(para.Style.NameLocal)
                except Exception:
                    continue
                if name in {f"Heading {i}" for i in range(1, 5)}:
                    try:
                        para.Range.ListFormat.ApplyListTemplateWithLevel(
                            ListTemplate=template,
                            ContinuePreviousList=True,
                            DefaultListBehavior=1,
                        )
                    except Exception:
                        pass
            return {
                "levels": formats,
                "style": level1_style,
                "applied_to_headings": True,
            }

        return COM.run(work)

    @mcp.tool()
    def word_set_page_numbering(
        section: int = 1,
        style: str = "arabic",
        start: int = 1,
        restart: bool = True,
        position: str = "footer",
        alignment: str = "center",
    ) -> dict:
        """Set a section's page-number field and numbering style (Roman/Arabic).

        This clears the chosen header/footer region. Set header/footer text first,
        then call this last if the page number must coexist with other content.
        """
        key = style.lower()
        if key not in PAGE_NUMBER_STYLES:
            raise ToolError(f"style must be one of {sorted(PAGE_NUMBER_STYLES)}")
        if position.lower() not in {"header", "footer"}:
            raise ToolError("position must be header|footer.")
        if alignment.lower() not in ALIGN:
            raise ToolError(f"alignment must be one of {sorted(ALIGN)}")

        def work() -> dict:
            doc = word_doc()
            try:
                sec = doc.Sections(int(section))
            except Exception as exc:  # noqa: BLE001
                raise ToolError(f"Section {section} not found. Document has {doc.Sections.Count}.") from exc
            region = sec.Headers(1) if position.lower() == "header" else sec.Footers(1)
            region.LinkToPrevious = False
            region.Range.Text = ""
            region.Range.ParagraphFormat.Alignment = ALIGN[alignment.lower()]
            region.Range.Fields.Add(Range=region.Range, Type=-1, Text="PAGE", PreserveFormatting=False)
            region.PageNumbers.NumberStyle = PAGE_NUMBER_STYLES[key]
            region.PageNumbers.RestartNumberingAtSection = bool(restart)
            if restart:
                region.PageNumbers.StartingNumber = int(start)
            return {
                "section": int(section),
                "style": key,
                "start": int(start),
                "position": position.lower(),
                "text": str(region.Range.Text).strip(),
            }

        return COM.run(work)

    @mcp.tool()
    def word_set_header_footer(
        section: int = 1,
        header: str | None = None,
        footer: str | None = None,
        link_to_previous: bool = False,
        different_first_page: bool | None = None,
        first_page_header: str | None = None,
        first_page_footer: str | None = None,
        odd_even_pages: bool | None = None,
    ) -> dict:
        """Set header/footer text for a section, including first-page variants."""
        def work() -> dict:
            doc = word_doc()
            try:
                sec = doc.Sections(int(section))
            except Exception as exc:  # noqa: BLE001
                raise ToolError(f"Section {section} not found.") from exc
            if different_first_page is not None:
                sec.PageSetup.DifferentFirstPageHeaderFooter = bool(different_first_page)
            if odd_even_pages is not None:
                sec.PageSetup.OddAndEvenPagesHeaderFooter = bool(odd_even_pages)
            for region, text in ((sec.Headers(1), header), (sec.Footers(1), footer)):
                if text is not None:
                    region.LinkToPrevious = bool(link_to_previous)
                    region.Range.Text = text
            if first_page_header is not None:
                sec.Headers(2).Range.Text = first_page_header
            if first_page_footer is not None:
                sec.Footers(2).Range.Text = first_page_footer
            return {
                "section": int(section),
                "header": str(sec.Headers(1).Range.Text).strip(),
                "footer": str(sec.Footers(1).Range.Text).strip(),
                "different_first_page": bool(sec.PageSetup.DifferentFirstPageHeaderFooter),
                "odd_even_pages": bool(sec.PageSetup.OddAndEvenPagesHeaderFooter),
            }

        return COM.run(work)

    @mcp.tool()
    def word_insert_field(field_code: str, at_cursor: bool = True) -> dict:
        """Insert a native Word field by code, e.g. 'PAGE', 'NUMPAGES', 'STYLEREF 1 \\s', 'SEQ Figure \\* ARABIC'."""
        require_text(field_code, "field_code", max_len=500)
        if not at_cursor:
            raise ToolError("Only at_cursor=true is supported.")

        def work() -> dict:
            app = word_app(create=True)
            selection = app.Selection
            selection.Collapse(1)
            field = selection.Fields.Add(
                Range=selection.Range, Type=-1, Text=field_code, PreserveFormatting=False
            )
            selection.Collapse(0)
            return {"field": field_code, "result": str(field.Result.Text)}

        return COM.run(work)

    @mcp.tool()
    def word_update_fields() -> dict:
        """Update all fields, TOCs, TOFs, TOTs, then repaginate."""
        def work() -> dict:
            doc = word_doc()
            doc.Fields.Update()
            for collection in (doc.TablesOfContents, doc.TablesOfFigures):
                for item in collection:
                    item.Update()
            doc.Repaginate()
            return {
                "fields": int(doc.Fields.Count),
                "tocs": int(doc.TablesOfContents.Count),
                "tables_of_figures": int(doc.TablesOfFigures.Count),
                "pages": int(doc.ComputeStatistics(2)),
            }

        return COM.run(work)

    @mcp.tool()
    def word_list_fields() -> dict:
        """List every field with type, code, and cached result."""
        def work() -> dict:
            doc = word_doc()
            fields = []
            for field in doc.Fields:
                try:
                    fields.append(
                        {
                            "type": int(field.Type),
                            "code": str(field.Code.Text).strip(),
                            "result": str(field.Result.Text).strip()[:300],
                        }
                    )
                except Exception:  # noqa: BLE001
                    continue
            return {"count": len(fields), "fields": fields}

        return COM.run(work)

    @mcp.tool()
    def word_get_captions() -> dict:
        """List caption paragraphs (Figure/Table/Equation) with their text and number fields."""
        def work() -> dict:
            doc = word_doc()
            captions = []
            for idx, para in enumerate(doc.Paragraphs, start=1):
                try:
                    style = str(para.Style.NameLocal).lower()
                except Exception:  # noqa: BLE001
                    continue
                if "caption" not in style:
                    continue
                fields = []
                try:
                    for field in para.Range.Fields:
                        fields.append({"code": str(field.Code.Text).strip(), "result": str(field.Result.Text).strip()})
                except Exception:  # noqa: BLE001
                    pass
                captions.append({"paragraph": idx, "text": str(para.Range.Text).strip(), "fields": fields})
            return {"count": len(captions), "captions": captions}

        return COM.run(work)

    @mcp.tool()
    def word_set_table_header_repeat(table_index: int, repeat: bool = True) -> dict:
        """Repeat the first row of a table on every page."""
        def work() -> dict:
            doc = word_doc()
            try:
                table = doc.Tables(int(table_index))
            except Exception as exc:  # noqa: BLE001
                raise ToolError(f"Table {table_index} not found.") from exc
            table.Rows(1).HeadingFormat = -1 if repeat else 0
            return {"table": int(table_index), "repeat_header": bool(repeat), "rows": int(table.Rows.Count)}

        return COM.run(work)

    @mcp.tool()
    def word_set_table_autofit(table_index: int, behavior: str = "window") -> dict:
        """AutoFit a table: content|window|fixed."""
        key = behavior.lower()
        if key not in {"content", "window", "fixed"}:
            raise ToolError("behavior must be content|window|fixed.")
        value = {"fixed": 0, "content": 1, "window": 2}[key]

        def work() -> dict:
            doc = word_doc()
            try:
                table = doc.Tables(int(table_index))
            except Exception as exc:  # noqa: BLE001
                raise ToolError(f"Table {table_index} not found.") from exc
            table.AutoFitBehavior(value)
            return {"table": int(table_index), "behavior": key}

        return COM.run(work)

    @mcp.tool()
    def word_set_image_layout(
        shape_index: int,
        wrap: str = "inline",
        width_cm: float | None = None,
        height_cm: float | None = None,
        lock_aspect_ratio: bool = True,
        alignment: str = "center",
        left_cm: float | None = None,
        top_cm: float | None = None,
    ) -> dict:
        """Resize and position an inline image, optionally converting to a floating wrap."""
        key = wrap.lower()
        if key not in WRAP_TYPES:
            raise ToolError(f"wrap must be one of {sorted(WRAP_TYPES)}.")
        if alignment.lower() not in ALIGN:
            raise ToolError(f"alignment must be one of {sorted(ALIGN)}.")

        def work() -> dict:
            app = word_app(create=True)
            doc = word_doc()
            try:
                inline = doc.InlineShapes(int(shape_index))
            except Exception as exc:  # noqa: BLE001
                raise ToolError(f"Inline shape {shape_index} not found.") from exc
            if lock_aspect_ratio:
                inline.LockAspectRatio = -1
            if width_cm is not None:
                inline.Width = float(width_cm) * CM_TO_PT
            if height_cm is not None:
                inline.Height = float(height_cm) * CM_TO_PT
            if key != "inline":
                shape = inline.ConvertToShape()
                shape.WrapFormat.Type = WRAP_TYPES[key]
                shape.RelativeHorizontalPosition = 0  # margin
                shape.RelativeVerticalPosition = 0  # paragraph
                shape.LockAnchor = -1
                if left_cm is not None:
                    shape.Left = float(left_cm) * CM_TO_PT
                if top_cm is not None:
                    shape.Top = float(top_cm) * CM_TO_PT
                return {
                    "shape": int(shape.Id),
                    "wrap": key,
                    "width_pt": float(shape.Width),
                    "height_pt": float(shape.Height),
                    "floating": True,
                }
            # Inline images follow paragraph alignment.
            paragraph = inline.Range.Paragraphs(1)
            paragraph.Alignment = ALIGN[alignment.lower()]
            return {
                "shape": int(shape_index),
                "wrap": "inline",
                "width_pt": float(inline.Width),
                "height_pt": float(inline.Height),
                "floating": False,
            }

        return COM.run(work)

    @mcp.tool()
    def word_get_layout_report() -> dict:
        """Return a structured validation report: sections, margins, headers, page
        numbering, styles in use, captions, fields, tables, and images.
        """
        def work() -> dict:
            doc = word_doc()
            sections = []
            for sec in doc.Sections:
                ps = sec.PageSetup
                sections.append(
                    {
                        "index": int(sec.Index),
                        "page_width_cm": round(float(ps.PageWidth) / CM_TO_PT, 2),
                        "page_height_cm": round(float(ps.PageHeight) / CM_TO_PT, 2),
                        "orientation": int(ps.Orientation),
                        "paper_size": int(ps.PaperSize),
                        "margins_cm": {
                            "top": round(float(ps.TopMargin) / CM_TO_PT, 2),
                            "bottom": round(float(ps.BottomMargin) / CM_TO_PT, 2),
                            "left": round(float(ps.LeftMargin) / CM_TO_PT, 2),
                            "right": round(float(ps.RightMargin) / CM_TO_PT, 2),
                            "header": round(float(ps.HeaderDistance) / CM_TO_PT, 2),
                            "footer": round(float(ps.FooterDistance) / CM_TO_PT, 2),
                            "gutter": round(float(ps.Gutter) / CM_TO_PT, 2),
                        },
                        "different_first_page": bool(ps.DifferentFirstPageHeaderFooter),
                        "odd_even_pages": bool(ps.OddAndEvenPagesHeaderFooter),
                        "header": str(sec.Headers(1).Range.Text).strip(),
                        "footer": str(sec.Footers(1).Range.Text).strip(),
                        "header_linked": bool(sec.Headers(1).LinkToPrevious),
                        "footer_linked": bool(sec.Footers(1).LinkToPrevious),
                        "page_number_style": int(sec.Footers(1).PageNumbers.NumberStyle),
                        "page_number_restart": bool(sec.Footers(1).PageNumbers.RestartNumberingAtSection),
                        "page_number_start": int(sec.Footers(1).PageNumbers.StartingNumber),
                    }
                )

            styles = []
            for style in doc.Styles:
                try:
                    if not style.InUse:
                        continue
                    if int(style.Type) not in (1, 2):  # paragraph or character
                        continue
                    font = style.Font
                    para = style.ParagraphFormat
                    styles.append(
                        {
                            "name": str(style.NameLocal),
                            "type": int(style.Type),
                            "font": _style_value(font, "Name"),
                            "size": _style_value(font, "Size"),
                            "bold": int(_style_value(font, "Bold", 0) or 0),
                            "italic": int(_style_value(font, "Italic", 0) or 0),
                            "alignment": _style_value(para, "Alignment"),
                            "line_spacing_rule": _style_value(para, "LineSpacingRule"),
                            "line_spacing": _style_value(para, "LineSpacing"),
                            "space_before": _style_value(para, "SpaceBefore"),
                            "space_after": _style_value(para, "SpaceAfter"),
                            "first_line_indent_cm": round(float(_style_value(para, "FirstLineIndent", 0) or 0) / CM_TO_PT, 2),
                            "left_indent_cm": round(float(_style_value(para, "LeftIndent", 0) or 0) / CM_TO_PT, 2),
                        }
                    )
                except Exception:  # noqa: BLE001
                    continue

            captions = []
            for para in doc.Paragraphs:
                try:
                    if "caption" in str(para.Style.NameLocal).lower():
                        captions.append(str(para.Range.Text).strip())
                except Exception:  # noqa: BLE001
                    continue

            return {
                "document": str(doc.Name),
                "path": str(doc.FullName) if doc.Path else None,
                "counts": {
                    "pages": int(doc.ComputeStatistics(2)),
                    "words": int(doc.ComputeStatistics(0)),
                    "paragraphs": int(doc.Paragraphs.Count),
                    "sections": int(doc.Sections.Count),
                    "tables": int(doc.Tables.Count),
                    "inline_shapes": int(doc.InlineShapes.Count),
                    "floating_shapes": int(doc.Shapes.Count),
                    "fields": int(doc.Fields.Count),
                    "bookmarks": int(doc.Bookmarks.Count),
                    "tocs": int(doc.TablesOfContents.Count),
                    "tables_of_figures": int(doc.TablesOfFigures.Count),
                    "captions": len(captions),
                },
                "sections": sections,
                "styles_in_use": styles,
                "captions": captions,
            }

        return COM.run(work)
