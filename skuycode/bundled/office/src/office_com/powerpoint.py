"""PowerPoint COM tools: slides, text, shapes, images, tables, charts, notes, export."""

from __future__ import annotations

from pathlib import Path
from typing import Any

from fastmcp import FastMCP
from fastmcp.exceptions import ToolError

from .com import (
    COM,
    office_color,
    ppt_app,
    ppt_pres,
    require_text,
    safe_path,
    set_ppt_pres,
    to_plain,
)

LAYOUTS = {
    "title": 1,
    "title_content": 2,
    "two_content": 3,
    "title_only": 11,
    "blank": 12,
}

CHART_TYPES = {
    "column": 51,
    "column_stacked": 52,
    "bar": 57,
    "line": 4,
    "line_markers": 65,
    "pie": 5,
    "doughnut": -4120,
    "area": 1,
    "scatter": -4169,
    "radar": -4151,
}

SHAPES = {
    "rectangle": 1,
    "rounded_rectangle": 5,
    "oval": 9,
    "triangle": 7,
    "diamond": 4,
    "right_arrow": 33,
    "left_arrow": 34,
    "up_arrow": 35,
    "down_arrow": 36,
    "chevron": 52,
    "pentagon": 51,
    "hexagon": 10,
    "star": 12,
    "cloud": 176,
    "heart": 21,
    "line": 20,
}

ALIGN = {"left": 1, "center": 2, "right": 3, "justify": 4}
ANCHOR = {"top": 1, "middle": 3, "bottom": 4}
TRANSITIONS = {"none": 0, "cut": 257, "fade": 1793}


def _slide(pres: Any, index: int) -> Any:
    try:
        return pres.Slides.Item(int(index))
    except Exception as exc:  # noqa: BLE001
        raise ToolError(
            f"Slide {index} not found. Presentation has {pres.Slides.Count} slide(s)."
        ) from exc


def _shape(slide: Any, shape: str | int) -> Any:
    try:
        if isinstance(shape, int) or str(shape).isdigit():
            return slide.Shapes.Item(int(shape))
        return slide.Shapes.Item(str(shape))
    except Exception as exc:  # noqa: BLE001
        names = [str(s.Name) for s in slide.Shapes]
        raise ToolError(f"Shape '{shape}' not found. Shapes: {names}") from exc


def _placeholders(slide: Any) -> list[Any]:
    return [slide.Shapes.Placeholders(i) for i in range(1, slide.Shapes.Placeholders.Count + 1)]


def _set_text(shape: Any, text: str) -> None:
    if not shape.HasTextFrame:
        raise ToolError(f"Shape '{shape.Name}' has no text frame.")
    shape.TextFrame.TextRange.Text = text


def _format_text_range(
    tr: Any,
    *,
    font_name: str | None = None,
    font_size: float | None = None,
    bold: bool | None = None,
    italic: bool | None = None,
    color: str | None = None,
    align: str | None = None,
    line_spacing: float | None = None,
    space_after: float | None = None,
) -> None:
    if font_name:
        tr.Font.Name = font_name
    if font_size is not None:
        tr.Font.Size = float(font_size)
    if bold is not None:
        tr.Font.Bold = -1 if bold else 0
    if italic is not None:
        tr.Font.Italic = -1 if italic else 0
    if color:
        tr.Font.Color.RGB = office_color(color)
    if align:
        key = align.lower()
        if key not in ALIGN:
            raise ToolError(f"align must be one of {sorted(ALIGN)}")
        tr.ParagraphFormat.Alignment = ALIGN[key]
    if line_spacing is not None:
        tr.ParagraphFormat.LineSpacing = float(line_spacing)
    if space_after is not None:
        tr.ParagraphFormat.SpaceAfter = float(space_after)


