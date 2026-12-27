import { CollectionProxy } from "./collection-proxy.js";
class FieldProxy {
    rawField;
    constructor(rawField) {
        this.rawField = rawField;
    }
    get type() {
        try {
            return this.rawField.Type;
        }
        catch {
            return -1;
        }
    }
    delete() {
        try {
            ;
            this.rawField.Delete();
        }
        catch { /* ignore */ }
    }
}
export class HeaderFooterProxy {
    rawHF;
    deps;
    constructor(rawHF, deps) {
        this.rawHF = rawHF;
        this.deps = deps;
    }
    get raw() { return this.rawHF; }
    select() {
        this.getRange().select();
    }
    clearContent() {
        this.select();
        try {
            this.deps.getSelectionProxy().delete();
        }
        catch {
            this.deps.log?.("warn", "HeaderFooterProxy.clearContent failed");
        }
    }
    typeText(text) {
        try {
            this.deps.getSelectionProxy().typeText(text);
        }
        catch {
            this.deps.log?.("error", "HeaderFooterProxy.typeText failed");
        }
    }
    setAlignment(align) {
        try {
            const pf = this.deps.getSelectionProxy().getParagraphFormat();
            pf.Alignment = align;
        }
        catch {
            this.deps.log?.("warn", "HeaderFooterProxy.setAlignment failed");
        }
    }
    setContent(text, alignment) {
        this.clearContent();
        if (alignment != null)
            this.setAlignment(alignment);
        if (text)
            this.typeText(text);
    }
    getEnd() {
        return this.getRange().getEnd();
    }
    getText() {
        return this.getRange().getText();
    }
    getRange() {
        try {
            const rng = this.rawHF.Range;
            return this.deps.wrapRange(rng);
        }
        catch {
            this.deps.log?.("debug", "HeaderFooterProxy.getRange failed");
            return this.deps.wrapRange({});
        }
    }
    getFields() {
        const rawFields = this.rawHF.Fields;
        if (!rawFields) {
            return new CollectionProxy({}, () => ({ type: -1, delete: () => { } }));
        }
        return new CollectionProxy(rawFields, (raw) => new FieldProxy(raw));
    }
    getPageNumbersCount() {
        try {
            const pn = this.rawHF.PageNumbers;
            return pn.Count;
        }
        catch {
            return 0;
        }
    }
    setPageNumbersAlignment(val) {
        try {
            const pn = this.rawHF.PageNumbers;
            if (pn.Count > 0) {
                pn.Item(1).Alignment = val;
            }
        }
        catch {
            this.deps.log?.("warn", "HeaderFooterProxy.setPageNumbersAlignment failed");
        }
    }
}
//# sourceMappingURL=header-footer-proxy.js.map