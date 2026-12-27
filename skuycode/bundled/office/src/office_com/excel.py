"""Excel COM tools: workbooks, sheets, data, formulas, formatting, charts, print."""

from __future__ import annotations

import statistics
from datetime import date, datetime
from pathlib import Path
from typing import Any

from fastmcp import FastMCP
from fastmcp.exceptions import ToolError

from .com import (
    COM,
    excel_app,
    excel_book,
    office_color,
    require_text,
    safe_path,
    set_excel_book,
    to_plain,
)

# Excel constants
XL_SRC_RANGE = 1
XL_LIST_OBJECT_HEADERS = 1
XL_CONTINUOUS = 1
XL_THIN = 2
XL_MEDIUM = -4138
XL_THICK = 4

XL_ALIGN = {
    "left": -4131,
    "center": -4108,
    "right": -4152,
    "justify": -4130,
    "general": 1,
}
XL_VALIGN = {"top": -4160, "center": -4108, "bottom": -4107}

CHART_TYPES = {
    "column": 51,
    "column_stacked": 52,
    "bar": 57,
    "bar_stacked": 58,
    "line": 4,
    "line_markers": 65,
    "pie": 5,
    "doughnut": -4120,
    "area": 1,
    "scatter": -4169,
    "radar": -4151,
}

CF_OPERATORS = {
    "between": 1,
    "not_between": 2,
    "equal": 3,
    "not_equal": 4,
    "greater": 5,
    "less": 6,
    "greater_equal": 7,
    "less_equal": 8,
}

VALIDATION_TYPES = {
    "whole": 1,
    "decimal": 2,
    "list": 3,
    "date": 4,
    "time": 5,
    "text_length": 6,
    "custom": 7,
}

PAPER_SIZES = {"a4": 9, "letter": 1, "legal": 5, "a3": 8, "a5": 11}

SAVE_FORMATS = {
    ".xlsx": 51,
    ".xlsm": 52,
    ".xls": 56,
    ".csv": 6,
}


def _sheet(book: Any, name: str | int) -> Any:
    try:
        return book.Worksheets.Item(name)
    except Exception as exc:  # noqa: BLE001
        names = [str(s.Name) for s in book.Worksheets]
        raise ToolError(f"Worksheet '{name}' not found. Available: {names}") from exc


def _used_address(ws: Any) -> str:
    try:
        return str(ws.UsedRange.Address)
    except Exception:  # noqa: BLE001
        return ""


def _normalise_2d(values: Any) -> list[list[Any]]:
    if not isinstance(values, (list, tuple)) or len(values) == 0:
        raise ToolError("values must be a non-empty 2D array (list of rows).")
    if all(not isinstance(row, (list, tuple)) for row in values):
        return [list(values)]
    rows = [list(row) if isinstance(row, (list, tuple)) else [row] for row in values]
    if not rows or not rows[0]:
        raise ToolError("values must contain at least one column.")
    return rows


def _write_values(ws: Any, start_cell: str, values: list[list[Any]]) -> str:
    total = sum(len(row) for row in values)
    if total > 50_000:
        raise ToolError("Refusing to write more than 50,000 cells in one call.")
    start = ws.Range(start_cell)
    for r_idx, row in enumerate(values):
        for c_idx, value in enumerate(row):
            cell = ws.Cells(start.Row + r_idx, start.Column + c_idx)
            if value is None:
                cell.ClearContents()
            elif isinstance(value, str) and value.startswith("="):
                cell.Formula = value
            elif isinstance(value, (datetime, date)):
                cell.Value2 = value
                cell.NumberFormat = "yyyy-mm-dd"
            else:
                cell.Value2 = value
    end_row = start.Row + len(values) - 1
    end_col = start.Column + max(len(row) for row in values) - 1
    return str(ws.Range(ws.Cells(start.Row, start.Column), ws.Cells(end_row, end_col)).Address)


