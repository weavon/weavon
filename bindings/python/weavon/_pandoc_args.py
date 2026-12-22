"""The Pandoc command-line options that ``weavon.compat`` accepts."""

from __future__ import annotations

import re
from pathlib import Path
from typing import Any, Callable, Dict, Iterable, List, Optional, Sequence, Tuple, Union

from ._errors import CompatError

MAX_FILE_BYTES = 64 * 1024 * 1024

_SHORT = {
    "-s": "--standalone",
    "-N": "--number-sections",
    "-C": "--citeproc",
    "-p": "--preserve-tabs",
    "-i": "--incremental",
    "-M": "--metadata",
    "-V": "--variable",
    "-T": "--title-prefix",
    "-L": "--lua-filter",
    "-F": "--filter",
    "-c": "--css",
    "-H": "--include-in-header",
    "-B": "--include-before-body",
    "-A": "--include-after-body",
}
_ALIASES = {
    "--table-of-contents": "--toc",
    "--lof": "--list-of-figures",
    "--lot": "--list-of-tables",
    "--syntax-highlighting": "--highlight-style",
}

# The options with no value, and the conversion option that each one sets.
_FLAGS: Dict[str, Tuple[str, Any]] = {
    "--standalone": ("standalone", True),
    "--toc": ("toc", True),
    "--number-sections": ("number_sections", True),
    "--list-of-figures": ("list_of_figures", True),
    "--list-of-tables": ("list_of_tables", True),
    "--ascii": ("ascii", True),
    "--preserve-tabs": ("preserve_tabs", True),
    "--strip-comments": ("strip_comments", True),
    "--listings": ("listings", True),
    "--no-highlight": ("highlight_style", "none"),
    "--section-divs": ("section_divs", True),
    "--reference-links": ("reference_links", True),
    "--html-q-tags": ("html_q_tags", True),
    "--incremental": ("incremental", True),
    "--list-tables": ("list_tables", True),
    "--natbib": ("cite_method", "natbib"),
    "--biblatex": ("cite_method", "biblatex"),
    "--mathml": ("math", "mathml"),
    "--gladtex": ("math", "gladtex"),
    "--math-svg": ("math", "svg"),
}
_MATH_WITH_URL = ("--mathjax", "--katex", "--webtex")


def _numbers(value: str) -> List[int]:
    return [int(number) for number in value.split(",")]


# The options with one value, and how to read the value.
_VALUES: Dict[str, Tuple[str, Callable[[str], Any]]] = {
    "--toc-depth": ("toc_depth", int),
    "--number-offset": ("number_offset", _numbers),
    "--shift-heading-level-by": ("shift_heading_level_by", int),
    "--slide-level": ("slide_level", int),
    "--columns": ("columns", int),
    "--tab-stop": ("tab_stop", int),
    "--dpi": ("dpi", int),
    "--wrap": ("wrap", str),
    "--highlight-style": ("highlight_style", str),
    "--default-image-extension": ("default_image_extension", str),
    "--indented-code-classes": ("indented_code_classes", lambda value: re.split(r"[\s,]+", value)),
    "--email-obfuscation": ("email_obfuscation", str),
    "--id-prefix": ("id_prefix", str),
    "--title-prefix": ("title_prefix", str),
    "--top-level-division": ("top_level_division", str),
    "--reference-location": ("reference_location", str),
    "--markdown-headings": ("setext_headers", {"setext": True, "atx": False}.__getitem__),
    "--track-changes": ("track_changes", str),
    "--figure-caption-position": ("figure_caption_position", str),
    "--table-caption-position": ("table_caption_position", str),
}
_VARIABLES = {
    "--include-in-header": "header-includes",
    "--include-before-body": "include-before",
    "--include-after-body": "include-after",
}
# The metadata keys that name a file.
_METADATA_FILES = ("bibliography", "csl", "citation-abbreviations")
_FILES = (
    "--reference-doc", "--template", "--bibliography", "--csl", "--citation-abbreviations", "--lua-filter",
    *_VARIABLES,
)

SUPPORTED_EXTRA_ARGS = (
    *(short for short in _SHORT if short != "-F"),
    *(alias for alias in _ALIASES if _ALIASES[alias] in _FLAGS),
    *_FLAGS,
    *_MATH_WITH_URL,
    "--citeproc",
    "--pdf-engine=embedded",
    *(f"{name}=VALUE" for name in _VALUES),
    "--metadata=KEY[=VALUE]",
    "--variable=KEY[=VALUE]",
    "--css=URL",
    "--resource-path=FOLDERS",
    *(f"{name}=FILE" for name in _FILES),
)


def read_option_file(option: str, name: str) -> bytes:
    path = Path(name)
    try:
        if not path.is_file():
            raise CompatError(f"{option} requires a regular file. Check {name!r}.")
        with path.open("rb") as stream:
            data = stream.read(MAX_FILE_BYTES + 1)
    except (OSError, ValueError) as error:
        raise CompatError(f"Cannot read {option} file {name!r}. {error}") from error
    if len(data) > MAX_FILE_BYTES:
        raise CompatError(f"The {option} file exceeds {MAX_FILE_BYTES} bytes.")
    return data


def _text_file(option: str, name: str) -> str:
    try:
        return read_option_file(option, name).decode("utf-8-sig").replace("\r\n", "\n")
    except UnicodeDecodeError as error:
        raise CompatError(f"The {option} file {name!r} is not valid UTF-8.") from error


