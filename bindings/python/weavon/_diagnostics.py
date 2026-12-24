"""The C types of the diagnostics and the progress events in ``weavon.h``."""

from __future__ import annotations

import ctypes
from typing import Any, Dict, Optional


class _Span(ctypes.Structure):
    _fields_ = [
        ("file", ctypes.c_char_p),
        ("label", ctypes.c_char_p),
        ("start_byte", ctypes.c_uint32),
        ("end_byte", ctypes.c_uint32),
        ("start_line", ctypes.c_uint32),
        ("start_column", ctypes.c_uint32),
        ("end_line", ctypes.c_uint32),
        ("end_column", ctypes.c_uint32),
    ]


class _Diagnostic(ctypes.Structure):
    _fields_ = [
        ("struct_size", ctypes.c_size_t),
        ("severity", ctypes.c_int32),
        ("code", ctypes.c_char_p),
        ("message", ctypes.c_char_p),
        ("span", ctypes.POINTER(_Span)),
        ("secondary", ctypes.POINTER(_Span)),
        ("secondary_len", ctypes.c_size_t),
        ("help", ctypes.c_char_p),
        ("suggestion", ctypes.c_char_p),
    ]


class _ProgressEvent(ctypes.Structure):
    _fields_ = [
        ("struct_size", ctypes.c_size_t),
        ("sequence", ctypes.c_uint64),
        ("stage", ctypes.c_char_p),
        ("message", ctypes.c_char_p),
    ]


_ProgressCallback = ctypes.CFUNCTYPE(None, ctypes.POINTER(_ProgressEvent), ctypes.c_void_p)

_SEVERITIES = {1: "error", 2: "warning", 3: "info", 4: "hint"}


def _text(value: Optional[bytes]) -> Optional[str]:
    return None if value is None else value.decode("utf-8")


def _location(span: _Span) -> Optional[Dict[str, Any]]:
    if span.file is None:
        return None
    return {
        "file": _text(span.file),
        "start_line": span.start_line,
        "start_col": span.start_column,
        "end_line": span.end_line,
        "end_col": span.end_column,
    }


def _diagnostic(item: _Diagnostic) -> Dict[str, Any]:
    return {
        "code": _text(item.code),
        "severity": _SEVERITIES[item.severity],
        "message": _text(item.message),
        "location": _location(item.span[0]) if item.span else None,
        "secondary": [
            {"location": _location(span), "label": _text(span.label)}
            for span in item.secondary[:item.secondary_len]
        ],
        "help": _text(item.help),
        "suggestion": _text(item.suggestion),
    }
