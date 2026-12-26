import { ContextSanitizer } from "./context-sanitizer.js";
import { WordMcpError } from "../security/errors.js";
export class WordBase {
    session;
    cursor;
    constructor(session, cursor) {
        this.session = session;
        this.cursor = cursor ?? new ContextSanitizer(session);
    }
    getSelProxy() {
        this.cursor.markSelectionRead();
        return this.session.getSelectionProxy();
    }
    getDocProxy() {
        return this.session.getDocProxy();
    }
    numOrEnum(val, map) {
        if (typeof val === "string") {
            const found = map[val];
            if (found !== undefined)
                return found;
            const num = Number(val);
            if (!isNaN(num))
                return num;
            return 0;
        }
        return val;
    }
    requireSelection() {
        const sel = this.getSelProxy();
        const start = sel.getStart();
        const end = sel.getEnd();
        if (start === end)
            throw new WordMcpError("No text is selected", "NO_SELECTION", false, "Use word_select_all(), word_select_text(), word_find_text(), or word_select_current({scope:\"word\"}) first.");
    }
    getWord() {
        return this.session.comCall(() => this.session.application);
    }
    collapseSelection() {
        this.cursor.ensureMainBody();
    }
    goToEnd() {
        this.cursor.goToEnd();
    }
    sleep = (ms) => new Promise(r => setTimeout(r, ms));
}
//# sourceMappingURL=word-base.js.map