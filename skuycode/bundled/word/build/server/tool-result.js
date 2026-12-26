export function isToolResponse(v) {
    return typeof v === "object" && v !== null && "text" in v && typeof v.text === "string";
}
//# sourceMappingURL=tool-result.js.map