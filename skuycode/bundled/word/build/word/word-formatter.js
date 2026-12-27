import { WordBase } from "./word-base.js";
import { WordMcpError } from "../security/errors.js";
export class WordFormatter extends WordBase {
    constructor(session) {
        super(session);
    }
    static ALIGNMENT = {
        left: 0, center: 1, right: 2, justify: 3,
    };
    static ORIENTATION = {
        portrait: 0, landscape: 1,
    };
    static LINE_SPACING_RULE = {
        single: 0, one_point_five: 1, double: 2, at_least: 3, exactly: 4, multiple: 5,
    };
    static UNDERLINE = {
        none: 0, single: 1, double: 3, wavy: 11,
    };
    static COLOR_INDEX = {
        auto: 0, black: 1, blue: 2, turquoise: 3, bright_green: 4, pink: 5,
        red: 6, yellow: 7, white: 8, dark_blue: 9, teal: 10, green: 11,
        violet: 12, dark_red: 13, dark_yellow: 14, gray_50: 15, gray_25: 16,
    };
    static BORDER_LINE_STYLE = {
        none: 0, single: 1, dot: 3, dash: 7, double: 8,
    };
    static BORDER_SIDE_INDEX = {
        top: -1, left: -2, bottom: -3, right: -4,
    };
    static ALIGNMENT_STRUCT = {
        left: 0, center: 1, right: 2,
    };
    static COLOR_RGB = {
        auto: 0, black: 0, blue: 0x0000FF, turquoise: 0x00FFFF, bright_green: 0x00FF00, pink: 0xFF00FF,
        red: 0xFF0000, yellow: 0xFFFF00, white: 0xFFFFFF, dark_blue: 0x000080, teal: 0x008080, green: 0x008000,
        violet: 0x800080, dark_red: 0x800000, dark_yellow: 0x808000, gray_50: 0x808080, gray_25: 0xC0C0C0,
    };
    static CM_TO_POINTS = 28.3465;
    static NORMAL_STYLES = ["Normal", "正文"];
    cmToPoints(cm) {
        return cm * WordFormatter.CM_TO_POINTS;
    }
    getLastSectionIndex() {
        const doc = this.getDocProxy();
        return doc.getSections().count;
    }
    resolveSectionIndex(sectionIndex) {
        const doc = this.getDocProxy();
        const count = doc.getSections().count;
        if (sectionIndex != null) {
            if (sectionIndex < 1 || sectionIndex > count) {
                throw new WordMcpError(`Section index ${sectionIndex} out of range (1-${count})`, "SECTION_INDEX_OUT_OF_RANGE", false, `Document has ${count} section(s).`);
            }
            return sectionIndex;
        }
        return count;
    }
    saveCursorPosition() {
        try {
            return this.getSelProxy().getStart();
        }
        catch {
            return undefined;
        }
    }
    restoreMainDocCursor(restorePos) {
        try {
            const doc = this.getDocProxy();
            const targetPos = restorePos ?? doc.getContent().getEnd();
            const range = doc.getRange(targetPos, targetPos);
            range.select();
            this.getSelProxy().collapse(0);
            this.cursor.markInBody();
            this.session.lockPrintView();
        }
        catch { /* ignore */ }
    }
    async setFont(params) {
        const font = this.getSelProxy().getFont();
        if (params.name != null)
            font.Name = params.name;
        if (params.size != null)
            font.Size = params.size;
        if (params.bold != null)
            font.Bold = !!params.bold;
        if (params.italic != null)
            font.Italic = !!params.italic;
        if (params.underline != null)
            font.Underline = this.numOrEnum(params.underline, WordFormatter.UNDERLINE);
        if (params.color != null)
            font.ColorIndex = this.numOrEnum(params.color, WordFormatter.COLOR_INDEX);
        if (params.strikethrough != null)
            font.Strikethrough = params.strikethrough ? 1 : 0;
        if (params.highlightColor != null)
            font.HighlightColorIndex = this.numOrEnum(params.highlightColor, WordFormatter.COLOR_INDEX);
        if (params.superscript != null)
            font.Superscript = params.superscript ? 1 : 0;
        if (params.subscript != null)
            font.Subscript = params.subscript ? 1 : 0;
    }
    async setParagraphFormat(params) {
        const pf = this.getSelProxy().getParagraphFormat();
        if (params.alignment != null)
            pf.Alignment = this.numOrEnum(params.alignment, WordFormatter.ALIGNMENT);
        if (params.leftIndent != null)
            pf.LeftIndent = this.cmToPoints(params.leftIndent);
        if (params.rightIndent != null)
            pf.RightIndent = this.cmToPoints(params.rightIndent);
        if (params.firstLineIndent != null)
            pf.FirstLineIndent = this.cmToPoints(params.firstLineIndent);
        if (params.spaceBefore != null)
            pf.SpaceBefore = params.spaceBefore;
        if (params.spaceAfter != null)
            pf.SpaceAfter = params.spaceAfter;
        if (params.lineSpacing != null)
            pf.LineSpacing = params.lineSpacing;
        if (params.lineSpacingRule != null)
            pf.LineSpacingRule = this.numOrEnum(params.lineSpacingRule, WordFormatter.LINE_SPACING_RULE);
    }
    async applyStyle(styleName) {
        const sel = this.getSelProxy();
        const names = this.styleCandidates(styleName);
        for (const n of names) {
            try {
                sel.setStyle(n);
                return;
            }
            catch { /* try next */ }
        }
        throw new WordMcpError(`Style not found: ${styleName}`, "STYLE_NOT_FOUND", false, `Available styles: try word_list_styles() to see all styles in the current document.`);
    }
    styleCandidates(name) {
        const candidates = [name];
        const cn = name.match(/^标题\s+(\d+)$/);
        if (cn)
            candidates.push(`Heading ${cn[1]}`);
        const en = name.match(/^(?:Heading|heading)\s+(\d+)$/);
        if (en)
            candidates.push(`标题 ${en[1]}`);
        return [...new Set(candidates)];
    }
    async modifyStyle(styleName, profile) {
        const doc = this.getDocProxy();
        const styles = doc.getStyles();
        const candidates = this.styleCandidates(styleName);
        let style;
        for (const n of candidates) {
            try {
                style = styles.itemByName(n);
                break;
            }
            catch {
                continue;
            }
        }
        if (!style) {
            throw new WordMcpError(`Built-in style not found: ${styleName}`, "STYLE_NOT_FOUND", false, "Try word_list_styles() to see available styles in the current document.");
        }
        await this.session.withScreenOff(async () => {
            if (profile.font) {
                const font = style.Font;
                if (profile.font.name != null)
                    font.Name = profile.font.name;
                if (profile.font.size != null)
                    font.Size = profile.font.size;
                if (profile.font.bold != null)
                    font.Bold = profile.font.bold;
                if (profile.font.italic != null)
                    font.Italic = profile.font.italic;
                if (profile.font.color != null)
                    font.ColorIndex = this.numOrEnum(profile.font.color, WordFormatter.COLOR_INDEX);
                if (profile.font.underline != null)
                    font.Underline = this.numOrEnum(profile.font.underline, WordFormatter.UNDERLINE);
                if (profile.font.strikethrough != null)
                    font.Strikethrough = profile.font.strikethrough ? 1 : 0;
                if (profile.font.highlight != null) {
                    const idx = WordFormatter.COLOR_INDEX[profile.font.highlight];
                    if (idx !== undefined) {
                        font.HighlightColorIndex = idx;
                    }
                    else if (profile.font.highlight.startsWith("#")) {
                        try {
                            const rgb = parseInt(profile.font.highlight.slice(1), 16);
                            const bgr = ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF);
                            const shading = font.Shading;
                            shading.BackgroundPatternColor = bgr;
                        }
                        catch { /* ignore invalid hex */ }
                    }
                }
            }
            if (profile.paragraph) {
                const pf = style.ParagraphFormat;
                if (profile.paragraph.alignment != null)
                    pf.Alignment = this.numOrEnum(profile.paragraph.alignment, WordFormatter.ALIGNMENT);
                if (profile.paragraph.firstLineIndent != null)
                    pf.FirstLineIndent = this.cmToPoints(profile.paragraph.firstLineIndent);
                if (profile.paragraph.spaceBefore != null)
                    pf.SpaceBefore = profile.paragraph.spaceBefore;
                if (profile.paragraph.spaceAfter != null)
                    pf.SpaceAfter = profile.paragraph.spaceAfter;
                if (profile.paragraph.lineSpacing != null)
                    pf.LineSpacing = profile.paragraph.lineSpacing;
                if (profile.paragraph.lineSpacingRule != null)
                    pf.LineSpacingRule = this.numOrEnum(profile.paragraph.lineSpacingRule, WordFormatter.LINE_SPACING_RULE);
                if (profile.paragraph.keepWithNext != null)
                    pf.KeepWithNext = profile.paragraph.keepWithNext;
                if (profile.paragraph.pageBreakBefore != null)
                    pf.PageBreakBefore = profile.paragraph.pageBreakBefore;
                if (profile.paragraph.borders) {
                    const b = profile.paragraph.borders;
                    const sides = b.sides ?? ["top", "bottom", "left", "right"];
                    const borders = pf.Borders;
                    for (const side of sides) {
                        const bi = WordFormatter.BORDER_SIDE_INDEX[side];
                        if (bi == null)
                            continue;
                        try {
                            const border = borders.Item(bi);
                            border.LineStyle = this.numOrEnum(b.style, WordFormatter.BORDER_LINE_STYLE);
                            if (b.color != null)
                                border.ColorIndex = this.numOrEnum(b.color, WordFormatter.COLOR_INDEX);
                            if (b.size != null)
                                border.LineWidth = b.size;
                        }
                        catch { /* ignore per-side border failures */ }
                    }
                }
            }
        });
    }
    async setPageSetup(params) {
        const sections = this.getDocProxy().getSections();
        const ps = sections.item(sections.count).getPageSetup();
        if (params.topMargin != null)
            ps.TopMargin = this.cmToPoints(params.topMargin);
        if (params.bottomMargin != null)
            ps.BottomMargin = this.cmToPoints(params.bottomMargin);
        if (params.leftMargin != null)
            ps.LeftMargin = this.cmToPoints(params.leftMargin);
        if (params.rightMargin != null)
            ps.RightMargin = this.cmToPoints(params.rightMargin);
        if (params.orientation != null)
            ps.Orientation = this.numOrEnum(params.orientation, WordFormatter.ORIENTATION);
        if (params.pageWidth != null)
            ps.PageWidth = this.cmToPoints(params.pageWidth);
        if (params.pageHeight != null)
            ps.PageHeight = this.cmToPoints(params.pageHeight);
    }
    async setDocumentProperties(params) {
        const doc = this.getDocProxy();
        try {
            const props = doc.getBuiltInDocumentProperties();
            if (params.title != null)
                props.itemByName("Title").Value = params.title;
            if (params.author != null)
                props.itemByName("Author").Value = params.author;
            if (params.subject != null)
                props.itemByName("Subject").Value = params.subject;
            if (params.keywords != null)
                props.itemByName("Keywords").Value = params.keywords;
            if (params.comments != null)
                props.itemByName("Comments").Value = params.comments;
            if (params.category != null)
                props.itemByName("Category").Value = params.category;
        }
        catch {
        }
    }
    async applyBodyIndent(indentCm) {
        const doc = this.getDocProxy();
        const sel = this.getSelProxy();
        const origStart = sel.getStart();
        const origEnd = sel.getEnd();
        let count = 0;
        try {
            const content = doc.getContent();
            const rng = doc.getRange(content.getStart(), content.getEnd());
            const find = rng.getFind();
            const replacement = find.Replacement;
            const replPfmt = replacement.ParagraphFormat;
            find.ClearFormatting();
            find.Style = "Normal";
            replacement.ClearFormatting();
            replPfmt.FirstLineIndent = this.cmToPoints(indentCm);
            replacement.Text = "^&";
            find.Text = "";
            find.Forward = true;
            find.Format = true;
            find.Wrap = 1;
            find.Execute("", false, false, false, false, false, true, 1, true, "^&", 2);
            count = doc.getParagraphs().count;
        }
        finally {
            try {
                const restore = doc.getRange(origStart, origEnd);
                restore.select();
            }
            catch { }
        }
        return count;
    }
    async setTrackChanges(enable) {
        const doc = this.getDocProxy();
        doc.setTrackRevisions(enable);
    }
    resetParagraphStyle() {
        try {
            const sel = this.getSelProxy();
            for (const name of WordFormatter.NORMAL_STYLES) {
                try {
                    sel.setStyle(name);
                    return;
                }
                catch { /* try next */ }
            }
        }
        catch { /* ignore */ }
    }
    async acceptAllChanges() {
        const doc = this.getDocProxy();
        const revisions = doc.getRevisions();
        const count = revisions.count;
        if (count > 0)
            revisions.acceptAll();
        return count;
    }
    async rejectAllChanges() {
        const doc = this.getDocProxy();
        const revisions = doc.getRevisions();
        const count = revisions.count;
        if (count > 0)
            revisions.rejectAll();
        return count;
    }
    async listStyles() {
        const doc = this.getDocProxy();
        const styles = doc.getStyles();
        const result = [];
        for (let i = 1; i <= styles.count; i++) {
            const style = styles.item(i);
            if (style.InUse) {
                result.push({
                    name: style.NameLocal,
                    type: style.Type,
                    builtIn: style.BuiltIn,
                });
            }
        }
        return result;
    }
    async setHeader(text, alignment, sectionIndex) {
        const savedCursorPos = this.saveCursorPosition();
        const si = this.resolveSectionIndex(sectionIndex);
        const hdr = this.getDocProxy().getSections().item(si).getHeader(1);
        hdr.setContent(text, alignment != null ? this.numOrEnum(alignment, WordFormatter.ALIGNMENT_STRUCT) : undefined);
        this.restoreMainDocCursor(savedCursorPos);
    }
    async setFooter(text, alignment, sectionIndex) {
        const savedCursorPos = this.saveCursorPosition();
        const si = this.resolveSectionIndex(sectionIndex);
        const ftr = this.getDocProxy().getSections().item(si).getFooter(1);
        ftr.setContent(text, alignment != null ? this.numOrEnum(alignment, WordFormatter.ALIGNMENT_STRUCT) : undefined);
        this.restoreMainDocCursor(savedCursorPos);
    }
    async setPageNumbers(target, alignment, sectionIndex) {
        const savedCursorPos = this.saveCursorPosition();
        const si = this.resolveSectionIndex(sectionIndex);
        const hf = target === "header"
            ? this.getDocProxy().getSections().item(si).getHeader(1)
            : this.getDocProxy().getSections().item(si).getFooter(1);
        // 1. 倒序遍历删除已有 PAGE 域（wdFieldPage = 33）
        const fields = hf.getFields();
        for (let i = fields.count; i >= 1; i--) {
            if (fields.item(i).type === 33) {
                fields.item(i).delete();
            }
        }
        // 2. 快照：读取当前状态为纯 JS 数据，避免后续 COM 可变性导致的不一致
        const pre = { endPos: hf.getEnd(), isEmpty: hf.getText().trim().length === 0 };
        const insertPos = pre.isEmpty ? pre.endPos : pre.endPos - 1;
        // 3. 进入页眉/页脚编辑模式并在预计算位置设置插入点
        hf.select();
        const rng = hf.getRange();
        rng.setRange(insertPos, insertPos);
        rng.select();
        const sel = this.getSelProxy();
        if (!pre.isEmpty) {
            sel.typeText(" ");
        }
        sel.getRange().addField(33);
        // 4. 设置段落对齐和页码对齐
        const alignVal = alignment != null
            ? this.numOrEnum(alignment, WordFormatter.ALIGNMENT_STRUCT)
            : 1;
        hf.setAlignment(alignVal);
        hf.setPageNumbersAlignment(alignVal);
        this.restoreMainDocCursor(savedCursorPos);
    }
    async insertToc() {
        this.collapseSelection();
        const doc = this.getDocProxy();
        (doc.getTablesOfContents().Add(this.getSelProxy().getRange().raw));
        const sel = this.getSelProxy();
        this.goToEnd();
        this.getSelProxy().collapse(0);
        sel.typeParagraph();
    }
    async addBookmark(name) {
        this.collapseSelection();
        this.getDocProxy().getBookmarks().add(name);
        this.goToEnd();
        this.getSelProxy().collapse(0);
    }
    async addComment(text) {
        this.collapseSelection();
        this.getDocProxy().getComments().add(this.getSelProxy().getRange().raw, text);
        this.goToEnd();
        this.getSelProxy().collapse(0);
    }
    async setWatermark(params) {
        const savedCursorPos = this.saveCursorPosition();
        const sections = this.getDocProxy().getSections();
        await this.session.withScreenOff(async () => {
            const addToSection = (si) => {
                const hdr = sections.item(si).getHeader(1).raw;
                if (params.remove) {
                    const shapes = hdr.Shapes;
                    for (let i = shapes.Count; i >= 1; i--) {
                        ;
                        shapes.Item(i).Delete();
                    }
                    return;
                }
                const shape = hdr.Shapes
                    .AddTextEffect(0, params.text, "Arial", params.fontSize ?? 48, false, false, 0, 0);
                shape.RelativeHorizontalPosition = 0;
                shape.RelativeVerticalPosition = 0;
                shape.Left = -999995;
                shape.Top = -999995;
                shape.Rotation = -45;
                shape.Fill.Visible = true;
                shape.Line.Visible = false;
                if (params.color != null) {
                    const cf = shape.Fill.ForeColor;
                    cf.RGB = this.numOrEnum(params.color, WordFormatter.COLOR_RGB);
                }
                ;
                shape.WrapFormat.AllowOverlap = true;
                shape.ZOrder(4);
            };
            if (!params.remove) {
                for (let i = 1; i <= sections.count; i++)
                    addToSection(i);
            }
            else {
                if (sections.count > 0)
                    addToSection(1);
            }
        });
        this.restoreMainDocCursor(savedCursorPos);
    }
    static V_ALIGN = {
        top: 0, center: 1, bottom: 3,
    };
    static BORDER_STYLE = {
        none: 0, single: 1, dot: 2, dash_small: 3, dash_large: 4, dash: 5, dash_dot: 6, double: 7,
    };
    requireTable(params) {
        const doc = this.getDocProxy();
        const tables = doc.getTables();
        const idx = (params.tableIndex ?? 1);
        if (idx < 1 || idx > tables.count) {
            throw new WordMcpError(`Table index ${idx} out of range (${tables.count} table(s) exist)`, "TABLE_NOT_FOUND", false, "Use word_insert_table first, or check existing table count by word_get_info.");
        }
        return tables.item(idx);
    }
    validateCellIndices(table, row, col) {
        const rowCount = table.Rows.Count;
        const colCount = table.Columns.Count;
        if (row < 1 || row > rowCount) {
            throw new WordMcpError(`Row index ${row} out of range (1-${rowCount})`, "TABLE_INDEX_OUT_OF_RANGE", false, `The table has ${rowCount} row(s).`);
        }
        if (col < 1 || col > colCount) {
            throw new WordMcpError(`Column index ${col} out of range (1-${colCount})`, "TABLE_INDEX_OUT_OF_RANGE", false, `The table has ${colCount} column(s).`);
        }
    }
    async editCells(params) {
        const table = this.requireTable(params);
        const rows = table.Rows.Count;
        const cols = table.Columns.Count;
        let failCount = 0;
        const dataRows = params.data.length;
        const dataCols = params.data.reduce((m, r) => Math.max(m, r.length), 0);
        const TIME_BUDGET = 50;
        let batchStart = Date.now();
        await this.session.withScreenOff(async () => {
            for (let r = 0; r < dataRows && r < rows; r++) {
                for (let c = 0; c < params.data[r].length && c < cols; c++) {
                    try {
                        const cellObj = table.Cell(r + 1, c + 1);
                        const cellRange = cellObj.Range;
                        cellRange.Text = params.data[r][c];
                    }
                    catch {
                        failCount++;
                    }
                }
                if (Date.now() - batchStart >= TIME_BUDGET) {
                    try {
                        ;
                        this.getWord().ScreenUpdating = true;
                    }
                    catch { /* ignore */ }
                    try {
                        ;
                        this.getWord().ScreenRefresh();
                    }
                    catch { /* ignore */ }
                    await new Promise(resolve => setImmediate(resolve));
                    try {
                        ;
                        this.getWord().ScreenUpdating = false;
                    }
                    catch { /* ignore */ }
                    batchStart = Date.now();
                }
            }
        });
        return { rows, columns: cols, failCount, truncatedRows: dataRows > rows ? dataRows - rows : 0, truncatedCols: dataCols > cols ? dataCols - cols : 0 };
    }
    async editTableCell(params) {
        const table = this.requireTable(params);
        this.validateCellIndices(table, params.row, params.column);
        const cellObj = table.Cell(params.row, params.column);
        const cellRange = cellObj.Range;
        cellRange.Text = params.text;
    }
    async addTableRow(params) {
        const table = this.requireTable(params);
        const row = table.Rows.Add();
        const cells = row.Cells;
        const totalCells = cells.Count;
        let writtenCells = 0;
        if (params.data) {
            for (let c = 0; c < params.data.length && c < totalCells; c++) {
                ;
                cells.Item(c + 1).Range.Text = params.data[c];
                writtenCells++;
            }
        }
        return { writtenCells, totalCells };
    }
    async deleteTableRow(params) {
        const table = this.requireTable(params);
        const rowCount = table.Rows.Count;
        if (params.rowIndex < 1 || params.rowIndex > rowCount) {
            throw new WordMcpError(`Row index ${params.rowIndex} out of range (1-${rowCount})`, "TABLE_INDEX_OUT_OF_RANGE", false, `The table has ${rowCount} row(s).`);
        }
        ;
        table.Rows.Item(params.rowIndex).Delete();
    }
    async setTableBorders(params) {
        const table = this.requireTable(params);
        const borders = table.Borders;
        const applyBorder = (items, opts) => {
            for (const t of items) {
                try {
                    const b = borders.Item(t);
                    if (opts.style != null)
                        b.LineStyle = this.numOrEnum(opts.style, WordFormatter.BORDER_STYLE);
                    if (opts.color != null)
                        b.ColorIndex = this.numOrEnum(opts.color, WordFormatter.COLOR_INDEX);
                    if (opts.size != null)
                        b.LineWidth = opts.size;
                }
                catch { /* ignore per-border failure */ }
            }
        };
        if (params.outside)
            applyBorder([1, 2, 3, 4], params.outside);
        if (params.inside)
            applyBorder([5, 6], params.inside);
    }
    async setTableShading(params) {
        const table = this.requireTable(params);
        const hex = params.color.replace("#", "");
        const r = parseInt(hex.slice(0, 2), 16);
        const g = parseInt(hex.slice(2, 4), 16);
        const b = parseInt(hex.slice(4, 6), 16);
        const wordColor = r + g * 256 + b * 65536;
        if (params.target === "row") {
            const ri = params.rowIndex ?? 1;
            const rowCount = table.Rows.Count;
            if (ri < 1 || ri > rowCount) {
                throw new WordMcpError(`Row index ${ri} out of range (1-${rowCount})`, "TABLE_INDEX_OUT_OF_RANGE", false, `The table has ${rowCount} row(s).`);
            }
            const row = table.Rows.Item(ri);
            row.Shading.BackgroundPatternColor = wordColor;
        }
        else {
            ;
            table.Shading.BackgroundPatternColor = wordColor;
        }
    }
    async mergeTableCells(params) {
        const table = this.requireTable(params);
        this.validateCellIndices(table, params.rowStart, params.colStart);
        this.validateCellIndices(table, params.rowEnd, params.colEnd);
        if (params.rowStart > params.rowEnd || params.colStart > params.colEnd) {
            throw new WordMcpError("Merge range is invalid: start must be <= end for both row and column", "TABLE_MERGE_INVALID_RANGE", false, "Ensure rowStart ≤ rowEnd and colStart ≤ colEnd.");
        }
        const cell1 = table.Cell(params.rowStart, params.colStart);
        const cell2 = table.Cell(params.rowEnd, params.colEnd);
        cell1.Merge(cell2);
    }
    async setColumnWidth(params) {
        const table = this.requireTable(params);
        const colCount = table.Columns.Count;
        if (params.column < 1 || params.column > colCount) {
            throw new WordMcpError(`Column index ${params.column} out of range (1-${colCount})`, "TABLE_INDEX_OUT_OF_RANGE", false, `The table has ${colCount} column(s).`);
        }
        const col = table.Columns.Item(params.column);
        col.Width = params.width;
    }
    async setRowHeight(params) {
        const table = this.requireTable(params);
        const rowCount = table.Rows.Count;
        if (params.row < 1 || params.row > rowCount) {
            throw new WordMcpError(`Row index ${params.row} out of range (1-${rowCount})`, "TABLE_INDEX_OUT_OF_RANGE", false, `The table has ${rowCount} row(s).`);
        }
        const row = table.Rows.Item(params.row);
        row.Height = params.height;
    }
    async setCellFont(params) {
        const table = this.requireTable(params);
        this.validateCellIndices(table, params.row, params.column);
        const cell = table.Cell(params.row, params.column);
        const font = cell.Range.Font;
        if (params.name != null)
            font.Name = params.name;
        if (params.size != null)
            font.Size = params.size;
        if (params.bold != null)
            font.Bold = params.bold;
        if (params.italic != null)
            font.Italic = params.italic;
        if (params.underline != null)
            font.Underline = this.numOrEnum(params.underline, WordFormatter.UNDERLINE);
        if (params.color != null)
            font.ColorIndex = this.numOrEnum(params.color, WordFormatter.COLOR_INDEX);
        if (params.strikethrough != null)
            font.Strikethrough = params.strikethrough ? 1 : 0;
    }
    async applyTableStyle(params) {
        const table = this.requireTable(params);
        const doc = this.getDocProxy();
        const styles = doc.getStyles();
        const candidates = [params.styleName];
        const fallbackMap = {
            "table grid": "网格型", "light list accent 1": "浅色列表 - 着色 1",
            "light list accent 2": "浅色列表 - 着色 2", "light list accent 3": "浅色列表 - 着色 3",
            "light list accent 4": "浅色列表 - 着色 4", "light list accent 5": "浅色列表 - 着色 5",
            "light list accent 6": "浅色列表 - 着色 6", "light shading accent 1": "浅色底纹 - 着色 1",
            "medium shading 1 accent 1": "中型底纹 1 - 着色 1", "medium list 1 accent 1": "中型列表 1 - 着色 1",
            "dark list accent 1": "深色列表 - 着色 1",
        };
        const lower = params.styleName.toLowerCase();
        if (fallbackMap[lower])
            candidates.push(fallbackMap[lower]);
        for (const name of candidates) {
            try {
                for (let i = 1; i <= styles.count; i++) {
                    const s = styles.item(i);
                    const localName = s.NameLocal ?? "";
                    if (localName.toLowerCase() === name.toLowerCase()) {
                        ;
                        table.Style = localName;
                        return;
                    }
                }
            }
            catch { /* try next */ }
        }
        try {
            ;
            table.Style = params.styleName;
        }
        catch { /* ignore */ }
    }
    async addTableColumn(params) {
        const table = this.requireTable(params);
        if (params.column != null) {
            const col = table.Columns.Item(params.column);
            (col.Columns.Add)();
        }
        else {
            ;
            (table.Columns.Add)();
        }
    }
    async deleteTableColumn(params) {
        const table = this.requireTable(params);
        const colCount = table.Columns.Count;
        if (params.column < 1 || params.column > colCount) {
            throw new WordMcpError(`Column index ${params.column} out of range (1-${colCount})`, "TABLE_INDEX_OUT_OF_RANGE", false, `The table has ${colCount} column(s).`);
        }
        ;
        (table.Columns.Item(params.column).Delete)();
    }
    async setCellVerticalAlignment(params) {
        const table = this.requireTable(params);
        this.validateCellIndices(table, params.row, params.column);
        const cell = table.Cell(params.row, params.column);
        cell.VerticalAlignment = this.numOrEnum(params.alignment, WordFormatter.V_ALIGN);
    }
    async tableToText(params) {
        const table = this.requireTable(params);
        table.ConvertToText(params.separator ?? "\t");
        return "Table converted to text";
    }
    static applyDefaultBorders(table) {
        try {
            const borders = table.Borders;
            const apply = (items, style, color, width) => {
                for (const t of items) {
                    try {
                        const b = borders.Item(t);
                        b.LineStyle = style;
                        b.ColorIndex = color;
                        b.LineWidth = width;
                    }
                    catch { /* individual border may fail */ }
                }
            };
            apply([1, 2, 3, 4], 1, 1, 4);
            apply([5, 6], 1, 1, 2);
        }
        catch { /* table may not support borders */ }
    }
}
//# sourceMappingURL=word-formatter.js.map