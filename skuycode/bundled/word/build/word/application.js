import { tmpdir } from "node:os";
import { join } from "node:path";
import { existsSync, copyFileSync } from "node:fs";
import { DocumentRegistry } from "./document-registry.js";
import { WordMcpError } from "../security/errors.js";
import { normalizePath } from "./types.js";
const FORMAT_EXT_MAP = {
    ".docx": 16, ".doc": 0, ".pdf": 17, ".rtf": 6, ".txt": 2,
    ".htm": 8, ".html": 8, ".mht": 9, ".mhtml": 9, ".xml": 11,
    ".odt": 23, ".dotx": 15, ".dotm": 13, ".docm": 12,
};
const FORMAT_NAMES = {
    docx: 16, doc: 0, pdf: 17, rtf: 6, txt: 2,
    htm: 8, html: 8, mht: 9, mhtml: 9, xml: 11,
    odt: 23, dotx: 15, dotm: 13, docm: 12,
};
function formatForPath(p) {
    const ext = p.match(/\.(\w+)$/)?.[0]?.toLowerCase();
    return FORMAT_EXT_MAP[ext ?? ""] ?? 16;
}
export class WordApplicationManager {
    session;
    registry;
    constructor(session) {
        this.session = session;
        this.registry = new DocumentRegistry();
    }
    getWord() {
        return this.session.application;
    }
    tryGetWordSafe() {
        try {
            return this.session.application;
        }
        catch {
            return null;
        }
    }
    getDoc() {
        const doc = this.session.activeDoc ?? (() => { try {
            return this.getWord().ActiveDocument;
        }
        catch {
            return undefined;
        } })();
        if (!doc)
            throw new WordMcpError("No document is open", "NO_DOCUMENT", false, "Use word_document or word_stream_start first.");
        return doc;
    }
    adoptDocument(path, doc) {
        this.session.setActiveDoc(doc);
        this.session.setActiveDocPath(path || null);
        if (path && !this.registry.isOpen(path)) {
            this.registry.register(path, doc);
        }
    }
    isDocumentActive() {
        return this.session.activeDoc !== null;
    }
    getActiveDocumentName() {
        const doc = this.session.activeDoc;
        return doc ? doc.Name : null;
    }
    isPathOpenInWord(path) {
        const word = this.tryGetWordSafe();
        if (!word)
            return null;
        const keyPath = normalizePath(path);
        const docs = word.Documents;
        for (let i = 1; i <= docs.Count; i++) {
            const doc = docs.Item(i);
            try {
                const raw = doc.FullName ?? "";
                if (!raw)
                    continue;
                const fp = normalizePath(raw);
                if (fp === keyPath)
                    return doc;
            }
            catch { /* skip stale */ }
        }
        return null;
    }
    async getStatus(resolvedPath) {
        const word = this.tryGetWordSafe();
        if (!word) {
            return { wordRunning: false, activeDocument: null, openDocuments: [], trackedByRegistry: [] };
        }
        // 轻量 COM 探针：检测 Word 是否被弹窗阻塞（RPC_E_CALL_REJECTED）
        try {
            const _ = word.DisplayAlerts;
        }
        catch (e) {
            const code = e?.number ?? e?.code;
            if (typeof code === "number" && code === 0x80010005) {
                return { wordRunning: true, dialogBlocked: true, activeDocument: null, openDocuments: [], trackedByRegistry: [] };
            }
        }
        const openDocuments = [];
        let activeDocument = null;
        const docs = word.Documents;
        const comActiveDoc = word.ActiveDocument;
        const cachedActiveDoc = this.session.activeDoc;
        for (let i = 1; i <= docs.Count; i++) {
            const doc = docs.Item(i);
            try {
                const name = doc.Name;
                const fullName = doc.FullName;
                const docPath = doc.Path;
                openDocuments.push({ name, fullName, path: docPath });
                const docFullName = doc.FullName ?? "";
                const comActiveFullName = comActiveDoc?.FullName ?? "";
                if (comActiveDoc && docFullName && docFullName === comActiveFullName) {
                    const saved = doc.Saved ?? false;
                    activeDocument = { name, fullName, path: docPath, saved };
                }
            }
            catch { /* skip stale */ }
        }
        if (!activeDocument && cachedActiveDoc && openDocuments.length > 0) {
            try {
                const name = cachedActiveDoc.Name;
                const fullName = cachedActiveDoc.FullName;
                activeDocument = { name, fullName, path: cachedActiveDoc.Path, saved: cachedActiveDoc.Saved ?? false };
            }
            catch { /* cached doc is stale */ }
        }
        this.registry.pruneStale();
        const trackedByRegistry = this.registry.listAll().map(e => ({ name: e.displayName, path: e.path }));
        let pathStatus;
        if (resolvedPath) {
            pathStatus = {
                path: resolvedPath,
                existsOnDisk: existsSync(resolvedPath),
                isOpenInWord: this.isPathOpenInWord(resolvedPath) !== null,
                isActive: activeDocument ? normalizePath(activeDocument.fullName) === normalizePath(resolvedPath) : false,
                isTrackedByRegistry: this.registry.isOpen(resolvedPath),
            };
        }
        return { wordRunning: true, activeDocument, openDocuments, trackedByRegistry, pathStatus };
    }
    async ensureDocument(path, title) {
        if (path) {
            const alreadyOpen = this.isPathOpenInWord(path);
            if (alreadyOpen) {
                this.session.setActiveDoc(alreadyOpen);
                this.session.setActiveDocPath(path);
                if (this.registry.isOpen(path)) {
                    this.registry.setActive(path);
                }
                else {
                    this.registry.register(path, alreadyOpen);
                }
                return "reused";
            }
            if (existsSync(path)) {
                await this.openDocument(path);
                return "opened";
            }
            throw new WordMcpError(`File does not exist: "${path}". Use word_stream_start to create a new document, or provide a path to an existing file.`, "FILE_NOT_FOUND", false, "Use word_get_status(path) to check available files, or word_stream_start to create a new document.");
        }
        if (this.session.activeDoc) {
            return "reused";
        }
        await this.createDocument();
        return "created";
    }
    async createDocument(params) {
        const w = this.getWord();
        try {
            ;
            w.Visible = true;
        }
        catch (e) {
            this.session.logger?.warn({ err: e }, "Visible=true failed");
        }
        const doc = this.session.comCall(() => {
            const docs = w.Documents;
            return docs.Add();
        });
        try {
            if (params?.title) {
                const props = doc.BuiltInDocumentProperties;
                props.Item("Title").Value = params.title;
            }
            if (params?.author) {
                const props = doc.BuiltInDocumentProperties;
                props.Item("Author").Value = params.author;
            }
        }
        catch {
            // Suppress property errors on some Word versions
        }
        this.session.setActiveDoc(doc);
        this.session.setActiveDocPath(null);
        const fullName = doc.FullName;
        if (fullName && fullName !== doc.Name) {
            this.registry.register(fullName, doc);
        }
        return { name: doc.Name, fullName };
    }
    async createDocumentFromTemplate(templatePath, params) {
        const w = this.getWord();
        try {
            ;
            w.Visible = true;
        }
        catch (e) {
            this.session.logger?.warn({ err: e }, "Visible=true failed");
        }
        const doc = this.session.comCall(() => {
            const docs = w.Documents;
            return docs.Add(templatePath);
        });
        try {
            if (params?.title) {
                const props = doc.BuiltInDocumentProperties;
                props.Item("Title").Value = params.title;
            }
            if (params?.author) {
                const props = doc.BuiltInDocumentProperties;
                props.Item("Author").Value = params.author;
            }
        }
        catch {
            // Suppress property errors on some Word versions
        }
        this.session.setActiveDoc(doc);
        this.session.setActiveDocPath(null);
        return { name: doc.Name, fullName: doc.FullName };
    }
    async openDocument(path) {
        const existing = this.registry.getByPath(path);
        if (existing) {
            try {
                const _ = existing.doc.Name;
                this.registry.setActive(path);
                this.session.setActiveDoc(existing.doc);
                this.session.setActiveDocPath(path);
                return { name: existing.displayName, fullName: existing.path };
            }
            catch {
                this.registry.unregister(path);
            }
        }
        const w = this.getWord();
        try {
            ;
            w.Visible = true;
        }
        catch (e) {
            this.session.logger?.warn({ err: e }, "Visible=true failed");
        }
        try {
            ;
            w.FileValidation = 2;
        }
        catch { /* some Word versions lack this */ }
        const doc = this.session.comCall(() => {
            const docs = w.Documents;
            return docs.Open(path);
        });
        try {
            ;
            doc.AutoUpdate = false;
        }
        catch { /* ignore */ }
        this.session.setActiveDoc(doc);
        this.session.setActiveDocPath(path);
        this.registry.register(path, doc);
        return { name: doc.Name, fullName: doc.FullName };
    }
    async saveDocument() {
        const doc = this.getDoc();
        const docPath = doc.Path;
        if (!docPath || docPath === "") {
            const tempPath = join(tmpdir(), "word-mcp-doc.docx");
            try {
                const bakPath = tempPath + ".bak";
                if (existsSync(tempPath)) {
                    copyFileSync(tempPath, bakPath);
                }
            }
            catch (e) {
                this.session.logger?.warn({ err: e }, "backup failed");
            }
            this.session.comCall(() => { ; doc.SaveAs(tempPath, 16); });
            this.session.setActiveDoc(doc);
            this.session.setActiveDocPath(tempPath);
        }
        else {
            const origPath = doc.FullName;
            try {
                const bakPath = origPath + ".bak";
                if (existsSync(origPath)) {
                    copyFileSync(origPath, bakPath);
                }
            }
            catch (e) {
                this.session.logger?.warn({ err: e }, "backup failed");
            }
            this.session.comCall(() => { ; doc.Save(); });
            this.session.setActiveDocPath(doc.FullName);
        }
    }
    async saveDocumentAs(path, format) {
        const doc = this.getDoc();
        const f = typeof format === "string" ? (FORMAT_NAMES[format] ?? formatForPath(path)) : format ?? formatForPath(path);
        try {
            const bakPath = path + ".bak";
            if (existsSync(path)) {
                copyFileSync(path, bakPath);
            }
        }
        catch (e) {
            this.session.logger?.warn({ err: e }, "backup failed");
        }
        this.session.comCall(() => { ; doc.SaveAs(path, f); });
        this.session.setActiveDoc(doc);
        this.session.setActiveDocPath(path);
        this.registry.register(path, doc);
        return { path };
    }
    async closeDocument(saveChanges) {
        const path = this.session.activeDocPath;
        const prevDoc = this.session.activeDoc;
        // 关闭 COM 文档；异常时仍然执行状态清理
        try {
            const doc = prevDoc ?? (() => {
                try {
                    return this.session.comCall(() => this.getWord().ActiveDocument);
                }
                catch {
                    return undefined;
                }
            })();
            if (doc) {
                this.session.comCall(() => { ; doc.Close(saveChanges ?? false); });
            }
        }
        catch {
            // COM close 异常 — 继续清理内存状态
        }
        // 清理已追踪的状态
        if (path)
            this.registry.unregister(path);
        this.session.setActiveDoc(null);
        this.session.setActiveDocPath(null);
        // 后处理：接管剩余文档（Count > 0 时自动切换 activeDoc）
        try {
            const word = this.getWord();
            const docs = word.Documents;
            if (docs.Count > 0) {
                const nextDoc = word.ActiveDocument;
                if (nextDoc) {
                    const nextPath = nextDoc.FullName ?? nextDoc.Name ?? "";
                    this.adoptDocument(nextPath, nextDoc);
                }
            }
            // Count == 0: 保留 Word 空白窗口（原生语义，不隐藏）
        }
        catch { /* ignore */ }
    }
    async quit() {
        this.registry.clear();
        this.session.quit();
    }
}
//# sourceMappingURL=application.js.map