def register(mcp: FastMCP) -> None:
    @mcp.tool()
    def ppt_open(path: str, visible: bool = True) -> dict:
        """Open an existing .pptx presentation."""
        resolved = safe_path(path, must_exist=True)

        def work() -> dict:
            app = ppt_app(create=True, visible=visible)
            pres = app.Presentations.Open(resolved, ReadOnly=False, Untitled=False, WithWindow=True)
            set_ppt_pres(pres)
            return {
                "presentation": str(pres.Name),
                "path": str(pres.FullName),
                "slides": int(pres.Slides.Count),
                "width_pt": float(pres.PageSetup.SlideWidth),
                "height_pt": float(pres.PageSetup.SlideHeight),
            }

        return COM.run(work)

    @mcp.tool()
    def ppt_create(
        path: str | None = None,
        width_inches: float = 13.333,
        height_inches: float = 7.5,
        visible: bool = True,
        overwrite: bool = False,
    ) -> dict:
        """Create a blank presentation, optionally saving it as .pptx."""
        resolved = safe_path(path, create_parent=True) if path else None
        if resolved and Path(resolved).exists() and not overwrite:
            raise ToolError(f"File already exists: {resolved}. Pass overwrite=true to replace it.")
        if resolved and Path(resolved).suffix.lower() != ".pptx":
            raise ToolError("Presentations must be saved as .pptx.")

        def work() -> dict:
            app = ppt_app(create=True, visible=visible)
            pres = app.Presentations.Add()
            pres.PageSetup.SlideWidth = float(width_inches) * 72
            pres.PageSetup.SlideHeight = float(height_inches) * 72
            set_ppt_pres(pres)
            if resolved:
                pres.SaveAs(resolved)
            return {
                "presentation": str(pres.Name),
                "path": str(pres.FullName) if pres.Path else None,
                "slides": int(pres.Slides.Count),
                "width_pt": float(pres.PageSetup.SlideWidth),
                "height_pt": float(pres.PageSetup.SlideHeight),
            }

        return COM.run(work)

    @mcp.tool()
    def ppt_status() -> dict:
        """Return presentation state, slide count, and slide size."""
        def work() -> dict:
            app = ppt_app(create=False)
            pres = app.ActivePresentation
            set_ppt_pres(pres)
            return {
                "presentation": str(pres.Name),
                "path": str(pres.FullName) if pres.Path else None,
                "slides": int(pres.Slides.Count),
                "width_pt": float(pres.PageSetup.SlideWidth),
                "height_pt": float(pres.PageSetup.SlideHeight),
                "visible": bool(app.Visible),
            }

        return COM.run(work)

    @mcp.tool()
    def ppt_list_slides() -> dict:
        """List slides with layout, title, shape count, and notes preview."""
        def work() -> dict:
            pres = ppt_pres()
            slides = []
            for slide in pres.Slides:
                title = ""
                try:
                    if slide.Shapes.Title is not None:
                        title = str(slide.Shapes.Title.TextFrame.TextRange.Text)
                except Exception:  # noqa: BLE001
                    pass
                notes = ""
                try:
                    notes = str(slide.NotesPage.Shapes.Placeholders(2).TextFrame.TextRange.Text)
                except Exception:  # noqa: BLE001
                    pass
                slides.append(
                    {
                        "index": int(slide.SlideIndex),
                        "layout": int(slide.Layout),
                        "title": title,
                        "shapes": int(slide.Shapes.Count),
                        "notes": notes[:300],
                    }
                )
            return {"presentation": str(pres.Name), "slides": slides}

        return COM.run(work)

    @mcp.tool()
    def ppt_add_slide(
        layout: str = "title_content",
        title: str | None = None,
        subtitle: str | None = None,
        position: int | None = None,
    ) -> dict:
        """Add a slide. layout: title|title_content|two_content|title_only|blank.

        position is 1-based; omit to append at the end.
        """
        key = layout.lower()
        if key not in LAYOUTS:
            raise ToolError(f"layout must be one of {sorted(LAYOUTS)}")

        def work() -> dict:
            pres = ppt_pres()
            index = int(position) if position else int(pres.Slides.Count) + 1
            slide = pres.Slides.Add(index, LAYOUTS[key])
            placeholders = _placeholders(slide)
            if title is not None and placeholders:
                _set_text(placeholders[0], title)
            if subtitle is not None:
                body = next(
                    (p for p in placeholders[1:] if p.PlaceholderFormat.Type in (2, 3, 4)),
                    placeholders[1] if len(placeholders) > 1 else None,
                )
                if body is None:
                    raise ToolError("This layout has no body placeholder. Use ppt_add_textbox instead.")
                _set_text(body, subtitle)
            return {"slide": int(slide.SlideIndex), "layout": key, "shapes": int(slide.Shapes.Count)}

        return COM.run(work)

    @mcp.tool()
    def ppt_set_text(slide_index: int, shape: str | int, text: str) -> dict:
        """Replace the text of a placeholder or named shape."""
        def work() -> dict:
            slide = _slide(ppt_pres(), slide_index)
            target = _shape(slide, shape)
            _set_text(target, text)
            return {"slide": int(slide.SlideIndex), "shape": str(target.Name), "text": text[:300]}

        return COM.run(work)

    @mcp.tool()
    def ppt_add_textbox(
        slide_index: int,
        text: str,
        left: float = 60,
        top: float = 120,
        width: float = 600,
        height: float = 80,
        font_name: str = "Arial",
        font_size: float = 20,
        bold: bool = False,
        color: str = "#1F2937",
        align: str = "left",
        anchor: str = "top",
        line_spacing: float | None = None,
    ) -> dict:
        """Add a positioned textbox. Coordinates are points (72 pt = 1 inch)."""
        require_text(text, "text")

        def work() -> dict:
            slide = _slide(ppt_pres(), slide_index)
            shape = slide.Shapes.AddTextbox(1, float(left), float(top), float(width), float(height))
            shape.TextFrame.WordWrap = True
            shape.TextFrame.VerticalAnchor = ANCHOR.get(anchor.lower(), 1)
            tr = shape.TextFrame.TextRange
            tr.Text = text
            _format_text_range(
                tr,
                font_name=font_name,
                font_size=font_size,
                bold=bold,
                color=color,
                align=align,
                line_spacing=line_spacing,
            )
            return {"slide": int(slide.SlideIndex), "shape": str(shape.Name), "shape_id": int(shape.Id)}

        return COM.run(work)

    @mcp.tool()
    def ppt_format_text(
        slide_index: int,
        shape: str | int,
        font_name: str | None = None,
        font_size: float | None = None,
        bold: bool | None = None,
        italic: bool | None = None,
        color: str | None = None,
        align: str | None = None,
        line_spacing: float | None = None,
        space_after: float | None = None,
    ) -> dict:
        """Format all text in a shape. Colours use '#RRGGBB'."""
        def work() -> dict:
            slide = _slide(ppt_pres(), slide_index)
            target = _shape(slide, shape)
            if not target.HasTextFrame:
                raise ToolError(f"Shape '{target.Name}' has no text frame.")
            _format_text_range(
                target.TextFrame.TextRange,
                font_name=font_name,
                font_size=font_size,
                bold=bold,
                italic=italic,
                color=color,
                align=align,
                line_spacing=line_spacing,
                space_after=space_after,
            )
            return {"slide": int(slide.SlideIndex), "shape": str(target.Name), "formatted": True}

        return COM.run(work)

    @mcp.tool()
    def ppt_add_image(
        slide_index: int,
        path: str,
        left: float = 60,
        top: float = 120,
        width: float | None = None,
        height: float | None = None,
    ) -> dict:
        """Insert a picture. Omit width/height to keep the native aspect ratio."""
        resolved = safe_path(path, must_exist=True)

        def work() -> dict:
            slide = _slide(ppt_pres(), slide_index)
            w = float(width) if width else -1
            h = float(height) if height else -1
            shape = slide.Shapes.AddPicture(resolved, 0, -1, float(left), float(top), w, h)
            return {
                "slide": int(slide.SlideIndex),
                "shape": str(shape.Name),
                "width_pt": float(shape.Width),
                "height_pt": float(shape.Height),
            }

        return COM.run(work)

    @mcp.tool()
    def ppt_add_shape(
        slide_index: int,
        shape_type: str = "rounded_rectangle",
        left: float = 60,
        top: float = 120,
        width: float = 240,
        height: float = 100,
        text: str | None = None,
        fill_color: str | None = "#DBEAFE",
        line_color: str | None = "#2563EB",
        line_width: float = 1.5,
        font_size: float = 18,
        font_color: str = "#1E3A8A",
        bold: bool = True,
    ) -> dict:
        """Add a shape with optional text. Types: rectangle, rounded_rectangle, oval, triangle, diamond, arrows, chevron, pentagon, hexagon, star, cloud, heart, line."""
        key = shape_type.lower()
        if key not in SHAPES:
            raise ToolError(f"shape_type must be one of {sorted(SHAPES)}")

        def work() -> dict:
            slide = _slide(ppt_pres(), slide_index)
            shape = slide.Shapes.AddShape(SHAPES[key], float(left), float(top), float(width), float(height))
            if fill_color:
                shape.Fill.ForeColor.RGB = office_color(fill_color)
            else:
                shape.Fill.Visible = 0
            if line_color:
                shape.Line.ForeColor.RGB = office_color(line_color)
                shape.Line.Weight = float(line_width)
            else:
                shape.Line.Visible = 0
            if text is not None:
                tr = shape.TextFrame.TextRange
                tr.Text = text
                _format_text_range(tr, font_size=font_size, bold=bold, color=font_color, align="center")
                shape.TextFrame.VerticalAnchor = 3
            return {"slide": int(slide.SlideIndex), "shape": str(shape.Name), "type": key}

        return COM.run(work)

    @mcp.tool()
    def ppt_add_table(
        slide_index: int,
        data: list[list[Any]],
        left: float = 60,
        top: float = 120,
        width: float = 800,
        height: float = 300,
        header_fill: str = "#1F4E79",
        header_color: str = "#FFFFFF",
        body_size: float = 14,
        header_size: float = 15,
        band_color: str = "#F2F6FA",
    ) -> dict:
        """Add a table from a 2D array; the first row is treated as the header."""
        if not data or not data[0]:
            raise ToolError("data must be a non-empty 2D array.")
        rows = len(data)
        cols = max(len(r) for r in data)
        if rows * cols > 5_000:
            raise ToolError("Refusing to create a table larger than 5,000 cells.")

        def work() -> dict:
            slide = _slide(ppt_pres(), slide_index)
            shape = slide.Shapes.AddTable(rows, cols, float(left), float(top), float(width), float(height))
            table = shape.Table
            for r in range(1, rows + 1):
                for c in range(1, cols + 1):
                    value = data[r - 1][c - 1] if c <= len(data[r - 1]) else ""
                    cell = table.Cell(r, c)
                    tr = cell.Shape.TextFrame.TextRange
                    tr.Text = "" if value is None else str(value)
                    tr.Font.Size = float(header_size if r == 1 else body_size)
                    tr.Font.Name = "Arial"
                    if r == 1:
                        tr.Font.Bold = -1
                        tr.Font.Color.RGB = office_color(header_color)
                        cell.Shape.Fill.ForeColor.RGB = office_color(header_fill)
                    elif band_color and r % 2 == 0:
                        cell.Shape.Fill.ForeColor.RGB = office_color(band_color)
            return {"slide": int(slide.SlideIndex), "shape": str(shape.Name), "rows": rows, "cols": cols}

        return COM.run(work)

    @mcp.tool()
    def ppt_add_chart(
        slide_index: int,
        categories: list[str],
        series: dict[str, list[float]],
        chart_type: str = "column",
        title: str | None = None,
        left: float = 60,
        top: float = 110,
        width: float = 760,
        height: float = 420,
        has_legend: bool = True,
    ) -> dict:
        """Add a native PowerPoint chart. series maps series name -> numeric values."""
        key = chart_type.lower()
        if key not in CHART_TYPES:
            raise ToolError(f"chart_type must be one of {sorted(CHART_TYPES)}")
        if not categories:
            raise ToolError("categories must not be empty.")
        if not series:
            raise ToolError("series must contain at least one named series.")
        for name, values in series.items():
            if len(values) != len(categories):
                raise ToolError(f"Series '{name}' has {len(values)} values but there are {len(categories)} categories.")

        def work() -> dict:
            slide = _slide(ppt_pres(), slide_index)
            shape = slide.Shapes.AddChart(CHART_TYPES[key], float(left), float(top), float(width), float(height))
            chart = shape.Chart
            cd = chart.ChartData
            wb = cd.Workbook
            try:
                ws = wb.Worksheets(1)
                last_col = len(series) + 1
                last_row = len(categories) + 1

                ws.Cells(1, 1).Value2 = "Category"
                for s_idx, name in enumerate(series.keys(), start=2):
                    ws.Cells(1, s_idx).Value2 = name
                for c_idx, category in enumerate(categories, start=2):
                    ws.Cells(c_idx, 1).Value2 = category
                    for s_idx, values in enumerate(series.values(), start=2):
                        ws.Cells(c_idx, s_idx).Value2 = float(values[c_idx - 2])

                data_rng = ws.Range(ws.Cells(1, 1), ws.Cells(last_row, last_col))
                if ws.ListObjects.Count > 0:
                    try:
                        ws.ListObjects(1).Resize(data_rng)
                    except Exception:
                        pass
                try:
                    chart.SetSourceData(f"='{ws.Name}'!{data_rng.Address}")
                except Exception:
                    pass
            finally:
                try:
                    wb.Close()
                except Exception:
                    pass

            chart.HasTitle = bool(title)
            if title:
                chart.ChartTitle.Text = title
            chart.HasLegend = bool(has_legend)
            return {"slide": int(slide.SlideIndex), "shape": str(shape.Name), "type": key}

        return COM.run(work)

    @mcp.tool()
    def ppt_set_notes(slide_index: int, text: str) -> dict:
        """Set speaker notes for a slide."""
        def work() -> dict:
            slide = _slide(ppt_pres(), slide_index)
            notes = slide.NotesPage.Shapes.Placeholders(2)
            notes.TextFrame.TextRange.Text = text
            return {"slide": int(slide.SlideIndex), "notes_chars": len(text)}

        return COM.run(work)

    @mcp.tool()
    def ppt_set_background(slide_index: int, color: str = "#FFFFFF") -> dict:
        """Set a solid slide background colour."""
        def work() -> dict:
            slide = _slide(ppt_pres(), slide_index)
            slide.FollowMasterBackground = False
            fill = slide.Background.Fill
            fill.Solid()
            fill.ForeColor.RGB = office_color(color)
            return {"slide": int(slide.SlideIndex), "background": color}

        return COM.run(work)

    @mcp.tool()
    def ppt_apply_template(path: str) -> dict:
        """Apply a .potx/.pptx design template to the open presentation."""
        resolved = safe_path(path, must_exist=True)

        def work() -> dict:
            pres = ppt_pres()
            pres.ApplyTemplate(resolved)
            return {"template": resolved, "slides": int(pres.Slides.Count)}

        return COM.run(work)

    @mcp.tool()
    def ppt_set_slide_size(width_inches: float = 13.333, height_inches: float = 7.5) -> dict:
        """Set slide dimensions in inches (16:9 = 13.333 x 7.5)."""
        def work() -> dict:
            pres = ppt_pres()
            pres.PageSetup.SlideWidth = float(width_inches) * 72
            pres.PageSetup.SlideHeight = float(height_inches) * 72
            return {"width_pt": float(pres.PageSetup.SlideWidth), "height_pt": float(pres.PageSetup.SlideHeight)}

        return COM.run(work)

    @mcp.tool()
    def ppt_set_transition(slide_index: int, effect: str = "fade", duration: float = 0.7) -> dict:
        """Set a slide transition. effect: none|cut|fade, or pass an integer effect id as text."""
        key = effect.lower()
        effect_id = TRANSITIONS.get(key)
        if effect_id is None:
            try:
                effect_id = int(key)
            except ValueError as exc:
                raise ToolError("effect must be none|cut|fade or a numeric PpEntryEffect id.") from exc

        def work() -> dict:
            slide = _slide(ppt_pres(), slide_index)
            transition = slide.SlideShowTransition
            transition.EntryEffect = effect_id
            transition.Duration = float(duration)
            return {"slide": int(slide.SlideIndex), "effect": effect_id, "duration": duration}

        return COM.run(work)

    @mcp.tool()
    def ppt_animate_shape(slide_index: int, shape: str | int, effect: str = "fade", order: int = 1) -> dict:
        """Apply a simple entrance animation to a shape (legacy AnimationSettings)."""
        key = effect.lower()
        effect_id = TRANSITIONS.get(key, 1793)

        def work() -> dict:
            slide = _slide(ppt_pres(), slide_index)
            target = _shape(slide, shape)
            settings = target.AnimationSettings
            settings.EntryEffect = effect_id
            settings.AnimationOrder = int(order)
            return {"slide": int(slide.SlideIndex), "shape": str(target.Name), "effect": effect_id}

        return COM.run(work)

    @mcp.tool()
    def ppt_delete_slide(slide_index: int) -> dict:
        """Delete a slide."""
        def work() -> dict:
            pres = ppt_pres()
            slide = _slide(pres, slide_index)
            slide.Delete()
            return {"deleted": int(slide_index), "slides": int(pres.Slides.Count)}

        return COM.run(work)

    @mcp.tool()
    def ppt_duplicate_slide(slide_index: int) -> dict:
        """Duplicate a slide and return the new slide index."""
        def work() -> dict:
            pres = ppt_pres()
            slide = _slide(pres, slide_index)
            duplicate = slide.Duplicate()
            return {"source": int(slide_index), "slide": int(duplicate.SlideIndex)}

        return COM.run(work)

    @mcp.tool()
    def ppt_move_slide(slide_index: int, to_position: int) -> dict:
        """Move a slide to a new 1-based position."""
        def work() -> dict:
            pres = ppt_pres()
            slide = _slide(pres, slide_index)
            slide.MoveTo(int(to_position))
            return {"slide": int(slide.SlideIndex), "slides": int(pres.Slides.Count)}

        return COM.run(work)

    @mcp.tool()
    def ppt_get_info() -> dict:
        """Return presentation counts and per-slide summary."""
        def work() -> dict:
            pres = ppt_pres()
            return {
                "presentation": str(pres.Name),
                "path": str(pres.FullName) if pres.Path else None,
                "slides": int(pres.Slides.Count),
                "width_pt": float(pres.PageSetup.SlideWidth),
                "height_pt": float(pres.PageSetup.SlideHeight),
                "slide_titles": [
                    str(s.Shapes.Title.TextFrame.TextRange.Text) if s.Shapes.Title is not None else ""
                    for s in pres.Slides
                ],
            }

        return COM.run(work)

    @mcp.tool()
    def ppt_save(path: str | None = None) -> dict:
        """Save the presentation, optionally to a new .pptx path."""
        resolved = safe_path(path, create_parent=True) if path else None
        if resolved and Path(resolved).suffix.lower() != ".pptx":
            raise ToolError("PowerPoint saves must use .pptx. Use ppt_export_pdf for PDF.")

        def work() -> dict:
            pres = ppt_pres()
            if resolved:
                pres.SaveAs(resolved)
            else:
                pres.Save()
            return {"saved": str(pres.FullName), "name": str(pres.Name)}

        return COM.run(work)

    @mcp.tool()
    def ppt_export_pdf(path: str) -> dict:
        """Export the presentation to PDF."""
        resolved = safe_path(path, create_parent=True)
        if Path(resolved).suffix.lower() != ".pdf":
            raise ToolError("Export path must end with .pdf.")

        def work() -> dict:
            pres = ppt_pres()
            # 32 is ppSaveAsPDF
            pres.SaveAs(resolved, 32)
            return {"pdf": resolved}

        return COM.run(work)

    @mcp.tool()
    def ppt_close(save: bool = True) -> dict:
        """Close the presentation without quitting PowerPoint."""
        def work() -> dict:
            pres = ppt_pres()
            name = str(pres.Name)
            if save:
                pres.Save()
            pres.Close()
            set_ppt_pres(None)
            return {"closed": name, "saved": bool(save)}

        return COM.run(work)

    @mcp.tool()
    def ppt_quit(force: bool = False) -> dict:
        """Quit the automation PowerPoint instance."""
        def work() -> dict:
            app = ppt_app(create=False)
            try:
                app.Quit()
            except Exception as exc:  # noqa: BLE001
                if not force:
                    raise ToolError(f"PowerPoint did not quit cleanly: {exc}") from exc
            set_ppt_pres(None)
            return {"exited": True}

        return COM.run(work)
