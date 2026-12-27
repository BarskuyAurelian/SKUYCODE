import { WordMcpError } from "../security/errors.js";
export class ContextSanitizer {
    session;
    static WD_WITHIN_TABLE = 12;
    wasInNonBody = false;
    cachedStart = -1;
    cachedEnd = -1;
    collapseReady = false;
    constructor(session) {
        this.session = session;
    }
    // ===================== Static text sanitizers =====================
    static sanitizeText(text) {
        return text.replace(/[\x00-\x08\x0B\x0C\x0E-\x1F]/g, "");
    }
    static stripBel(text) {
        return text.replace(/[\r\x07]+$/, "");
    }
    // ===================== Cursor context management =====================
    ensureMainBody() {
        try {
            if (this.collapseReady)
                return;
            const sel = this.getSelection();
            const storyType = sel.getStoryType();
            if (storyType === 1) {
                const start = sel.getStart();
                const end = sel.getEnd();
                if (start === this.cachedStart && end === this.cachedEnd) {
                    this.collapseReady = true;
                    return;
                }
                this.cachedStart = start;
                this.cachedEnd = end;
            }
            const doc = this.session.activeDoc ?? this.getWord().ActiveDocument;
            if (!doc)
                return;
            if (storyType !== 1) {
                const contentEnd = this.session.getDocProxy().getContent().getEnd();
                const endRange = this.session.getDocProxy().getRange(contentEnd, contentEnd);
                endRange.select();
                this.getSelection().collapse(0);
                this.wasInNonBody = true;
                return;
            }
            if (this.wasInNonBody) {
                sel.typeParagraph();
                this.wasInNonBody = false;
            }
            try {
                if (sel.getInformation(ContextSanitizer.WD_WITHIN_TABLE)) {
                    const table = sel.getTables().Item(1);
                    // Use Document.Range to position cursor AFTER the table.
                    // Range.Next() guarantees the cursor lands outside table structure.
                    // Fallback: InsertParagraph at document end creates new paragraph outside table.
                    const rawTableRange = table.Range;
                    const nextRange = rawTableRange.Next();
                    if (nextRange) {
                        const nextStart = nextRange.Start;
                        if (typeof nextStart === "number") {
                            this.session.getDocProxy().getRange(nextStart, nextStart).select();
                            this.getSelection().collapse(0);
                        }
                        else {
                            throw new Error("no next range start");
                        }
                    }
                    else {
                        throw new Error("no content after table");
                    }
                    this.cachedStart = -1;
                    this.cachedEnd = -1;
                    this.collapseReady = false;
                }
            }
            catch { /* table check may fail */ }
            try {
                const shapes = sel.getShapeRange();
                if (shapes && shapes.Count > 0) {
                    const contentEnd = this.session.getDocProxy().getContent().getEnd();
                    const endRange = this.session.getDocProxy().getRange(contentEnd, contentEnd);
                    endRange.select();
                    this.getSelection().collapse(0);
                }
            }
            catch { /* shape check may fail */ }
        }
        catch (e) {
            this.session.logger?.warn({ err: e }, "ensureMainBody failed");
        }
    }
    markInBody() {
        this.wasInNonBody = false;
        this.collapseReady = false;
    }
    markSelectionRead() {
        this.collapseReady = false;
    }
    goToEnd() {
        try {
            if (!this.session.activeDoc)
                return;
            const doc = this.session.getDocProxy();
            const end = doc.getContent().getEnd();
            doc.getRange(end, end).select();
        }
        catch (e) {
            this.session.logger?.warn({ err: e }, "goToEnd failed");
        }
    }
    reset() {
        this.cachedStart = -1;
        this.cachedEnd = -1;
        this.collapseReady = false;
        this.wasInNonBody = false;
    }
    // ===================== Private COM helpers =====================
    getSelection() {
        this.collapseReady = false;
        const sel = this.session.getSelectionProxy();
        if (!sel) {
            throw new WordMcpError("COM Selection proxy returned null — Word COM connection may be transiently unavailable", "COM_SELECTION_NULL", true, "The operation will be retried automatically. If the problem persists, close Word and try again.");
        }
        return sel;
    }
    getWord() {
        return this.session.comCall(() => this.session.application);
    }
}
//# sourceMappingURL=context-sanitizer.js.map