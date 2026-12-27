/* eslint-disable */
import { createRequire } from "node:module";
const require = createRequire(import.meta.url);
const winax = require("winax");
let word = null;
function ensureWord() {
    if (word) {
        try {
            const _ = word.Version;
            return word;
        }
        catch {
            try {
                ;
                word.Quit();
            }
            catch { /* already gone */ }
            word = null;
        }
    }
    word = new winax.Object("Word.Application");
    return word;
}
function setChartData(params) {
    const w = ensureWord();
    const docs = w.Documents;
    let doc = null;
    for (let i = 1; i <= docs.Count; i++) {
        const d = docs.Item(i);
        const fullName = d.FullName || "";
        const name = d.Name || "";
        if (fullName && fullName.endsWith(params.docName)) {
            doc = d;
            break;
        }
        if (name === params.docName) {
            doc = d;
        }
    }
    if (!doc)
        throw new Error(`Document not found: ${params.docName}`);
    const inlineShapes = doc.InlineShapes;
    const shape = inlineShapes.Item(params.inlineIndex);
    const chart = shape.Chart;
    const sc = chart.SeriesCollection;
    while (sc.Count > 0) {
        sc.Item(1).Delete();
    }
    const headers = params.data[0];
    for (let c = 1; c < headers.length; c++) {
        const series = sc.NewSeries();
        series.Name = headers[c];
        const values = [];
        for (let r = 1; r < params.data.length; r++) {
            values.push(Number(params.data[r][c]));
        }
        series.Values = values;
        if (c === 1) {
            const cats = [];
            for (let r = 1; r < params.data.length; r++) {
                cats.push(String(params.data[r][0]));
            }
            series.XValues = cats;
        }
    }
    const seriesCount = params.data[0] ? params.data[0].length - 1 : 0;
    return { ok: true, series: seriesCount };
}
process.on("message", (msg) => {
    const task = msg;
    if (task.params == null) {
        if (task.id === -1) {
            if (word) {
                try {
                    ;
                    word.Quit();
                }
                catch (e) {
                    console.warn("[chart-data-worker] Word.Quit failed on shutdown:", e);
                }
                word = null;
            }
            process.exit(0);
        }
        return;
    }
    try {
        const result = setChartData(task.params);
        process.send({ id: task.id, result });
    }
    catch (err) {
        process.send({ id: task.id, error: err?.message ?? String(err) });
    }
});
process.on("uncaughtException", (err) => {
    try {
        process.send({ id: -2, error: err.message });
    }
    catch { /* parent may be gone */ }
    if (word) {
        try {
            ;
            word.Quit();
        }
        catch { /* Word may be gone */ }
        word = null;
    }
    process.exit(1);
});
/* Best-effort: quit Word on any exit path (process.exit / normal exit).
 * Not called on SIGKILL where zombie is unavoidable. */
process.on("exit", () => {
    if (word) {
        try {
            ;
            word.Quit();
        }
        catch { /* ignore */ }
        word = null;
    }
});
//# sourceMappingURL=chart-data-worker.js.map