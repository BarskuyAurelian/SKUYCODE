"""Serialized COM execution, Office application sessions, and path sandboxing.

Every COM call in this server is funnelled through one worker thread. That
thread calls CoInitialize once, so Office automation is always STA and always
sequential inside this process. This is the "one COM queue" required to avoid
re-entrancy problems with Word, Excel, and PowerPoint.
"""

from __future__ import annotations

import os
import queue
import threading
from concurrent.futures import Future
from pathlib import Path
from typing import Any, Callable, TypeVar

import pythoncom
import win32com.client
from fastmcp.exceptions import ToolError

T = TypeVar("T")

# ---------------------------------------------------------------------------
# COM worker
# ---------------------------------------------------------------------------


class ComExecutor:
    """Runs every COM operation on one dedicated, initialized STA thread."""

    def __init__(self) -> None:
        self._queue: queue.Queue[Any] = queue.Queue()
        self._thread = threading.Thread(
            target=self._run, name="office-com-worker", daemon=True
        )
        self._thread.start()

    def _run(self) -> None:
        pythoncom.CoInitialize()
        try:
            while True:
                item = self._queue.get()
                if item is None:
                    break
                fn, args, kwargs, future = item
                if not future.set_running_or_notify_cancel():
                    continue
                try:
                    future.set_result(fn(*args, **kwargs))
                except BaseException as exc:  # noqa: BLE001 - forwarded to caller
                    future.set_exception(exc)
        finally:
            pythoncom.CoUninitialize()

    def run(
        self, fn: Callable[..., T], *args: Any, timeout: float = 300.0, **kwargs: Any
    ) -> T:
        future: Future[T] = Future()
        self._queue.put((fn, args, kwargs, future))
        try:
            return future.result(timeout=timeout)
        except TimeoutError as exc:
            raise ToolError(
                f"COM operation exceeded {timeout:g}s. The Office application may be "
                "showing a modal dialog or is busy. Check the application window, "
                "then retry. The COM queue remains blocked until it returns."
            ) from exc


COM = ComExecutor()

# ---------------------------------------------------------------------------
# Path sandbox
# ---------------------------------------------------------------------------

_DEFAULT_ROOTS = [
    Path.home() / "office-automation",
    Path.home() / "Documents",
    Path.home() / "Desktop",
    Path.home() / "Downloads",
]


def allowed_roots() -> list[Path]:
    raw = os.environ.get("OFFICE_COM_ALLOWED_ROOTS", "")
    candidates = [part.strip() for part in raw.split(";") if part.strip()]
    roots = [Path(p).expanduser() for p in candidates] or _DEFAULT_ROOTS
    return [p.resolve() for p in roots]


def safe_path(
    path: str | os.PathLike[str],
    *,
    must_exist: bool = False,
    create_parent: bool = False,
) -> str:
    """Resolve a path and reject anything outside the configured sandbox."""
    if path is None or str(path).strip() == "":
        raise ToolError("A file path is required.")

    expanded = os.path.expandvars(str(path).strip())
    candidate = Path(expanded).expanduser()
    if not candidate.is_absolute():
        candidate = Path.cwd() / candidate
    candidate = candidate.resolve()

    if str(candidate).startswith("\\\\"):
        raise ToolError("UNC/network paths are not allowed by this server.")

    roots = allowed_roots()
    if not any(candidate == root or candidate.is_relative_to(root) for root in roots):
        pretty = "; ".join(str(r) for r in roots)
        raise ToolError(
            f"Path is outside the allowed roots: {candidate}. Allowed roots: {pretty}. "
            "Set OFFICE_COM_ALLOWED_ROOTS to extend the sandbox."
        )

    if must_exist and not candidate.exists():
        raise ToolError(f"File does not exist: {candidate}")
    if create_parent:
        candidate.parent.mkdir(parents=True, exist_ok=True)
    return str(candidate)


# ---------------------------------------------------------------------------
# Small helpers
# ---------------------------------------------------------------------------


def office_color(value: str | int | None) -> int | None:
    """Convert '#RRGGBB' / 'RRGGBB' to the BGR integer Office COM expects."""
    if value is None:
        return None
    if isinstance(value, int):
        return value
    text = str(value).strip().lstrip("#")
    if len(text) != 6:
        raise ToolError(f"Invalid colour '{value}'. Use '#RRGGBB'.")
    try:
        r, g, b = (int(text[i : i + 2], 16) for i in (0, 2, 4))
    except ValueError as exc:
        raise ToolError(f"Invalid colour '{value}'. Use '#RRGGBB'.") from exc
    return r | (g << 8) | (b << 16)


