"""The callbacks and the stop conditions of one call to the native extension."""

from __future__ import annotations

import json
from contextlib import contextmanager
from typing import Any, Callable, Dict, Iterator, Optional, Tuple

from ._errors import WeavonConvertError, WeavonError
from .ast import Document

# `Callback` in crates/weavon-wasm/src/session.rs has the same numbers.
_READ_FILE = 1
_FETCH = 2
_FILTER = 3
_PROGRESS = 4

_DATA = 0
_FAILED = 1
_NOT_FOUND = 2

Reply = Tuple[int, Optional[bytes], Optional[str]]


def _limited_bytes(name: str, value: Any, limit: int) -> bytes:
    if not isinstance(value, (str, bytes, bytearray, memoryview)):
        raise TypeError(f"{name} must return bytes or str, not {type(value).__name__}.")
    size = value.nbytes if isinstance(value, memoryview) else len(value)
    if size <= limit:
        data = value.encode("utf-8") if isinstance(value, str) else bytes(value)
        if len(data) <= limit:
            return data
    raise ValueError(f"the result of {name} is larger than {limit} bytes.")


class HostCalls:
    """The native extension reads ``hooks``, ``cancel_token`` and ``timeout_ms``, and it calls ``ask``."""

    def __init__(
        self,
        *,
        read_file: Optional[Callable[[str], Any]] = None,
        fetch: Optional[Callable[[str], Any]] = None,
        progress: Optional[Callable[[Dict[str, Any]], None]] = None,
        cancel_token: Any = None,
        timeout_ms: int = 0,
    ) -> None:
        self.filters: Dict[int, Callable[[Document], Optional[Document]]] = {}
        self.cancel_token = cancel_token
        self.timeout_ms = timeout_ms
        self._callbacks: Dict[int, Callable[[Any], Any]] = {}
        self._error: Optional[BaseException] = None
        self._progress_failed = False
        for number, name, callback in (
            (_READ_FILE, "read_file", read_file), (_FETCH, "fetch", fetch), (_PROGRESS, "progress", progress)
        ):
            if callback is None:
                continue
            if not callable(callback):
                raise TypeError(f"{name} must be callable.")
            self._callbacks[number] = callback

    @property
    def hooks(self) -> int:
        """The callbacks that this call has, as a bit for each number."""
        numbers = [*self._callbacks, *([_FILTER] if self.filters else [])]
        return sum(1 << number for number in numbers)

    def ask(self, callback: int, argument: int, payload: str) -> Reply:
        """Runs a callback. The argument is the largest size or the index of the filter."""
        try:
            if callback == _FILTER:
                return _DATA, self._filter(argument, payload), None
            if callback != _PROGRESS:
                name = "read_file" if callback == _READ_FILE else "fetch"
                return self._reply(name, self._callbacks[callback](payload), argument)
            if not self._progress_failed:
                event = {"file_index": None, "file_total": None, "message": None, **json.loads(payload)}
                self._callbacks[callback](event)
            return _DATA, None, None
        except BaseException as error:
            if callback == _READ_FILE and isinstance(error, FileNotFoundError):
                return _NOT_FOUND, None, None
            self._error = self._error or error
            if callback != _PROGRESS:
                return _FAILED, None, str(error)
            self._progress_failed = True
            # The engine cancels the token after a failure, and the caller can use its token again.
            return (_FAILED if self.cancel_token is None else _DATA), None, str(error)

    def _reply(self, name: str, value: Any, limit: int) -> Reply:
        content_type = None
        if name == "fetch" and isinstance(value, dict):
            value, content_type = value["body"], value.get("content_type")
        elif name == "fetch" and isinstance(value, tuple):
            value, content_type = value
        if value is None:
            return _NOT_FOUND, None, "the callback gave no data"
        return _DATA, _limited_bytes(name, value, limit), content_type

    def _filter(self, index: int, payload: str) -> bytes:
        document = Document.from_json(payload)
        changed = self.filters[index](document)
        if changed is None:
            changed = document
        if not isinstance(changed, Document):
            raise TypeError(f"a filter must return a Document or None, not {type(changed).__name__}.")
        return changed.to_json().encode("utf-8")

    @contextmanager
    def errors(self) -> Iterator[None]:
        """Gives the error of a callback as the cause of the error of the call."""
        failure: Optional[WeavonError] = None
        try:
            yield
        except WeavonError as error:
            failure = error
        if self._error is not None and not isinstance(self._error, Exception):
            raise self._error
        if self._progress_failed:
            raise WeavonConvertError(f"progress callback failed: {self._error}", 2) from self._error
        if failure is not None:
            raise failure from self._error
