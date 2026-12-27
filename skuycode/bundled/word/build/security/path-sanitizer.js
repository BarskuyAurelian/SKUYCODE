import { resolve, normalize, relative, parse } from "node:path";
import { existsSync, statSync } from "node:fs";
import { PathSecurityError } from "./errors.js";
export class PathSanitizer {
    policy;
    constructor(policy) {
        this.policy = policy;
    }
    resolveAndValidate(rawPath) {
        const resolved = resolve(normalize(rawPath.trim()));
        this.rejectIfTraversal(rawPath, resolved);
        this.rejectIfSpecialDevicePath(rawPath);
        this.rejectIfNetworkPath(resolved);
        this.rejectIfBlocklisted(resolved);
        if (this.policy.allowedDirectories.length > 0) {
            this.rejectIfNotAllowed(resolved);
        }
        return resolved;
    }
    validateForRead(rawPath) {
        const resolved = this.resolveAndValidate(rawPath);
        if (!existsSync(resolved)) {
            throw new PathSecurityError(`File does not exist: ${resolved}`);
        }
        const stats = statSync(resolved);
        if (!stats.isFile()) {
            throw new PathSecurityError(`Not a file: ${resolved}`);
        }
        if (stats.size > this.policy.maxFileSize) {
            throw new PathSecurityError(`File too large: ${stats.size} bytes (max ${this.policy.maxFileSize} bytes)`);
        }
        return resolved;
    }
    validateForWrite(rawPath) {
        const resolved = this.resolveAndValidate(rawPath);
        return resolved;
    }
    rejectIfTraversal(rawPath, resolved) {
        const cwd = process.cwd();
        if (rawPath.includes("..") || rawPath.startsWith("~") || rawPath.includes("\\~") || rawPath.includes("/~")) {
            const resRoot = parse(resolved).root;
            const cwdRoot = parse(cwd).root;
            if (resRoot !== cwdRoot) {
                throw new PathSecurityError(`Cross-drive path not allowed: ${resolved}`);
            }
            const rel = relative(cwd, resolved);
            if (rel.startsWith("..")) {
                throw new PathSecurityError(`Path traversal detected: ${resolved}`);
            }
        }
    }
    rejectIfNetworkPath(resolved) {
        if (!this.policy.allowNetworkPaths) {
            if (resolved.startsWith("\\\\") || resolved.startsWith("//")) {
                throw new PathSecurityError(`Network paths not allowed: ${resolved}`);
            }
        }
    }
    rejectIfBlocklisted(resolved) {
        const blocklist = [
            /^[a-zA-Z]:\\windows(\\|$)/i,
            /^[a-zA-Z]:\\program files(\\|$)/i,
            /^[a-zA-Z]:\\program files \(x86\)(\\|$)/i,
            /^[a-zA-Z]:\\programdata(\\|$)/i,
        ];
        for (const pattern of blocklist) {
            if (pattern.test(resolved)) {
                throw new PathSecurityError(`Access to system directory blocked: ${resolved}`);
            }
        }
    }
    rejectIfSpecialDevicePath(rawPath) {
        if (rawPath.startsWith("\\\\.") || rawPath.startsWith("\\\\.\\") ||
            rawPath.startsWith("\\\\?\\") || rawPath.startsWith("\\??\\")) {
            throw new PathSecurityError(`Device path not allowed: ${rawPath}`);
        }
        const normal = rawPath.replace(/\//g, "\\");
        const fileName = normal.split("\\").pop() ?? normal;
        if (fileName.includes(":") && normal !== fileName) {
            throw new PathSecurityError(`Alternate data stream not allowed: ${rawPath}`);
        }
    }
    rejectIfNotAllowed(resolved) {
        const allowed = this.policy.allowedDirectories.map((d) => resolve(normalize(d)));
        const isAllowed = allowed.some((dir) => resolved.startsWith(dir));
        if (!isAllowed) {
            throw new PathSecurityError(`Path not in allowed directories: ${resolved}`);
        }
    }
}
//# sourceMappingURL=path-sanitizer.js.map