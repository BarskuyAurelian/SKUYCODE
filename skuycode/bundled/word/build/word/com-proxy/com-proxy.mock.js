import { vi } from "vitest";
function mockRangeProxy(raw) {
    return {
        raw: (raw ?? {}),
        getText: vi.fn(() => raw?.Text ?? ""),
        setText: vi.fn(),
        getStart: vi.fn(() => raw?.Start ?? 0),
        getEnd: vi.fn(() => raw?.End ?? 0),
        setStart: vi.fn(),
        setEnd: vi.fn(),
        setRange: vi.fn(),
        getBold: vi.fn(() => undefined),
        setBold: vi.fn(),
        getItalic: vi.fn(() => undefined),
        setItalic: vi.fn(),
        select: vi.fn(),
        duplicate: vi.fn(),
        getFind: vi.fn(() => ({})),
        getFont: vi.fn(() => ({})),
        getParagraphFormat: vi.fn(() => ({})),
        getShading: vi.fn(() => ({})),
        getListFormat: vi.fn(() => ({})),
        getHyperlinks: vi.fn(() => ({})),
        insertFile: vi.fn(),
        convertToTable: vi.fn(() => ({})),
        addField: vi.fn(),
    };
}
function mockHeaderFooterProxy() {
    return {
        select: vi.fn(),
        clearContent: vi.fn(),
        typeText: vi.fn(),
        setAlignment: vi.fn(),
        setContent: vi.fn(),
        getEnd: vi.fn(() => 0),
        getText: vi.fn(() => ""),
        getRange: vi.fn(() => mockRangeProxy()),
        getFields: vi.fn(() => ({ count: 0, item: vi.fn() })),
        getPageNumbersCount: vi.fn(() => 0),
        setPageNumbersAlignment: vi.fn(),
        raw: {},
    };
}
function mockSectionProxy(raw) {
    return {
        getHeader: vi.fn(() => mockHeaderFooterProxy()),
        getFooter: vi.fn(() => mockHeaderFooterProxy()),
        getPageSetup: vi.fn(() => raw.PageSetup ?? {}),
        raw,
    };
}
function mockCollection(raw, key) {
    const coll = raw?.[key];
    return {
        count: coll?.Count ?? 0,
        item: vi.fn((i) => {
            const rawColl = raw?.[key];
            return rawColl?.Item?.(i) ?? {};
        }),
    };
}
export class MockDocumentProxy {
    _raw;
    constructor(raw) {
        this._raw = raw ?? {};
    }
    get raw() { return this._raw; }
    getName = vi.fn(() => this._raw.Name ?? "mock.docx");
    getFullName = vi.fn(() => this._raw.FullName ?? "C:\\mock.docx");
    getPath = vi.fn(() => this._raw.Path ?? "C:\\");
    getSaved = vi.fn(() => this._raw.Saved ?? true);
    getContent = vi.fn(() => new MockRangeProxy(this._raw.Content));
    getParagraphs = vi.fn(() => mockCollection(this._raw, "Paragraphs"));
    getSections = vi.fn(() => {
        const base = mockCollection(this._raw, "Sections");
        return {
            ...base,
            item: vi.fn((i) => {
                const rawColl = this._raw.Sections;
                const raw = rawColl?.Item?.(i) ?? {};
                return mockSectionProxy(raw);
            }),
        };
    });
    getTables = vi.fn(() => ({ ...mockCollection(this._raw, "Tables"), add: vi.fn() }));
    getBookmarks = vi.fn(() => ({ ...mockCollection(this._raw, "Bookmarks"), add: vi.fn() }));
    getStyles = vi.fn(function () {
        const raw = this._raw;
        return {
            ...mockCollection(raw, "Styles"),
            itemByName: vi.fn((name) => {
                const coll = raw.Styles;
                return coll?.Item?.(name) ?? {};
            }),
        };
    });
    getInlineShapes = vi.fn(() => ({ ...mockCollection(this._raw, "InlineShapes"), addPicture: vi.fn(), addChart2: vi.fn(() => ({ Width: 0, Height: 0, Chart: { HasTitle: false, ChartTitle: { Text: "" }, ChartData: { Workbook: { Application: { Quit: vi.fn() } } } } })), addHorizontalLineStandard: vi.fn(), addTextbox: vi.fn(() => ({ Width: 0, Height: 0 })) }));
    getComments = vi.fn(() => ({ ...mockCollection(this._raw, "Comments"), add: vi.fn() }));
    getFootnotes = vi.fn(() => ({ ...mockCollection(this._raw, "Footnotes"), add: vi.fn() }));
    getRevisions = vi.fn(() => ({ ...mockCollection(this._raw, "Revisions"), acceptAll: vi.fn(), rejectAll: vi.fn() }));
    getHyperlinks = vi.fn(() => ({ ...mockCollection(this._raw, "Hyperlinks"), add: vi.fn() }));
    getBuiltInDocumentProperties = vi.fn(() => {
        const base = mockCollection(this._raw, "BuiltInDocumentProperties");
        return { ...base, itemByName: vi.fn(() => ({ Value: undefined })) };
    });
    getPageSetup = vi.fn(() => this._raw.PageSetup ?? {});
    getTrackRevisions = vi.fn(() => this._raw.TrackRevisions ?? false);
    setTrackRevisions = vi.fn();
    getRange = vi.fn((start, end) => {
        const raw = this._raw.Range?.(start, end);
        return new MockRangeProxy(raw ?? {});
    });
    select = vi.fn();
    save = vi.fn();
    saveAs = vi.fn();
    close = vi.fn();
    exportAsFixedFormat = vi.fn();
    computeStatistics = vi.fn(() => 0);
    getTablesOfContents = vi.fn(() => ({}));
    getShapes = vi.fn(() => ({ AddTextbox: vi.fn(() => ({ Width: 0, Height: 0, TextFrame: { TextRange: { Text: "" } }, Chart: { HasTitle: false, ChartData: { Workbook: { Application: { Quit: vi.fn() } } } } })) }));
    getLists = vi.fn(() => ({}));
    undo = vi.fn();
    redo = vi.fn();
}
export class MockSelectionProxy {
    _raw;
    constructor(raw) {
        this._raw = raw ?? {};
    }
    get raw() { return this._raw; }
    getStart = vi.fn(() => this._raw.Start ?? 0);
    getEnd = vi.fn(() => this._raw.End ?? 0);
    getStoryType = vi.fn(() => this._raw.StoryType ?? 1);
    getStyle = vi.fn(() => this._raw.Style ?? "");
    setStyle = vi.fn();
    getType = vi.fn(() => this._raw.Type ?? 1);
    typeText = vi.fn();
    typeParagraph = vi.fn();
    typeBackspace = vi.fn();
    collapse = vi.fn();
    endKey = vi.fn();
    moveStart = vi.fn();
    homeKey = vi.fn();
    wholeStory = vi.fn();
    delete = vi.fn();
    copy = vi.fn();
    cut = vi.fn();
    paste = vi.fn();
    select = vi.fn();
    expand = vi.fn();
    goTo = vi.fn(() => ({}));
    insertBreak = vi.fn();
    getRange = vi.fn(() => new MockRangeProxy(this._raw.Range));
    getInformation = vi.fn(() => false);
    addHorizontalLine = vi.fn();
    getFind = vi.fn(() => {
        const raw = this._raw.Find;
        return raw ?? { ClearFormatting: vi.fn(), Replacement: { ClearFormatting: vi.fn(), Text: "" }, Execute: vi.fn() };
    });
    getFont = vi.fn(() => ({}));
    getParagraphFormat = vi.fn(() => ({}));
    getInlineShapes = vi.fn(() => ({}));
    getTables = vi.fn(() => ({}));
    getShapeRange = vi.fn(() => ({}));
}
export class MockRangeProxy {
    _raw;
    constructor(raw) {
        this._raw = raw ?? {};
    }
    get raw() { return this._raw; }
    getText = vi.fn(() => this._raw.Text ?? "");
    setText = vi.fn();
    getStart = vi.fn(() => this._raw.Start ?? 0);
    getEnd = vi.fn(() => this._raw.End ?? 0);
    setStart = vi.fn();
    setEnd = vi.fn();
    setRange = vi.fn();
    getBold = vi.fn(() => this._raw.Bold);
    setBold = vi.fn();
    getItalic = vi.fn(() => this._raw.Italic);
    setItalic = vi.fn();
    select = vi.fn();
    duplicate = vi.fn(() => {
        const rawDup = this._raw.Duplicate;
        return new MockRangeProxy(rawDup ?? { ...this._raw });
    });
    getFind = vi.fn(() => this._raw.Find ?? {});
    getFont = vi.fn(() => this._raw.Font ?? {});
    getParagraphFormat = vi.fn(() => this._raw.ParagraphFormat ?? {});
    getShading = vi.fn(() => this._raw.Shading ?? {});
    getListFormat = vi.fn(() => this._raw.ListFormat ?? {});
    getHyperlinks = vi.fn(() => this._raw.Hyperlinks ?? {});
    insertFile = vi.fn();
    convertToTable = vi.fn(() => ({}));
    addField = vi.fn();
}
export function createMockDocProxy(raw) {
    return new MockDocumentProxy(raw);
}
export function createMockSelProxy(raw) {
    return new MockSelectionProxy(raw);
}
export function createMockRangeProxy(raw) {
    return new MockRangeProxy(raw);
}
//# sourceMappingURL=com-proxy.mock.js.map