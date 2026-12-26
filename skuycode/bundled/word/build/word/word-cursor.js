import { WordBase } from "./word-base.js";
import { WordMcpError } from "../security/errors.js";
export class WordCursor extends WordBase {
    constructor(session) {
        super(session);
    }
    static GOTO_ITEM = {
        page: 1, section: 2, line: 3, bookmark: 4, comment: 5, footnote: 6, endnote: 7,
        field: 8, table: 9, graphic: 10, equation: 11, object: 12, heading: 13,
    };
    static GOTO_DIRECTION = {
        first: 1, next: 2, previous: 3, last: -1,
    };
    async findText(searchText, options) {
        this.collapseSelection();
        const sel = this.getSelProxy();
        const find = sel.getFind();
        find.ClearFormatting();
        if (options?.matchCase != null)
            find.MatchCase = !!options.matchCase;
        if (options?.matchWholeWord != null)
            find.MatchWholeWord = !!options.matchWholeWord;
        const forward = options?.direction !== "backward";
        const wrap = options?.wrap ?? true;
        find.Execute(searchText, !!options?.matchCase, !!options?.matchWholeWord, false, false, false, forward, wrap ? 1 : 0, false, "", 0);
        const found = sel.getType() !== 1;
        if (!found)
            return "";
        const range = sel.getRange();
        const text = range.getText() ?? "";
        const start = range.getStart();
        return `Found at position ${start}. Text: "${text.slice(0, 200)}"`;
    }
    async findReplace(findText, replaceWith, options) {
        this.collapseSelection();
        const find = this.getSelProxy().getFind();
        find.ClearFormatting();
        find.Replacement.ClearFormatting();
        find.Replacement.Text = replaceWith;
        if (options?.matchCase != null)
            find.MatchCase = !!options.matchCase;
        if (options?.matchWholeWord != null)
            find.MatchWholeWord = !!options.matchWholeWord;
        const replaceMode = options?.replaceAll !== false ? 2 : 1;
        const wrap = options?.wrap !== false ? 1 : 0;
        find.Execute(findText, !!options?.matchCase, !!options?.matchWholeWord, false, false, false, true, wrap, false, replaceWith, replaceMode);
    }
    async goTo(what, which) {
        const sel = this.getSelProxy();
        const w = this.numOrEnum(what ?? "page", WordCursor.GOTO_ITEM);
        if (what === "end") {
            this.goToEnd();
            return;
        }
        sel.goTo(w, this.numOrEnum(which ?? "first", WordCursor.GOTO_DIRECTION));
    }
    async goToParagraph(index) {
        const doc = this.getDocProxy();
        const paras = doc.getParagraphs();
        if (index < 1 || index > paras.count) {
            throw new WordMcpError(`Paragraph index ${index} out of range (${paras.count} paragraphs)`, "PARAGRAPH_NOT_FOUND", false, "Use word_get_structure to list paragraphs with their indices.");
        }
        const p = paras.item(index);
        p.Range.Select();
    }
    async selectAll() {
        this.getSelProxy().wholeStory();
    }
    async selectText(start, length) {
        const doc = this.getDocProxy();
        const range = doc.getRange(start, start + length);
        range.select();
    }
    async selectCurrentWord() {
        const sel = this.getSelProxy();
        sel.expand(2);
    }
    async selectCurrentParagraph() {
        const sel = this.getSelProxy();
        sel.expand(4);
    }
    async deleteSelection() {
        this.requireSelection();
        this.getSelProxy().delete();
    }
    async backspace(count) {
        this.collapseSelection();
        const sel = this.getSelProxy();
        const n = Math.max(1, count ?? 1);
        for (let i = 0; i < n; i++) {
            sel.typeBackspace();
        }
    }
    async copy() {
        this.requireSelection();
        this.getSelProxy().copy();
    }
    async cut() {
        this.requireSelection();
        this.getSelProxy().cut();
    }
    async paste() {
        this.collapseSelection();
        this.getSelProxy().paste();
        this.goToEnd();
    }
    async undo(count) {
        const doc = this.getDocProxy();
        const n = Math.max(1, count ?? 1);
        for (let i = 0; i < n; i++) {
            doc.undo();
        }
    }
    async redo(count) {
        const doc = this.getDocProxy();
        const n = Math.max(1, count ?? 1);
        for (let i = 0; i < n; i++) {
            doc.redo();
        }
    }
    async getCursorInfo() {
        const sel = this.getSelProxy();
        const selType = sel.getType();
        const range = sel.getRange();
        return {
            hasSelection: selType !== 1,
            selectedText: selType !== 1 ? (range.getText() ?? "") : "",
            start: range.getStart(),
            end: range.getEnd(),
        };
    }
    async insertFile(path) {
        this.collapseSelection();
        const range = this.getSelProxy().getRange();
        range.insertFile(path);
    }
}
//# sourceMappingURL=word-cursor.js.map