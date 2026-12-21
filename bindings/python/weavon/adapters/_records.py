from __future__ import annotations

import os
import stat
from dataclasses import dataclass
from typing import Any, Dict, List, Optional, Tuple, Union

import weavon

Source = Union[str, "os.PathLike[str]", bytes, bytearray, memoryview]

WHOLE_DOCUMENT_TOKENS = 2**32 - 1

MODES = ("chunks", "document")

MAX_INPUT_BYTES = 64 * 1024 * 1024


@dataclass(frozen=True)
class Record:
    id: str
    text: str
    metadata: Dict[str, Any]


def _open_without_waiting(path: str, flags: int) -> int:
    return os.open(path, flags | getattr(os, "O_NONBLOCK", 0))


def _read_file(path: str) -> bytes:
    with open(path, "rb", opener=_open_without_waiting) as file:
        info = os.fstat(file.fileno())
        if not stat.S_ISREG(info.st_mode):
            raise weavon.WeavonInvalidArgError(f"{path} is not a regular file.", 1)
        if info.st_size > MAX_INPUT_BYTES:
            raise weavon.WeavonInvalidArgError(f"{path} is larger than the limit of {MAX_INPUT_BYTES} bytes.", 1)
        return file.read()


def read(source: Source, source_name: Optional[str] = None) -> Tuple[bytes, str]:
    if isinstance(source, (bytes, bytearray, memoryview)):
        return bytes(source), source_name or "-"
    path = os.fspath(source)
    return _read_file(path), source_name or path


class AddressedDocument:
    def __init__(
        self,
        data: bytes,
        source: str,
        *,
        from_format: Optional[str] = None,
        main_content: bool = False,
        clean: bool = False,
        cancel_token: Any = None,
    ) -> None:
        self.data = data
        self.source = source
        self.options: Dict[str, Any] = {"main_content": main_content, "clean": clean, "cancel_token": cancel_token}
        self.inspected = weavon.inspect(data, from_format, source_name=source, **self.options)
        self.format: str = from_format or self.inspected["format"]
        enveloped = self.extract(envelope=True)["text"]
        self.envelope = {"open": enveloped[: enveloped.index("\n")], "close": enveloped[enveloped.rindex("\n") + 1 :]}

    def extract(self, *, envelope: bool) -> Dict[str, Any]:
        return weavon.extract(
            self.data,
            self.format,
            tokens=WHOLE_DOCUMENT_TOKENS,
            envelope=envelope,
            source_name=self.source,
            **self.options,
        )

    def addresses(self, start: int = 0, end: Optional[int] = None) -> List[str]:
        return [part["address"] for part in self.inspected["parts"][start:end] if "address" in part]

    def metadata(self) -> Dict[str, Any]:
        return {
            "source": self.source,
            "format": self.inspected["format"],
            "address": self.source,
            "addresses": self.addresses(),
            "revision": self.inspected["revision"],
            "outline": self.inspected["outline"],
            "untrusted_envelope": self.envelope,
        }

    def record(self) -> Record:
        extracted = self.extract(envelope=False)
        return Record(self.source, extracted["text"], {**self.metadata(), "token_estimate": extracted["tokens"]})

    def chunk_records(self, *, max_tokens: int = 512, overlap_tokens: int = 64) -> List[Record]:
        chunks = weavon.chunk(
            self.data, self.format, max_tokens=max_tokens, overlap_tokens=overlap_tokens, **self.options
        )
        records = []
        for chunk in chunks:
            addresses = self.addresses(chunk["block_start"], chunk["block_end"])
            metadata: Dict[str, Any] = {"source": self.source, "format": self.inspected["format"]}
            if addresses:
                metadata["address"] = addresses[0]
            metadata.update(
                addresses=addresses,
                revision=self.inspected["revision"],
                heading_path=chunk["heading_path"],
                chunk_index=chunk["index"],
                block_start=chunk["block_start"],
                block_end=chunk["block_end"],
                token_estimate=chunk["token_estimate"],
                document_metadata=chunk["metadata"],
                untrusted_envelope=self.envelope,
            )
            records.append(Record(f"{self.source}:{chunk['index']}", chunk["markdown"], metadata))
        return records


def records(
    source: Source,
    *,
    source_name: Optional[str] = None,
    from_format: Optional[str] = None,
    mode: str = "chunks",
    max_tokens: int = 512,
    overlap_tokens: int = 64,
    main_content: bool = False,
    clean: bool = False,
    cancel_token: Any = None,
) -> List[Record]:
    if mode not in MODES:
        raise weavon.WeavonInvalidArgError(f'mode must be "chunks" or "document", not {mode!r}.', 1)
    data, name = read(source, source_name)
    document = AddressedDocument(
        data, name, from_format=from_format, main_content=main_content, clean=clean, cancel_token=cancel_token
    )
    if mode == "document":
        return [document.record()]
    return document.chunk_records(max_tokens=max_tokens, overlap_tokens=overlap_tokens)
