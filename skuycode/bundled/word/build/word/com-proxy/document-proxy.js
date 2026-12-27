import { CollectionProxy } from "./collection-proxy.js";
import { SectionProxy } from "./section-proxy.js";
export class DocumentProxy {
    rawDoc;
    session;
    constructor(rawDoc, session) {
        this.rawDoc = rawDoc;
        this.session = session;
    }
    get raw() {
        return this.rawDoc;
    }
    getName() {
        try {
            return this.rawDoc.Name;
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getName failed");
            return "未命名文档";
        }
    }
    getFullName() {
        try {
            return this.rawDoc.FullName;
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getFullName failed");
            return undefined;
        }
    }
    getPath() {
        try {
            return this.rawDoc.Path;
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getPath failed");
            return undefined;
        }
    }
    getSaved() {
        try {
            return this.rawDoc.Saved;
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getSaved failed");
            return true;
        }
    }
    getContent() {
        try {
            const content = this.rawDoc.Content;
            return this.session.wrapRange(content);
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getContent failed");
            return this.session.wrapRange({});
        }
    }
    getParagraphs() {
        try {
            return new CollectionProxy(this.rawDoc.Paragraphs, (raw) => raw);
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getParagraphs failed");
            return new CollectionProxy({}, (raw) => raw);
        }
    }
    getSections() {
        const sd = {
            getSelectionProxy: () => this.session.getSelectionProxy(),
            wrapRange: (r) => this.session.wrapRange(r),
            log: (level, msg) => this.session.log?.(level, msg),
        };
        try {
            return new CollectionProxy(this.rawDoc.Sections, (raw) => new SectionProxy(raw, sd));
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getSections failed");
            return new CollectionProxy({}, (raw) => new SectionProxy(raw, sd));
        }
    }
    getTables() {
        try {
            const raw = this.rawDoc.Tables;
            const base = new CollectionProxy(raw, (r) => r);
            return Object.assign(base, {
                add: (range, rows, cols) => {
                    try {
                        return raw.Add(range, rows, cols);
                    }
                    catch {
                        this.session.log?.("debug", "DocumentProxy.Tables.add failed");
                        return {};
                    }
                },
            });
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getTables failed");
            const base = new CollectionProxy({}, (r) => r);
            return Object.assign(base, { add: () => ({}) });
        }
    }
    getBookmarks() {
        try {
            const raw = this.rawDoc.Bookmarks;
            const base = new CollectionProxy(raw, (r) => r);
            return Object.assign(base, {
                add: (name, range) => {
                    try {
                        return raw.Add(name, range);
                    }
                    catch {
                        this.session.log?.("debug", "DocumentProxy.Bookmarks.add failed");
                        return {};
                    }
                },
            });
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getBookmarks failed");
            const base = new CollectionProxy({}, (r) => r);
            return Object.assign(base, { add: () => ({}) });
        }
    }
    getStyles() {
        try {
            const raw = this.rawDoc.Styles;
            const base = new CollectionProxy(raw, (r) => r);
            return Object.assign(base, {
                itemByName: (name) => {
                    try {
                        return raw.Item(name);
                    }
                    catch {
                        this.session.log?.("debug", "DocumentProxy.Styles.itemByName failed");
                        return {};
                    }
                },
            });
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getStyles failed");
            const base = new CollectionProxy({}, (r) => r);
            return Object.assign(base, { itemByName: () => ({}) });
        }
    }
    getInlineShapes() {
        try {
            const raw = this.rawDoc.InlineShapes;
            const base = new CollectionProxy(raw, (r) => r);
            return Object.assign(base, {
                addPicture: (path) => {
                    try {
                        return raw.AddPicture(path);
                    }
                    catch {
                        this.session.log?.("debug", "DocumentProxy.InlineShapes.addPicture failed");
                        return {};
                    }
                },
                addChart2: (style, type, range) => {
                    try {
                        return raw.AddChart2(style, type, range);
                    }
                    catch {
                        this.session.log?.("debug", "DocumentProxy.InlineShapes.addChart2 failed");
                        return {};
                    }
                },
                addHorizontalLineStandard: () => {
                    try {
                        ;
                        raw.AddHorizontalLineStandard();
                    }
                    catch {
                        this.session.log?.("warn", "DocumentProxy op failed");
                    }
                },
                addTextbox: (orientation, left, top, width, height) => {
                    try {
                        return raw.AddTextbox(orientation, left, top, width, height);
                    }
                    catch {
                        this.session.log?.("debug", "DocumentProxy.InlineShapes.addTextbox failed");
                        return {};
                    }
                },
            });
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getInlineShapes failed");
            const base = new CollectionProxy({}, (r) => r);
            return Object.assign(base, { addPicture: () => ({}), addChart2: () => ({}), addHorizontalLineStandard: () => { }, addTextbox: () => ({}) });
        }
    }
    getComments() {
        try {
            const raw = this.rawDoc.Comments;
            const base = new CollectionProxy(raw, (r) => r);
            return Object.assign(base, {
                add: (range, text) => {
                    try {
                        return raw.Add(range, text);
                    }
                    catch {
                        this.session.log?.("debug", "DocumentProxy.Comments.add failed");
                        return undefined;
                    }
                },
            });
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getComments failed");
            const base = new CollectionProxy({}, (r) => r);
            return Object.assign(base, { add: () => { } });
        }
    }
    getFootnotes() {
        try {
            const raw = this.rawDoc.Footnotes;
            const base = new CollectionProxy(raw, (r) => r);
            return Object.assign(base, {
                add: (range, text) => {
                    try {
                        return raw.Add(range, text);
                    }
                    catch {
                        this.session.log?.("debug", "DocumentProxy.Footnotes.add failed");
                        return undefined;
                    }
                },
            });
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getFootnotes failed");
            const base = new CollectionProxy({}, (r) => r);
            return Object.assign(base, { add: () => { } });
        }
    }
    getRevisions() {
        try {
            const raw = this.rawDoc.Revisions;
            const base = new CollectionProxy(raw, (r) => r);
            return Object.assign(base, {
                acceptAll: () => {
                    try {
                        ;
                        raw.AcceptAll();
                    }
                    catch {
                        this.session.log?.("warn", "DocumentProxy op failed");
                    }
                },
                rejectAll: () => {
                    try {
                        ;
                        raw.RejectAll();
                    }
                    catch {
                        this.session.log?.("warn", "DocumentProxy op failed");
                    }
                },
            });
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getRevisions failed");
            const base = new CollectionProxy({}, (r) => r);
            return Object.assign(base, { acceptAll: () => { }, rejectAll: () => { } });
        }
    }
    getHyperlinks() {
        try {
            const raw = this.rawDoc.Hyperlinks;
            const base = new CollectionProxy(raw, (r) => r);
            return Object.assign(base, {
                add: (anchor, address, subAddress, screenTip, textToDisplay) => {
                    try {
                        return raw.Add(anchor, address, subAddress, screenTip, textToDisplay);
                    }
                    catch {
                        this.session.log?.("debug", "DocumentProxy.Hyperlinks.add failed");
                        return {};
                    }
                },
            });
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getHyperlinks failed");
            const base = new CollectionProxy({}, (r) => r);
            return Object.assign(base, { add: () => ({}) });
        }
    }
    getBuiltInDocumentProperties() {
        try {
            const raw = this.rawDoc.BuiltInDocumentProperties;
            const base = new CollectionProxy(raw, (r) => r);
            return Object.assign(base, {
                itemByName: (name) => {
                    try {
                        return raw.Item(name);
                    }
                    catch {
                        this.session.log?.("debug", "DocumentProxy.BuiltInDocumentProperties.itemByName failed");
                        return {};
                    }
                },
            });
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getBuiltInDocumentProperties failed");
            const base = new CollectionProxy({}, (r) => r);
            return Object.assign(base, { itemByName: () => ({}) });
        }
    }
    getPageSetup() {
        try {
            return this.rawDoc.PageSetup ?? {};
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getPageSetup failed");
            return {};
        }
    }
    getTrackRevisions() {
        try {
            return this.rawDoc.TrackRevisions;
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getTrackRevisions failed");
            return false;
        }
    }
    setTrackRevisions(v) {
        try {
            this.rawDoc.TrackRevisions = v;
        }
        catch {
            this.session.log?.("warn", "DocumentProxy op failed");
        }
    }
    getRange(start, end) {
        try {
            const raw = this.rawDoc.Range(start, end);
            return this.session.wrapRange(raw);
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getRange failed");
            return this.session.wrapRange({});
        }
    }
    select() {
        try {
            ;
            this.rawDoc.Select();
        }
        catch {
            this.session.log?.("warn", "DocumentProxy op failed");
        }
    }
    save() {
        try {
            ;
            this.rawDoc.Save();
        }
        catch {
            this.session.log?.("warn", "DocumentProxy op failed");
        }
    }
    saveAs(path, format) {
        try {
            if (format != null) {
                ;
                this.rawDoc.SaveAs(path, format);
            }
            else {
                ;
                this.rawDoc.SaveAs(path);
            }
        }
        catch {
            this.session.log?.("warn", "DocumentProxy op failed");
        }
    }
    close() {
        try {
            ;
            this.rawDoc.Close();
        }
        catch {
            this.session.log?.("warn", "DocumentProxy op failed");
        }
    }
    exportAsFixedFormat(path, format) {
        try {
            ;
            this.rawDoc.ExportAsFixedFormat(path, format);
        }
        catch {
            this.session.log?.("warn", "DocumentProxy op failed");
        }
    }
    computeStatistics(type) {
        try {
            return this.rawDoc.ComputeStatistics(type);
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.computeStatistics failed");
            return 0;
        }
    }
    getTablesOfContents() {
        try {
            return this.rawDoc.TablesOfContents;
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getTablesOfContents failed");
            return {};
        }
    }
    getShapes() {
        try {
            return this.rawDoc.Shapes;
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getShapes failed");
            return {};
        }
    }
    getLists() {
        try {
            return this.rawDoc.Lists;
        }
        catch {
            this.session.log?.("debug", "DocumentProxy.getLists failed");
            return {};
        }
    }
    undo() {
        try {
            ;
            this.rawDoc.Undo();
        }
        catch {
            this.session.log?.("warn", "DocumentProxy op failed");
        }
    }
    redo() {
        try {
            ;
            this.rawDoc.Redo();
        }
        catch {
            this.session.log?.("warn", "DocumentProxy op failed");
        }
    }
}
//# sourceMappingURL=document-proxy.js.map