def to_plain(value: Any) -> Any:
    """Convert COM tuples/arrays into JSON-friendly Python lists."""
    if value is None or isinstance(value, (str, int, float, bool)):
        return value
    if isinstance(value, (list, tuple)):
        return [to_plain(item) for item in value]
    try:
        return [to_plain(item) for item in value]
    except TypeError:
        return str(value)


def require_text(value: str, name: str, *, max_len: int = 2_000_000) -> str:
    if value is None:
        raise ToolError(f"{name} is required.")
    text = str(value)
    if len(text) > max_len:
        raise ToolError(f"{name} exceeds the {max_len:,} character limit.")
    return text


# ---------------------------------------------------------------------------
# Application sessions
# ---------------------------------------------------------------------------

_excel: Any = None
_excel_book: Any = None
_ppt: Any = None
_ppt_pres: Any = None
_word: Any = None
_word_doc: Any = None


def _alive(obj: Any) -> bool:
    if obj is None:
        return False
    try:
        _ = obj.Name
        return True
    except Exception:  # noqa: BLE001 - COM liveness probe
        return False


def _dispatch(prog_id: str, *, new_instance: bool) -> Any:
    if new_instance:
        return win32com.client.DispatchEx(prog_id)
    try:
        return win32com.client.GetActiveObject(prog_id)
    except Exception:  # noqa: BLE001 - no running instance
        return win32com.client.DispatchEx(prog_id)


def excel_app(*, create: bool = True, visible: bool = False) -> Any:
    global _excel
    if _alive(_excel):
        if visible:
            _excel.Visible = True
        return _excel

    if not create:
        try:
            _excel = win32com.client.GetActiveObject("Excel.Application")
        except Exception as exc:  # noqa: BLE001
            raise ToolError("Microsoft Excel is not running.") from exc
    else:
        _excel = win32com.client.DispatchEx("Excel.Application")
        _excel.Visible = bool(visible)
        _excel.DisplayAlerts = False
        # msoAutomationSecurityForceDisable = 3: never run macros.
        try:
            _excel.AutomationSecurity = 3
        except Exception:  # noqa: BLE001
            pass
        try:
            _excel.ScreenUpdating = False
        except Exception:  # noqa: BLE001
            pass
    return _excel


def excel_book() -> Any:
    if not _alive(_excel_book):
        raise ToolError("No workbook is open. Call excel_open or excel_create first.")
    return _excel_book


def set_excel_book(book: Any) -> None:
    global _excel_book
    _excel_book = book


def ppt_app(*, create: bool = True, visible: bool = True) -> Any:
    global _ppt
    if _alive(_ppt):
        if visible:
            _ppt.Visible = True
        return _ppt

    if not create:
        try:
            _ppt = win32com.client.GetActiveObject("PowerPoint.Application")
        except Exception as exc:  # noqa: BLE001
            raise ToolError("Microsoft PowerPoint is not running.") from exc
    else:
        _ppt = win32com.client.DispatchEx("PowerPoint.Application")
        # PowerPoint refuses Visible = False on most builds; it must stay on screen.
        _ppt.Visible = True
        try:
            _ppt.DisplayAlerts = 1  # ppAlertsNone
        except Exception:  # noqa: BLE001
            pass
        try:
            _ppt.AutomationSecurity = 3
        except Exception:  # noqa: BLE001
            pass
    return _ppt


def ppt_pres() -> Any:
    if not _alive(_ppt_pres):
        raise ToolError(
            "No presentation is open. Call ppt_open or ppt_create first."
        )
    return _ppt_pres


def set_ppt_pres(pres: Any) -> None:
    global _ppt_pres
    _ppt_pres = pres


def word_app(*, create: bool = True) -> Any:
    global _word
    if _alive(_word):
        return _word

    if not create:
        try:
            _word = win32com.client.GetActiveObject("Word.Application")
        except Exception as exc:  # noqa: BLE001
            raise ToolError("Microsoft Word is not running.") from exc
    else:
        try:
            _word = win32com.client.GetActiveObject("Word.Application")
        except Exception:  # noqa: BLE001
            _word = win32com.client.DispatchEx("Word.Application")
        _word.DisplayAlerts = 0
        try:
            _word.AutomationSecurity = 3  # msoAutomationSecurityForceDisable
        except Exception:  # noqa: BLE001
            pass
    return _word


def word_doc() -> Any:
    if not _alive(_word_doc):
        raise ToolError(
            "No Word document is attached. Call word_attach (with or without a path) first."
        )
    return _word_doc


def set_word_doc(doc: Any) -> None:
    global _word_doc
    _word_doc = doc


def reset_sessions() -> None:
    global _excel, _excel_book, _ppt, _ppt_pres, _word, _word_doc
    _excel = _excel_book = _ppt = _ppt_pres = _word = _word_doc = None
