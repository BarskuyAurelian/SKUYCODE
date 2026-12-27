"""FastMCP entry point for the controlled Office COM bridge."""

from __future__ import annotations

from fastmcp import FastMCP

from . import excel, powerpoint, word

mcp = FastMCP(
    "office-com",
    instructions=(
        "Controlled Microsoft Office COM bridge. Use WordMCP for normal Word content "
        "editing; use office-com for Excel, PowerPoint, and advanced Word fields, "
        "captions, equations, heading numbering, and section page numbering. "
        "All COM calls are serialized. Do not drive the same Word document through "
        "WordMCP and office-com at the same time."
    ),
)

excel.register(mcp)
powerpoint.register(mcp)
word.register(mcp)


@mcp.tool()
def office_com_health() -> dict:
    """Return bridge version and the allowed filesystem roots."""
    from . import __version__
    from .com import allowed_roots

    return {
        "server": "office-com",
        "version": __version__,
        "allowed_roots": [str(p) for p in allowed_roots()],
        "com_queue": "single STA worker thread",
    }


def main() -> None:
    mcp.run(transport="stdio", show_banner=False)


if __name__ == "__main__":
    main()