def _read_range(ws: Any, address: str, formulas: bool) -> dict[str, Any]:
    rng = ws.Range(address)
    data = rng.Formula if formulas else rng.Value2
    plain = to_plain(data)
    if not isinstance(plain, list):
        plain = [[plain]]
    elif plain and not isinstance(plain[0], list):
        plain = [plain]
    return {"sheet": str(ws.Name), "range": str(rng.Address), "values": plain}


def register(mcp: FastMCP) -> None:
    @mcp.tool()
    def excel_open(path: str, visible: bool = False) -> dict:
        """Open an existing workbook. Macros are disabled; use .xlsx/.xls/.csv/.xlsb."""
        resolved = safe_path(path, must_exist=True)

        def work() -> dict:
            app = excel_app(create=True, visible=visible)
            book = app.Workbooks.Open(resolved, UpdateLinks=0, ReadOnly=False)
            set_excel_book(book)
            return {
                "workbook": str(book.Name),
                "path": str(book.FullName),
                "sheets": [str(s.Name) for s in book.Worksheets],
                "visible": bool(app.Visible),
            }

        return COM.run(work)

    @mcp.tool()
    def excel_create(
        path: str | None = None,
        sheet_names: list[str] | None = None,
        visible: bool = False,
        overwrite: bool = False,
    ) -> dict:
        """Create a new workbook, optionally saving it immediately as .xlsx."""
        resolved = safe_path(path, create_parent=True) if path else None
        if resolved and Path(resolved).exists() and not overwrite:
            raise ToolError(f"File already exists: {resolved}. Pass overwrite=true to replace it.")
        if resolved and Path(resolved).suffix.lower() not in SAVE_FORMATS:
            raise ToolError("New workbooks must use .xlsx, .xlsm, .xls, or .csv.")

        def work() -> dict:
            app = excel_app(create=True, visible=visible)
            book = app.Workbooks.Add()
            set_excel_book(book)
            wanted = [str(name) for name in (sheet_names or []) if str(name).strip()]
            if wanted:
                first = book.Worksheets.Item(1)
                first.Name = wanted[0]
                for name in wanted[1:]:
                    last = book.Worksheets.Item(book.Worksheets.Count)
                    added = book.Worksheets.Add(None, last)
                    added.Name = name
            if resolved:
                book.SaveAs(resolved, FileFormat=SAVE_FORMATS[Path(resolved).suffix.lower()])
            return {
                "workbook": str(book.Name),
                "path": str(book.FullName) if book.Path else None,
                "sheets": [str(s.Name) for s in book.Worksheets],
            }

        return COM.run(work)

    @mcp.tool()
    def excel_attach() -> dict:
        """Attach to a running Excel instance and its active workbook."""
        def work() -> dict:
            app = excel_app(create=False)
            if app.Workbooks.Count == 0:
                raise ToolError("Excel is running but no workbook is open.")
            book = app.ActiveWorkbook
            set_excel_book(book)
            return {
                "workbook": str(book.Name),
                "path": str(book.FullName) if book.Path else None,
                "sheets": [str(s.Name) for s in book.Worksheets],
            }

        return COM.run(work)

    @mcp.tool()
    def excel_status() -> dict:
        """Return workbook, sheet, selection, and used-range status."""
        def work() -> dict:
            app = excel_app(create=False)
            book = app.ActiveWorkbook
            ws = app.ActiveSheet
            return {
                "workbook": str(book.Name),
                "path": str(book.FullName) if book.Path else None,
                "active_sheet": str(ws.Name),
                "sheets": [str(s.Name) for s in book.Worksheets],
                "used_range": _used_address(ws),
                "charts": int(ws.ChartObjects().Count),
                "tables": int(ws.ListObjects.Count),
                "visible": bool(app.Visible),
            }

        return COM.run(work)

    @mcp.tool()
    def excel_list_sheets() -> dict:
        """List worksheets with visibility, used range, table count, and chart count."""
        def work() -> dict:
            book = excel_book()
            sheets = []
            for ws in book.Worksheets:
                sheets.append(
                    {
                        "name": str(ws.Name),
                        "index": int(ws.Index),
                        "visible": int(ws.Visible),
                        "used_range": _used_address(ws),
                        "tables": int(ws.ListObjects.Count),
                        "charts": int(ws.ChartObjects().Count),
                    }
                )
            return {"workbook": str(book.Name), "sheets": sheets}

        return COM.run(work)

    @mcp.tool()
    def excel_add_sheet(name: str, before: str | None = None) -> dict:
        """Add a worksheet, optionally before an existing sheet."""
        require_text(name, "name", max_len=31)

        def work() -> dict:
            book = excel_book()
            kwargs = {}
            if before:
                kwargs["Before"] = _sheet(book, before)
            ws = book.Worksheets.Add(**kwargs)
            try:
                ws.Name = name
            except Exception as exc:  # noqa: BLE001
                ws.Delete()
                raise ToolError(f"Could not name worksheet '{name}': {exc}") from exc
            return {"name": str(ws.Name), "index": int(ws.Index), "sheets": [str(s.Name) for s in book.Worksheets]}

        return COM.run(work)

    @mcp.tool()
    def excel_rename_sheet(old_name: str, new_name: str) -> dict:
        """Rename a worksheet."""
        require_text(new_name, "new_name", max_len=31)

        def work() -> dict:
            book = excel_book()
            ws = _sheet(book, old_name)
            ws.Name = new_name
            return {"renamed": f"{old_name} -> {new_name}", "sheets": [str(s.Name) for s in book.Worksheets]}

        return COM.run(work)

    @mcp.tool()
    def excel_delete_sheet(name: str) -> dict:
        """Delete a worksheet without prompting."""
        def work() -> dict:
            book = excel_book()
            if book.Worksheets.Count <= 1:
                raise ToolError("Cannot delete the only worksheet in a workbook.")
            ws = _sheet(book, name)
            ws.Delete()
            return {"deleted": name, "sheets": [str(s.Name) for s in book.Worksheets]}

        return COM.run(work)

    @mcp.tool()
    def excel_activate_sheet(name: str) -> dict:
        """Activate a worksheet."""
        def work() -> dict:
            ws = _sheet(excel_book(), name)
            ws.Activate()
            return {"active_sheet": str(ws.Name)}

        return COM.run(work)

    @mcp.tool()
    def excel_write(sheet: str | int, start_cell: str, values: list[list[Any]]) -> dict:
        """Write a 2D array at start_cell. Strings beginning with '=' become formulas.

        Example: excel_write("Data", "A1", [["Name","Score"],["Ani",95],["Budi",88]])
        """
        rows = _normalise_2d(values)

        def work() -> dict:
            ws = _sheet(excel_book(), sheet)
            address = _write_values(ws, start_cell, rows)
            return {"sheet": str(ws.Name), "written": address, "rows": len(rows), "cols": max(len(r) for r in rows)}

        return COM.run(work)

    @mcp.tool()
    def excel_read(sheet: str | int, range_address: str, formulas: bool = False) -> dict:
        """Read a range. Set formulas=true to return formula text instead of values."""
        def work() -> dict:
            ws = _sheet(excel_book(), sheet)
            return _read_range(ws, range_address, formulas)

        return COM.run(work)

    @mcp.tool()
    def excel_set_formula(sheet: str | int, cell: str, formula: str) -> dict:
        """Set one formula, e.g. '=SUM(B2:B10)' or '=IF(C2>=75,"Lulus","Gagal")'."""
        if not formula.startswith("="):
            formula = "=" + formula

        def work() -> dict:
            ws = _sheet(excel_book(), sheet)
            rng = ws.Range(cell)
            rng.Formula = formula
            return {"cell": str(rng.Address), "formula": str(rng.Formula), "value": to_plain(rng.Value2)}

        return COM.run(work)

    @mcp.tool()
    def excel_format(
        sheet: str | int,
        range_address: str,
        font_name: str | None = None,
        font_size: float | None = None,
        bold: bool | None = None,
        italic: bool | None = None,
        underline: bool | None = None,
        color: str | None = None,
        fill_color: str | None = None,
        number_format: str | None = None,
        h_align: str | None = None,
        v_align: str | None = None,
        wrap_text: bool | None = None,
        border_style: str | None = None,
        border_color: str | None = None,
        indent: int | None = None,
    ) -> dict:
        """Format a range. Colours use '#RRGGBB'. border_style: thin|medium|thick|none."""
        def work() -> dict:
            ws = _sheet(excel_book(), sheet)
            rng = ws.Range(range_address)
            font = rng.Font
            if font_name:
                font.Name = font_name
            if font_size is not None:
                font.Size = float(font_size)
            if bold is not None:
                font.Bold = bool(bold)
            if italic is not None:
                font.Italic = bool(italic)
            if underline is not None:
                font.Underline = 2 if underline else -4142
            if color is not None:
                font.Color = office_color(color)
            if fill_color is not None:
                rng.Interior.Color = office_color(fill_color)
                rng.Interior.Pattern = 1
            if number_format is not None:
                rng.NumberFormat = number_format
            if h_align:
                key = h_align.lower()
                if key not in XL_ALIGN:
                    raise ToolError(f"h_align must be one of {sorted(XL_ALIGN)}")
                rng.HorizontalAlignment = XL_ALIGN[key]
            if v_align:
                key = v_align.lower()
                if key not in XL_VALIGN:
                    raise ToolError(f"v_align must be one of {sorted(XL_VALIGN)}")
                rng.VerticalAlignment = XL_VALIGN[key]
            if wrap_text is not None:
                rng.WrapText = bool(wrap_text)
            if indent is not None:
                rng.IndentLevel = int(indent)
            if border_style:
                style = border_style.lower()
                if style == "none":
                    rng.Borders.LineStyle = -4142
                else:
                    weight = {"thin": XL_THIN, "medium": XL_MEDIUM, "thick": XL_THICK}.get(style)
                    if weight is None:
                        raise ToolError("border_style must be thin|medium|thick|none")
                    for border in rng.Borders:
                        border.LineStyle = XL_CONTINUOUS
                        border.Weight = weight
                        if border_color:
                            border.Color = office_color(border_color)
            return {"formatted": str(rng.Address)}

        return COM.run(work)

    @mcp.tool()
    def excel_column_width(sheet: str | int, columns: str, width: float | None = None, autofit: bool = False) -> dict:
        """Set column width in Excel units or autofit. columns like 'A:C' or 'A,E'."""
        def work() -> dict:
            ws = _sheet(excel_book(), sheet)
            target = ws.Columns(columns)
            if autofit:
                target.AutoFit()
            elif width is not None:
                target.ColumnWidth = float(width)
            else:
                raise ToolError("Pass width or set autofit=true.")
            single = ":" not in columns and "," not in columns
            return {"columns": columns, "width": to_plain(target.ColumnWidth) if single else "autofit" if autofit else width}

        return COM.run(work)

    @mcp.tool()
    def excel_row_height(sheet: str | int, rows: str, height: float | None = None, autofit: bool = False) -> dict:
        """Set row height in points or autofit. rows like '1:5'."""
        def work() -> dict:
            ws = _sheet(excel_book(), sheet)
            target = ws.Rows(rows)
            if autofit:
                target.AutoFit()
            elif height is not None:
                target.RowHeight = float(height)
            else:
                raise ToolError("Pass height or set autofit=true.")
            return {"rows": rows, "height": to_plain(target.RowHeight)}

        return COM.run(work)

    @mcp.tool()
    def excel_merge(sheet: str | int, range_address: str, across: bool = False) -> dict:
        """Merge cells (or unmerge when across=true)."""
        def work() -> dict:
            rng = _sheet(excel_book(), sheet).Range(range_address)
            if across:
                rng.UnMerge()
            else:
                rng.Merge(Across=False)
            return {"range": str(rng.Address), "merged": not across}

        return COM.run(work)

    @mcp.tool()
    def excel_table(
        sheet: str | int,
        range_address: str,
        name: str,
        style: str = "TableStyleMedium2",
        has_headers: bool = True,
    ) -> dict:
        """Create an Excel ListObject (real table) on a range."""
        require_text(name, "name", max_len=100)

        def work() -> dict:
            book = excel_book()
            ws = _sheet(book, sheet)
            rng = ws.Range(range_address)
            for existing in ws.ListObjects:
                if str(existing.Name).lower() == name.lower():
                    raise ToolError(f"A table named '{name}' already exists on this sheet.")
            table = ws.ListObjects.Add(
                XL_SRC_RANGE, rng, False, XL_LIST_OBJECT_HEADERS if has_headers else 0
            )
            table.Name = name
            table.TableStyle = style
            return {"name": str(table.Name), "range": str(table.Range.Address), "style": str(table.TableStyle)}

        return COM.run(work)

    @mcp.tool()
    def excel_chart(
        sheet: str | int,
        data_range: str,
        chart_type: str = "column",
        title: str | None = None,
        left: float = 20,
        top: float = 20,
        width: float = 420,
        height: float = 260,
        name: str | None = None,
    ) -> dict:
        """Create a chart from a range. Types: column, bar, line, pie, doughnut, area, scatter, radar."""
        key = chart_type.lower()
        if key not in CHART_TYPES:
            raise ToolError(f"chart_type must be one of {sorted(CHART_TYPES)}")

        def work() -> dict:
            ws = _sheet(excel_book(), sheet)
            obj = ws.ChartObjects().Add(left, top, width, height)
            if name:
                obj.Name = name
            chart = obj.Chart
            chart.SetSourceData(ws.Range(data_range))
            chart.ChartType = CHART_TYPES[key]
            if title:
                chart.HasTitle = True
                chart.ChartTitle.Text = title
            else:
                chart.HasTitle = False
            chart.HasLegend = key not in {"pie", "doughnut"}
            return {"chart": str(obj.Name), "type": key, "source": data_range}

        return COM.run(work)

    @mcp.tool()
    def excel_conditional_format(
        sheet: str | int,
        range_address: str,
        rule: str = "greater",
        value1: str | float | None = None,
        value2: str | float | None = None,
        formula: str | None = None,
        fill_color: str | None = "#FFF2CC",
        font_color: str | None = None,
        clear_existing: bool = False,
    ) -> dict:
        """Add conditional formatting. rule: greater|less|between|equal|not_equal|text_contains|formula|data_bar|color_scale."""
        def work() -> dict:
            ws = _sheet(excel_book(), sheet)
            rng = ws.Range(range_address)
            if clear_existing:
                rng.FormatConditions.Delete()
            key = rule.lower()
            if key == "data_bar":
                fc = rng.FormatConditions.AddDatabar()
                if fill_color:
                    fc.BarColor.Color = office_color(fill_color)
                return {"rule": "data_bar", "range": str(rng.Address)}
            if key == "color_scale":
                fc = rng.FormatConditions.AddColorScale(3)
                colors = [fill_color or "#F8696B", "#FFEB84", font_color or "#63BE7B"]
                for idx, color in enumerate(colors, start=1):
                    fc.ColorScaleCriteria(idx).FormatColor.Color = office_color(color)
                return {"rule": "color_scale", "range": str(rng.Address)}
            if key == "formula":
                if not formula:
                    raise ToolError("formula is required for rule='formula'.")
                fc = rng.FormatConditions.Add(2, None, formula)
            elif key == "text_contains":
                if value1 is None:
                    raise ToolError("value1 is required for text_contains.")
                fc = rng.FormatConditions.Add(1, 3, f"*{value1}*")
            else:
                if key not in CF_OPERATORS:
                    raise ToolError(
                        "rule must be greater|less|between|equal|not_equal|text_contains|formula|data_bar|color_scale"
                    )
                if value1 is None:
                    raise ToolError("value1 is required for this rule.")
                fc = rng.FormatConditions.Add(1, CF_OPERATORS[key], value1)
                if value2 is not None:
                    fc = rng.FormatConditions.Add(1, CF_OPERATORS[key], value1, value2)
            if fill_color:
                fc.Interior.Color = office_color(fill_color)
            if font_color:
                fc.Font.Color = office_color(font_color)
            return {"rule": key, "range": str(rng.Address)}

        return COM.run(work)

    @mcp.tool()
    def excel_freeze(sheet: str | int, cell: str = "A2") -> dict:
        """Freeze panes above/left of a cell. Use 'A1' to unfreeze."""
        def work() -> dict:
            app = excel_app(create=True)
            ws = _sheet(excel_book(), sheet)
            ws.Activate()
            if cell.upper() == "A1":
                app.ActiveWindow.FreezePanes = False
                return {"frozen": False}
            ws.Range(cell).Select()
            app.ActiveWindow.FreezePanes = True
            return {"frozen": True, "cell": cell}

        return COM.run(work)

    @mcp.tool()
    def excel_autofilter(sheet: str | int, range_address: str | None = None, enable: bool = True) -> dict:
        """Enable AutoFilter on a range, or disable AutoFilter on the sheet."""
        def work() -> dict:
            ws = _sheet(excel_book(), sheet)
            if not enable:
                ws.AutoFilterMode = False
                return {"autofilter": False}
            if not range_address:
                raise ToolError("range_address is required when enable=true.")
            ws.Range(range_address).AutoFilter()
            return {"autofilter": True, "range": range_address}

        return COM.run(work)

    @mcp.tool()
    def excel_data_validation(
        sheet: str | int,
        range_address: str,
        validation_type: str = "list",
        operator: str = "between",
        formula1: str | None = None,
        formula2: str | None = None,
        allow_blank: bool = True,
        input_title: str | None = None,
        input_message: str | None = None,
        error_message: str | None = None,
    ) -> dict:
        """Add data validation. For a list, formula1 is '"A,B,C"' or '=Sheet!$A$1:$A$5'."""
        key = validation_type.lower()
        if key not in VALIDATION_TYPES:
            raise ToolError(f"validation_type must be one of {sorted(VALIDATION_TYPES)}")
        if not formula1:
            raise ToolError("formula1 is required.")

        def work() -> dict:
            rng = _sheet(excel_book(), sheet).Range(range_address)
            rng.Validation.Delete()
            kwargs: dict[str, Any] = {
                "Type": VALIDATION_TYPES[key],
                "AlertStyle": 1,
                "Operator": 1 if key == "list" else 1,
                "Formula1": formula1,
            }
            if formula2:
                kwargs["Formula2"] = formula2
            rng.Validation.Add(**kwargs)
            rng.Validation.IgnoreBlank = bool(allow_blank)
            if key == "list":
                rng.Validation.InCellDropdown = True
            if input_title:
                rng.Validation.InputTitle = input_title
            if input_message:
                rng.Validation.InputMessage = input_message
            if error_message:
                rng.Validation.ErrorMessage = error_message
            return {"range": str(rng.Address), "type": key}

        return COM.run(work)

    @mcp.tool()
    def excel_sort(sheet: str | int, range_address: str, key_column: str, order: str = "asc", has_header: bool = True) -> dict:
        """Sort a range by one key column. order: asc|desc."""
        if order.lower() not in {"asc", "desc"}:
            raise ToolError("order must be 'asc' or 'desc'.")

        def work() -> dict:
            ws = _sheet(excel_book(), sheet)
            rng = ws.Range(range_address)
            key = ws.Range(key_column)
            ws.Sort.SortFields.Clear()
            ws.Sort.SortFields.Add(Key=key, SortOn=0, Order=1 if order.lower() == "asc" else 2)
            ws.Sort.SetRange(rng)
            ws.Sort.Header = 1 if has_header else 0
            ws.Sort.Apply()
            return {"sorted": str(rng.Address), "key": key_column, "order": order.lower()}

        return COM.run(work)

    @mcp.tool()
    def excel_page_setup(
        sheet: str | int,
        orientation: str = "portrait",
        paper: str = "a4",
        margins_cm: dict[str, float] | None = None,
        print_area: str | None = None,
        fit_to_width: int = 1,
        fit_to_height: int = 0,
        center_horizontally: bool = True,
    ) -> dict:
        """Configure print layout. margins_cm keys: top,bottom,left,right,header,footer."""
        def work() -> dict:
            ws = _sheet(excel_book(), sheet)
            ps = ws.PageSetup
            ps.Orientation = 2 if orientation.lower() == "landscape" else 1
            ps.PaperSize = PAPER_SIZES.get(paper.lower(), 9)
            if margins_cm:
                factor = 28.3464567
                for key in ("top", "bottom", "left", "right", "header", "footer"):
                    if key in margins_cm:
                        setattr(ps, f"{key.capitalize()}Margin", float(margins_cm[key]) * factor)
            if print_area:
                ps.PrintArea = print_area
            ps.Zoom = False
            ps.FitToPagesWide = int(fit_to_width)
            ps.FitToPagesTall = int(fit_to_height) if fit_to_height else False
            ps.CenterHorizontally = bool(center_horizontally)
            return {
                "sheet": str(ws.Name),
                "orientation": orientation,
                "paper": paper,
                "print_area": print_area,
            }

        return COM.run(work)

    @mcp.tool()
    def excel_define_name(name: str, refers_to: str) -> dict:
        """Create a workbook-level named range, e.g. name='Scores', refers_to='=Data!$B$2:$B$50'."""
        require_text(name, "name", max_len=100)

        def work() -> dict:
            book = excel_book()
            try:
                book.Names.Item(name).Delete()
            except Exception:  # noqa: BLE001
                pass
            book.Names.Add(Name=name, RefersTo=refers_to)
            return {"name": name, "refers_to": refers_to}

        return COM.run(work)

    @mcp.tool()
    def excel_describe(sheet: str | int, range_address: str) -> dict:
        """Compute descriptive statistics from numeric cells in a range."""
        def work() -> dict:
            ws = _sheet(excel_book(), sheet)
            rng = ws.Range(range_address)
            raw = to_plain(rng.Value2)
            if not isinstance(raw, list):
                raw = [[raw]]
            elif raw and not isinstance(raw[0], list):
                raw = [raw]
            numbers = [
                float(v)
                for row in raw
                for v in (row if isinstance(row, list) else [row])
                if isinstance(v, (int, float)) and not isinstance(v, bool)
            ]
            if not numbers:
                raise ToolError("No numeric values found in the range.")
            result: dict[str, Any] = {
                "count": len(numbers),
                "sum": round(sum(numbers), 10),
                "mean": round(statistics.fmean(numbers), 10),
                "median": round(statistics.median(numbers), 10),
                "min": min(numbers),
                "max": max(numbers),
                "range": max(numbers) - min(numbers),
            }
            if len(numbers) > 1:
                result["variance_sample"] = round(statistics.variance(numbers), 10)
                result["stdev_sample"] = round(statistics.stdev(numbers), 10)
            try:
                result["mode"] = statistics.multimode(numbers)
            except Exception:  # noqa: BLE001
                result["mode"] = None
            return result

        return COM.run(work)

    @mcp.tool()
    def excel_pivot(
        source_range: str,
        destination_sheet: str,
        destination_cell: str,
        name: str,
        row_fields: list[str],
        data_field: str,
        aggregation: str = "sum",
        column_field: str | None = None,
    ) -> dict:
        """Create a PivotTable from a range. The source range must include headers."""
        agg_map = {"sum": -4157, "count": -4112, "average": -4106, "max": -4136, "min": -4139}
        agg = agg_map.get(aggregation.lower())
        if agg is None:
            raise ToolError(f"aggregation must be one of {sorted(agg_map)}")

        def work() -> dict:
            book = excel_book()
            source = None
            if "!" in source_range:
                sheet_name, address = source_range.split("!", 1)
                source = _sheet(book, sheet_name.strip("'")).Range(address)
            else:
                for ws in book.Worksheets:
                    try:
                        candidate = ws.Range(source_range)
                    except Exception:  # noqa: BLE001
                        continue
                    if candidate.Worksheet.Name == ws.Name:
                        source = candidate
                        break
            if source is None:
                raise ToolError(
                    "source_range was not found. Use 'Sheet!A1:C10' when the range is not on the active sheet."
                )
            dest_ws = _sheet(book, destination_sheet)
            dest = dest_ws.Range(destination_cell)
            cache = book.PivotCaches().Create(SourceType=1, SourceData=source)
            pivot = cache.CreatePivotTable(TableDestination=dest, TableName=name)
            for field in row_fields:
                pivot.PivotFields(field).Orientation = 1
            if column_field:
                pivot.PivotFields(column_field).Orientation = 2
            pivot.AddDataField(pivot.PivotFields(data_field), f"{aggregation.title()} of {data_field}", agg)
            return {"pivot": name, "destination": f"{destination_sheet}!{destination_cell}", "rows": row_fields, "data": data_field}

        return COM.run(work)

    @mcp.tool()
    def excel_get_info() -> dict:
        """Return workbook-level counts and the used range of every sheet."""
        def work() -> dict:
            book = excel_book()
            return {
                "workbook": str(book.Name),
                "path": str(book.FullName) if book.Path else None,
                "sheets": [
                    {
                        "name": str(ws.Name),
                        "used_range": _used_address(ws),
                        "tables": int(ws.ListObjects.Count),
                        "charts": int(ws.ChartObjects().Count),
                    }
                    for ws in book.Worksheets
                ],
            }

        return COM.run(work)

    @mcp.tool()
    def excel_save(path: str | None = None) -> dict:
        """Save the workbook, optionally as a new .xlsx/.xlsm/.csv file."""
        resolved = safe_path(path, create_parent=True) if path else None
        if resolved:
            suffix = Path(resolved).suffix.lower()
            if suffix not in SAVE_FORMATS:
                raise ToolError("Use .xlsx, .xlsm, .xls, or .csv for Excel saves.")

        def work() -> dict:
            book = excel_book()
            if resolved:
                book.SaveAs(resolved, FileFormat=SAVE_FORMATS[Path(resolved).suffix.lower()])
            else:
                book.Save()
            return {"saved": str(book.FullName), "name": str(book.Name)}

        return COM.run(work)

    @mcp.tool()
    def excel_export_pdf(path: str, sheet: str | int | None = None) -> dict:
        """Export the workbook (or one sheet) to PDF."""
        resolved = safe_path(path, create_parent=True)
        if Path(resolved).suffix.lower() != ".pdf":
            raise ToolError("Export path must end with .pdf.")

        def work() -> dict:
            book = excel_book()
            if sheet is None:
                book.ExportAsFixedFormat(0, resolved, OpenAfterPublish=False)
            else:
                _sheet(book, sheet).ExportAsFixedFormat(0, resolved, OpenAfterPublish=False)
            return {"pdf": resolved}

        return COM.run(work)

    @mcp.tool()
    def excel_close(save: bool = True) -> dict:
        """Close the active workbook without quitting Excel."""
        def work() -> dict:
            book = excel_book()
            name = str(book.Name)
            book.Close(SaveChanges=bool(save))
            set_excel_book(None)
            return {"closed": name, "saved": bool(save)}

        return COM.run(work)

    @mcp.tool()
    def excel_quit(force: bool = False) -> dict:
        """Quit the automation Excel instance. DisplayAlerts is off, so save before calling."""
        def work() -> dict:
            app = excel_app(create=False)
            try:
                app.Quit()
            except Exception as exc:  # noqa: BLE001
                if not force:
                    raise ToolError(f"Excel did not quit cleanly: {exc}") from exc
            set_excel_book(None)
            return {"exited": True}

        return COM.run(work)
