import { HeaderFooterProxy } from "./header-footer-proxy.js";
export class SectionProxy {
    rawSection;
    deps;
    constructor(rawSection, deps) {
        this.rawSection = rawSection;
        this.deps = deps;
    }
    get raw() { return this.rawSection; }
    getHeader(index = 1) {
        try {
            const hdr = this.rawSection.Headers.Item(index);
            return new HeaderFooterProxy(hdr, this.deps);
        }
        catch {
            this.deps.log?.("debug", "SectionProxy.getHeader failed");
            return new HeaderFooterProxy({}, this.deps);
        }
    }
    getFooter(index = 1) {
        try {
            const ftr = this.rawSection.Footers.Item(index);
            return new HeaderFooterProxy(ftr, this.deps);
        }
        catch {
            this.deps.log?.("debug", "SectionProxy.getFooter failed");
            return new HeaderFooterProxy({}, this.deps);
        }
    }
    getPageSetup() {
        try {
            return this.rawSection.PageSetup;
        }
        catch {
            return {};
        }
    }
}
//# sourceMappingURL=section-proxy.js.map