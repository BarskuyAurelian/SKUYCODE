import { EXPORT_FORMAT_PDF } from "./types.js";
import { WordMcpError } from "../security/errors.js";
import { ContextSanitizer } from "./context-sanitizer.js";
const MAX_TEXT_RETURN_LENGTH = parseInt(process.env.MAX_TEXT_RETURN_LENGTH ?? "10000", 10);
const TEXT_PREVIEW_LENGTH = 5000;
export class WordDocument {
    session;
    positionMap;
    constructor(session, positionMap) {
        this.session = session;
        this.positionMap = positionMap;
    }
    requireDoc() {
        const doc = this.session.getDocProxy();
        if (!doc)
            throw new WordMcpError("No document is open", "NO_DOCUMENT", false, "Use word_document(path) to open a file, or word_stream_start to create a new document.");
        return doc;
    }
    getDoc() {
        return this.requireDoc();
    }
    getInfo() {
        const doc = this.getDoc();
        const stat = (n) => {
            try {
                return doc.computeStatistics(n);
            }
            catch {
                return 0;
            }
        };
        const countOf = (key) => {
            try {
                const col = doc.raw[key];
                return col?.Count ?? 0;
            }
            catch {
                return 0;
            }
        };
        return {
            name: doc.getName() ?? "",
            fullName: doc.getFullName() ?? "",
            path: doc.getPath() ?? "",
            wordCount: stat(0),
            paragraphCount: countOf("Paragraphs"),
            pageCount: stat(2),
            characterCount: stat(3),
            sectionCount: countOf("Sections"),
            saved: (() => { try {
                return doc.getSaved();
            }
            catch {
                return false;
            } })(),
        };
    }
    async getFullText() {
        const doc = this.getDoc();
        const content = doc.getContent();
        const text = content.getText() ?? "";
        if (text.length <= MAX_TEXT_RETURN_LENGTH)
            return text;
        const preview = text.slice(0, TEXT_PREVIEW_LENGTH);
        let paraCount = 0;
        let headingCount = 0;
        try {
            const info = this.getInfo();
            paraCount = info.paragraphCount;
        }
        catch { /* best-effort */ }
        try {
            const structure = await this.getStructure();
            headingCount = structure.headings.length;
        }
        catch { /* best-effort */ }
        return {
            text: preview,
            totalChars: text.length,
            returnedChars: preview.length,
            paraCount,
            headingCount,
            hasMore: true,
            nextAction: {
                tool: "word_get_paragraph",
                args: { index: 1 },
                description: `Document is ${text.length} chars total. Read individual paragraphs with word_get_paragraph or get the heading outline with word_get_structure.`,
            },
        };
    }
    getParagraphText(index) {
        const doc = this.getDoc();
        const paras = doc.getParagraphs();
        const total = paras.count;
        if (index < 1 || index > total) {
            throw new WordMcpError(`Paragraph index ${index} out of range (1-${total})`, "PARAGRAPH_INDEX_OUT_OF_RANGE", false, "Use word_get_info() to check the paragraph count.");
        }
        const p = paras.item(index);
        return ContextSanitizer.stripBel(p.Range.Text ?? "");
    }
    getTableData(tableIndex) {
        const doc = this.getDoc();
        const tables = doc.getTables();
        const tableCount = tables.count;
        if (tableCount === 0) {
            throw new WordMcpError("No tables exist in the document", "NO_TABLES", false, "Use word_insert_table first.");
        }
        if (tableIndex < 1 || tableIndex > tableCount) {
            throw new WordMcpError(`Table index ${tableIndex} out of range (1-${tableCount})`, "TABLE_INDEX_OUT_OF_RANGE", false, `There are ${tableCount} table(s) in the document.`);
        }
        const table = tables.item(tableIndex);
        const rows = table.Rows.Count;
        const columns = table.Columns.Count;
        const data = [];
        for (let r = 1; r <= rows; r++) {
            const rowData = [];
            for (let c = 1; c <= columns; c++) {
                try {
                    const cellText = table.Cell(r, c).Range.Text ?? "";
                    rowData.push(ContextSanitizer.stripBel(cellText));
                }
                catch {
                    rowData.push("");
                }
            }
            data.push(rowData);
        }
        return { tableCount, rows, columns, data };
    }
    getComments() {
        const doc = this.getDoc();
        const comments = doc.getComments();
        const count = comments.count;
        const result = [];
        for (let i = 1; i <= count; i++) {
            const c = comments.item(i);
            result.push({
                author: c.Author,
                text: (c.Range.Text ?? "").replace(/[\r\x07]+$/, ""),
                index: i,
            });
        }
        return result;
    }
    getBookmarks() {
        const doc = this.getDoc();
        const bookmarks = doc.getBookmarks();
        const count = bookmarks.count;
        const result = [];
        for (let i = 1; i <= count; i++) {
            const b = bookmarks.item(i);
            result.push({ name: b.Name, index: i });
        }
        return result;
    }
    getLists() {
        const doc = this.getDoc();
        const lists = doc.getLists();
        const listCount = lists.Count;
        const result = [];
        for (let i = 1; i <= listCount; i++) {
            const list = lists.Item(i);
            const lf = list.Range;
            const lf2 = lf.ListFormat;
            const rawType = lf2.ListType;
            const type = rawType === 2 ? "bullet" : rawType === 1 ? "numbered" : "mixed";
            const listParas = list.ListParagraphs;
            const paraCount = listParas.Count;
            const items = [];
            for (let j = 1; j <= paraCount; j++) {
                const p = listParas.Item(j);
                const r = p.Range;
                const lf3 = r.ListFormat;
                const level = lf3.ListLevelNumber ?? 1;
                const prefix = lf3.ListString ?? "";
                const text = (r.Text ?? "").replace(/[\r\n]+$/, "");
                items.push({ level, text, prefix });
            }
            result.push({ type, items });
        }
        return { listCount, lists: result };
    }
    getSections() {
        const doc = this.getDoc();
        const sections = doc.getSections();
        if (!sections)
            return { count: 0, sections: [] };
        const count = sections.count;
        const result = [];
        for (let i = 1; i <= count; i++) {
            const s = sections.item(i);
            const ps = s.getPageSetup();
            const cols = s.raw.Columns;
            result.push({
                index: i,
                orientation: ps && ps.Orientation === 1 ? "landscape" : "portrait",
                columnCount: cols ? cols.Count : 1,
                pageWidth: ps ? ps.PageWidth : 0,
                pageHeight: ps ? ps.PageHeight : 0,
            });
        }
        return { count, sections: result };
    }
    exportToPdf(outputPath) {
        const doc = this.getDoc();
        try {
            doc.exportAsFixedFormat(outputPath, EXPORT_FORMAT_PDF);
        }
        catch (e) {
            throw new WordMcpError(`Failed to export PDF: ${e instanceof Error ? e.message : String(e)}`, "PDF_EXPORT_FAILED", true, "Ensure the output path is writable and not open in another application.");
        }
    }
    async getStructure() {
        await this.positionMap.ensureFresh();
        const headings = this.positionMap.getHeadings();
        const doc = this.getDoc();
        const totalParagraphs = doc.getParagraphs().count;
        return { headings, totalParagraphs };
    }
}
//# sourceMappingURL=document.js.map