def _add(values: Dict[str, Any], key: str, value: Any) -> None:
    """Adds a value as Pandoc does. A second value for a key makes a list."""
    if key not in values:
        values[key] = value
    elif isinstance(values[key], list):
        values[key].append(value)
    else:
        values[key] = [values[key], value]


def _key_value(text: str) -> Tuple[str, Union[str, bool]]:
    key, *value = re.split("[=:]", text, maxsplit=1)
    return key, value[0] if value else True


class PandocArgs:
    """The conversion options and the folders that ``extra_args`` and ``filters`` give."""

    def __init__(self, extra_args: Sequence[str], filters: Union[str, Iterable[Any], None], to: str) -> None:
        if isinstance(extra_args, (str, bytes)) or not all(isinstance(arg, str) for arg in extra_args):
            raise CompatError("extra_args must be a list of strings, for example ['--standalone'].")
        self.options: Dict[str, Any] = {}
        self.folders: List[Path] = []
        self._to = to
        self._args = list(extra_args)
        while self._args:
            self._read_option(self._args.pop(0))
        for step in filters.split() if isinstance(filters, str) else filters or ():
            self._add_filter(step)

    def _value(self, option: str, value: Optional[str]) -> str:
        if value is None:
            value = self._args.pop(0) if self._args else ""
        if not value:
            raise CompatError(f"{option} requires a value.")
        return value

    def _list(self, name: str) -> List[Any]:
        return self.options.setdefault(name, [])

    def _add_file(self, option: str, name: str) -> str:
        self.options.setdefault("files", {})[name] = read_option_file(option, name)
        return name

    def _add_filter(self, step: Any) -> None:
        if callable(step):
            self._list("filters").append(step)
        elif step in ("citeproc", "pandoc-citeproc"):
            self._list("filters").append("citeproc")
        elif isinstance(step, str) and step.endswith(".lua"):
            self._list("filters").append({"lua": _text_file("--lua-filter", step), "name": step})
        else:
            raise CompatError(
                f"weavon.compat does not run the filter program {step!r}. Give a function that changes a "
                "weavon.Document, or a Lua filter."
            )

    def _read_option(self, arg: str) -> None:
        name, equals, text = arg.partition("=")
        value = text if equals else None
        if not arg.startswith("--") and len(arg) > 2 and arg[:2] in _SHORT:
            name, value = arg[:2], arg[2:]
        name = _SHORT.get(name, name)
        name = _ALIASES.get(name, name)
        options = self.options
        if name in _FLAGS:
            field, setting = _FLAGS[name]
            if value not in (None, "true", "false"):
                raise CompatError(f"{name} takes the value true or false, not {value!r}.")
            if value == "false":
                options.pop(field, None)
            else:
                options[field] = setting
        elif name in _MATH_WITH_URL:
            options["math"] = name[2:] if value is None else f"{name[2:]}:{value}"
        elif name == "--citeproc":
            self._add_filter("citeproc")
        elif name in _VALUES:
            field, read = _VALUES[name]
            value = self._value(name, value)
            try:
                options[field] = read(value)
            except (KeyError, ValueError):
                raise CompatError(f"{value!r} is not a valid value of {name}.") from None
        elif name == "--metadata":
            key, given = _key_value(self._value(name, value))
            if key in _METADATA_FILES and isinstance(given, str):
                self._add_file(name, given)
            words = {"true": True, "false": False}
            _add(options.setdefault("metadata", {}), key, words.get(str(given).lower(), given))
        elif name == "--variable":
            key, given = _key_value(self._value(name, value))
            _add(options.setdefault("variables", {}), key, "true" if given is True else given)
        elif name == "--css":
            _add(options.setdefault("variables", {}), "css", self._value(name, value))
        elif name in _VARIABLES:
            text = _text_file(name, self._value(name, value))
            _add(options.setdefault("variables", {}), _VARIABLES[name], text)
        elif name == "--resource-path":
            self.folders += [Path(folder) for folder in re.split("[:;]", self._value(name, value)) if folder]
        elif name == "--reference-doc":
            options["reference_doc"] = read_option_file(name, self._value(name, value))
        elif name == "--template":
            path = Path(self._value(name, value))
            if not path.suffix:
                path = path.with_suffix("." + re.split("[+-]", self._to)[0])
            options["template"] = _text_file(name, str(path))
            options["template_name"] = path.name
            self.folders.append(path.parent)
        elif name == "--bibliography":
            self._list("bibliography").append(self._add_file(name, self._value(name, value)))
        elif name in ("--csl", "--citation-abbreviations"):
            options[name[2:].replace("-", "_")] = self._add_file(name, self._value(name, value))
        elif name in ("--lua-filter", "--filter"):
            self._add_filter(self._value(name, value))
        elif name == "--pdf-engine":
            engine = value if value is not None else (self._args.pop(0) if self._args else "")
            if engine != "embedded":
                raise CompatError(
                    f"weavon.compat writes PDF with the built-in engine, not with {engine or 'no engine'}. "
                    "Use --pdf-engine=embedded or leave the option out."
                )
        else:
            raise CompatError(
                f"weavon.compat does not support the option {arg}. It supports "
                + ", ".join(SUPPORTED_EXTRA_ARGS)
                + ". Run the weavon program for the other Pandoc options."
            )
