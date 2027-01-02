from __future__ import annotations

from typing import Any, Dict, List, Optional, TypedDict, Union


class DiagnosticLocation(TypedDict):
    file: str
    start_line: int
    start_col: int
    end_line: int
    end_col: int


class DiagnosticSecondary(TypedDict):
    location: Optional[DiagnosticLocation]
    label: Optional[str]


class _DiagnosticRequired(TypedDict):
    code: Optional[str]
    severity: str
    message: Optional[str]
    location: Optional[DiagnosticLocation]
    secondary: List[DiagnosticSecondary]
    help: Optional[str]
    suggestion: Optional[str]


class Diagnostic(_DiagnosticRequired, total=False):
    schema_version: int
    address: Optional[str]
    fix: Optional[Union[str, Dict[str, Any]]]


class LintFinding(Diagnostic):
    pass


class LogEntry(TypedDict, total=False):
    type: str
    verbosity: str
    pretty: str
    message: str
    contents: Any
    path: str
    source: str
    line: int
    column: int


class ConvertDiagnosticsResult(TypedDict):
    output: Union[str, bytes]
    diagnostics: List[Diagnostic]


class ConvertLogResult(TypedDict):
    output: Union[str, bytes]
    log: List[LogEntry]
    diagnostics: List[Diagnostic]


class FormatsResult(TypedDict):
    input: List[str]
    output: List[str]


class Chunk(TypedDict):
    index: int
    heading_path: List[str]
    markdown: str
    token_estimate: int
    char_count: int
    block_start: int
    block_end: int
    metadata: Dict[str, str]


class Revision(TypedDict):
    source: str
    source_sha256: str
    analysis_id: str


class _OutlineEntryRequired(TypedDict):
    level: int
    id: str
    text: str


class OutlineEntry(_OutlineEntryRequired, total=False):
    address: str
    section: str


class _InspectPartRequired(TypedDict):
    kind: str


class InspectPart(_InspectPartRequired, total=False):
    address: str
    location: Dict[str, int]


class InspectResult(TypedDict):
    format: str
    blocks: int
    metadata: List[str]
    outline: List[OutlineEntry]
    revision: Revision
    parts: List[InspectPart]


class ExtractWarning(TypedDict):
    code: str
    message: str


class _ExtractResultRequired(TypedDict):
    text: str
    revision: Revision
    tokens: int
    truncated: bool


class ExtractResult(_ExtractResultRequired, total=False):
    address: str
    warnings: List[ExtractWarning]


class _CheckFindingRequired(TypedDict):
    code: str
    severity: str
    message: str


class CheckFinding(_CheckFindingRequired, total=False):
    address: str
    location: Dict[str, int]
    fix: Dict[str, Any]


class CheckResult(TypedDict):
    findings: List[CheckFinding]
    revision: Revision


class _EditChangeRequired(TypedDict):
    change: str
    address: str


class EditChange(_EditChangeRequired, total=False):
    before: str
    after: str


class EditReceipt(TypedDict):
    schema: str
    schema_version: str
    base: Dict[str, Any]
    result: Dict[str, Any]
    changes: List[EditChange]
    moves: List[Dict[str, str]]


class EditResult(TypedDict):
    output: Union[str, bytes]
    receipt: EditReceipt
