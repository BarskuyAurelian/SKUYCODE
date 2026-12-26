import { normalizePath } from "./types.js";
export class DocumentRegistry {
    entries = new Map();
    activePath = null;
    register(path, doc) {
        const key = this.keyFor(path);
        this.entries.set(key, { doc, path, displayName: String(doc.Name ?? "unknown"), openedAt: Date.now() });
        this.activePath = key;
    }
    unregister(path) {
        const key = this.keyFor(path);
        this.entries.delete(key);
        if (this.activePath === key) {
            this.activePath = null;
        }
    }
    getByPath(path) {
        return this.entries.get(this.keyFor(path)) ?? null;
    }
    isOpen(path) {
        return this.entries.has(this.keyFor(path));
    }
    setActive(path) {
        const key = this.keyFor(path);
        if (this.entries.has(key)) {
            this.activePath = key;
        }
    }
    listAll() {
        return Array.from(this.entries.values());
    }
    clear() {
        this.entries.clear();
        this.activePath = null;
    }
    /**
     * Remove entries whose COM doc object is stale (e.g. closed via Word UI).
     */
    pruneStale() {
        for (const [key, entry] of this.entries) {
            try {
                const _ = entry.doc.Name;
            }
            catch {
                this.entries.delete(key);
                if (this.activePath === key)
                    this.activePath = null;
            }
        }
    }
    keyFor(p) {
        return normalizePath(p);
    }
}
//# sourceMappingURL=document-registry.js.map