export class RangeProxy {
    rawRange;
    session;
    constructor(rawRange, session) {
        this.rawRange = rawRange;
        this.session = session;
    }
    get raw() {
        return this.rawRange;
    }
    getText() {
        try {
            return this.rawRange.Text;
        }
        catch {
            this.session.log?.("debug", "RangeProxy.getText failed");
            return "";
        }
    }
    setText(val) {
        try {
            this.rawRange.Text = val;
        }
        catch {
            this.session.log?.("warn", "RangeProxy op failed");
        }
    }
    getStart() {
        try {
            return this.rawRange.Start;
        }
        catch {
            this.session.log?.("debug", "RangeProxy.getStart/End failed");
            return 0;
        }
    }
    getEnd() {
        try {
            return this.rawRange.End;
        }
        catch {
            this.session.log?.("debug", "RangeProxy.getStart/End failed");
            return 0;
        }
    }
    setStart(v) {
        try {
            this.rawRange.Start = v;
        }
        catch {
            this.session.log?.("warn", "RangeProxy op failed");
        }
    }
    setEnd(v) {
        try {
            this.rawRange.End = v;
        }
        catch {
            this.session.log?.("warn", "RangeProxy op failed");
        }
    }
    setRange(start, end) {
        try {
            ;
            this.rawRange.SetRange(start, end);
        }
        catch {
            this.session.log?.("warn", "RangeProxy op failed");
        }
    }
    getBold() {
        try {
            return this.rawRange.Bold;
        }
        catch {
            this.session.log?.("debug", "RangeProxy.getBold/Italic failed");
            return undefined;
        }
    }
    setBold(val) {
        try {
            this.rawRange.Bold = val;
        }
        catch {
            this.session.log?.("warn", "RangeProxy op failed");
        }
    }
    getItalic() {
        try {
            return this.rawRange.Italic;
        }
        catch {
            this.session.log?.("debug", "RangeProxy.getBold/Italic failed");
            return undefined;
        }
    }
    setItalic(val) {
        try {
            this.rawRange.Italic = val;
        }
        catch {
            this.session.log?.("warn", "RangeProxy op failed");
        }
    }
    select() {
        try {
            ;
            this.rawRange.Select();
        }
        catch {
            this.session.log?.("warn", "RangeProxy op failed");
        }
    }
    duplicate() {
        try {
            const raw = this.rawRange.Duplicate;
            return this.session.wrapRange(raw);
        }
        catch {
            this.session.log?.("debug", "RangeProxy.duplicate failed");
            return this.session.wrapRange({});
        }
    }
    getFind() {
        return this.rawRange.Find;
    }
    getFont() {
        return this.rawRange.Font;
    }
    getParagraphFormat() {
        return this.rawRange.ParagraphFormat;
    }
    getShading() {
        return this.rawRange.Shading;
    }
    getListFormat() {
        return this.rawRange.ListFormat;
    }
    getHyperlinks() {
        return this.rawRange.Hyperlinks;
    }
    insertFile(path) {
        try {
            ;
            this.rawRange.InsertFile(path);
        }
        catch {
            this.session.log?.("warn", "RangeProxy op failed");
        }
    }
    convertToTable(separator) {
        try {
            return this.rawRange.ConvertToTable(separator);
        }
        catch {
            this.session.log?.("warn", "RangeProxy.convertToTable failed");
            return {};
        }
    }
    addField(type) {
        try {
            ;
            this.rawRange.Fields.Add(this.rawRange, type);
        }
        catch {
            this.session.log?.("warn", "RangeProxy.addField failed");
        }
    }
}
//# sourceMappingURL=range-proxy.js.map