# office-com

Controlled Windows COM bridge for Microsoft Excel, PowerPoint, and advanced Word
features. It exists because OfficeMCP's `RunPython` is an unrestricted `exec`
and must not be exposed to an AI agent, while the Office skills still need
first-class Excel and PowerPoint automation.

## Design

- **No free-form code execution.** Every operation is a typed, named tool.
- **One COM queue.** All calls run on a single STA worker thread, so Word,
  Excel, and PowerPoint operations never overlap inside this process.
- **Filesystem sandbox.** Paths are resolved and must be inside
  `OFFICE_COM_ALLOWED_ROOTS` (semicolon-separated). UNC paths are rejected.
- **Macros disabled.** Excel and Word automation security is forced to
  `msoAutomationSecurityForceDisable` before documents are opened.
- **WordMCP stays the primary Word content editor.** `office-com` only fills
  gaps: native captions, REF fields, OMML equations, heading numbering,
  section page numbering, TOC/TOF, style inspection, table header repeat,
  image wrap, and layout reporting.

## Run

```powershell
uv sync --frozen --python 3.12
uv run office-com
```

SKUYCODE runs this automatically on first launch into the engine's
`runtime\office` folder. OpenCode launches it over local stdio. The executable
is `.venv\Scripts\office-com.exe` after `uv sync`.

## Environment

| Variable | Meaning |
|---|---|
| `OFFICE_COM_ALLOWED_ROOTS` | Semicolon-separated directories the bridge may touch. |
| `MML2OMML_XSL` | Optional path to `MML2OMML.XSL` (defaults to the Office install). |

## Tool groups

- `excel_*` — workbooks, sheets, data, formulas, formatting, tables, charts,
  conditional formatting, validation, sort, pivot, print setup, PDF, statistics.
- `ppt_*` — presentations, slides, text, shapes, images, tables, native charts,
  notes, background, template, transitions, simple entrance animation, export.
- `word_*` — attach, styles, captions, bookmarks/REF, TOC/TOF, LaTeX→OMML
  equations, multilevel heading numbering, section page numbering, headers and
  footers, field update/listing, table header repeat, image wrap, layout report.
