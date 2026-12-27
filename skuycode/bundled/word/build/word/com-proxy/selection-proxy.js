export class SelectionProxy {
    rawSel;
    session;
    constructor(rawSel, session) {
        this.rawSel = rawSel;
        this.session = session;
    }
    get raw() {
        return this.rawSel;
    }
    getStart() {
        try {
            return this.rawSel.Start;
        }
        catch {
            this.session.log?.("debug", "SelectionProxy.getStart failed");
            return 0;
        }
    }
    getEnd() {
        try {
            return this.rawSel.End;
        }
        catch {
            this.session.log?.("debug", "SelectionProxy.getEnd failed");
            return 0;
        }
    }
    getStoryType() {
        try {
            return this.rawSel.StoryType;
        }
        catch {
            this.session.log?.("debug", "SelectionProxy.getStoryType failed");
            return 1;
        }
    }
    getStyle() {
        try {
            return this.rawSel.Style;
        }
        catch {
            this.session.log?.("debug", "SelectionProxy.getStyle failed");
            return "";
        }
    }
    setStyle(v) {
        try {
            this.rawSel.Style = v;
        }
        catch {
            this.session.log?.("warn", "SelectionProxy.setStyle failed");
        }
    }
    getType() {
        try {
            return this.rawSel.Type;
        }
        catch {
            this.session.log?.("debug", "SelectionProxy.getType failed");
            return 1;
        }
    }
    typeText(text) {
        try {
            ;
            this.rawSel.TypeText(text);
        }
        catch {
            this.session.log?.("error", "SelectionProxy.typeText failed");
        }
    }
    typeParagraph() {
        try {
            ;
            this.rawSel.TypeParagraph();
        }
        catch {
            this.session.log?.("error", "SelectionProxy.typeParagraph failed");
        }
    }
    typeBackspace() {
        try {
            ;
            this.rawSel.TypeBackspace();
        }
        catch {
            this.session.log?.("warn", "SelectionProxy op failed");
        }
    }
    collapse(direction) {
        try {
            ;
            this.rawSel.Collapse(direction ?? 0);
        }
        catch {
            this.session.log?.("warn", "SelectionProxy op failed");
        }
    }
    /** CAUTION: EndKey(wdStory) may not move past a table when the cursor is inside one.
     *  Use Document.Range(tableEnd, tableEnd).select() for reliable cursor movement past tables. */
    endKey(unit) {
        try {
            ;
            this.rawSel.EndKey(unit);
        }
        catch {
            this.session.log?.("warn", "SelectionProxy op failed");
        }
    }
    moveStart(unit, count) {
        try {
            ;
            this.rawSel.MoveStart(unit, count ?? 1);
        }
        catch {
            this.session.log?.("warn", "SelectionProxy op failed");
        }
    }
    homeKey(unit) {
        try {
            ;
            this.rawSel.HomeKey(unit);
        }
        catch {
            this.session.log?.("warn", "SelectionProxy op failed");
        }
    }
    wholeStory() {
        try {
            ;
            this.rawSel.WholeStory();
        }
        catch {
            this.session.log?.("warn", "SelectionProxy op failed");
        }
    }
    delete() {
        try {
            ;
            this.rawSel.Delete();
        }
        catch {
            this.session.log?.("warn", "SelectionProxy op failed");
        }
    }
    copy() {
        try {
            ;
            this.rawSel.Copy();
        }
        catch {
            this.session.log?.("warn", "SelectionProxy op failed");
        }
    }
    cut() {
        try {
            ;
            this.rawSel.Cut();
        }
        catch {
            this.session.log?.("warn", "SelectionProxy op failed");
        }
    }
    paste() {
        try {
            ;
            this.rawSel.Paste();
        }
        catch {
            this.session.log?.("warn", "SelectionProxy op failed");
        }
    }
    select() {
        try {
            ;
            this.rawSel.Select();
        }
        catch {
            this.session.log?.("warn", "SelectionProxy op failed");
        }
    }
    expand(unit) {
        try {
            ;
            this.rawSel.Expand(unit);
        }
        catch {
            this.session.log?.("warn", "SelectionProxy op failed");
        }
    }
    goTo(what, which, count) {
        try {
            return this.rawSel.GoTo(what, which ?? 1, count ?? 1);
        }
        catch {
            this.session.log?.("warn", "SelectionProxy.goTo failed");
            return {};
        }
    }
    insertBreak(type) {
        try {
            ;
            this.rawSel.InsertBreak(type);
        }
        catch {
            this.session.log?.("error", "SelectionProxy.insertBreak failed");
        }
    }
    getRange() {
        try {
            const raw = this.rawSel.Range;
            return this.session.wrapRange(raw);
        }
        catch {
            this.session.log?.("debug", "SelectionProxy.getRange failed");
            return this.session.wrapRange({});
        }
    }
    getInformation(type) {
        try {
            return this.rawSel.Information(type);
        }
        catch {
            this.session.log?.("debug", "SelectionProxy.getInformation failed");
            return false;
        }
    }
    addHorizontalLine() {
        try {
            ;
            this.rawSel.InlineShapes.AddHorizontalLineStandard();
        }
        catch {
            this.session.log?.("warn", "SelectionProxy op failed");
        }
    }
    getFind() {
        try {
            return this.rawSel.Find;
        }
        catch {
            this.session.log?.("debug", "SelectionProxy.getFind failed");
            return {};
        }
    }
    getFont() {
        try {
            return this.rawSel.Font;
        }
        catch {
            this.session.log?.("debug", "SelectionProxy.getFont failed");
            return {};
        }
    }
    getParagraphFormat() {
        try {
            return this.rawSel.ParagraphFormat;
        }
        catch {
            this.session.log?.("debug", "SelectionProxy.getParagraphFormat failed");
            return {};
        }
    }
    getInlineShapes() {
        try {
            return this.rawSel.InlineShapes;
        }
        catch {
            this.session.log?.("debug", "SelectionProxy.getInlineShapes failed");
            return {};
        }
    }
    getTables() {
        try {
            return this.rawSel.Tables;
        }
        catch {
            this.session.log?.("debug", "SelectionProxy.getTables failed");
            return {};
        }
    }
    getShapeRange() {
        try {
            return this.rawSel.ShapeRange;
        }
        catch {
            this.session.log?.("debug", "SelectionProxy.getShapeRange failed");
            return {};
        }
    }
}
//# sourceMappingURL=selection-proxy.js.map