"""Writes the package files of this folder with the sqlite3 module of Python
and the zstd program, so the tests of the readers do not depend on the
writers of the plugin.

Run it as `python3 make_packages.py`.
"""

import json
import sqlite3
import subprocess
import tempfile
import zipfile
from pathlib import Path

HERE = Path(__file__).parent
MARK = "\x1f"
NOTES = "CREATE TABLE notes (id integer primary key, guid text, mid integer, mod integer, usn integer, tags text, flds text, sfld integer, csum integer, flags integer, data text)"
CARDS = "CREATE TABLE cards (id integer primary key, nid integer, did integer, ord integer, odid integer)"


def collection(pragmas, statements, rows):
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "collection"
        db = sqlite3.connect(path)
        db.create_collation("unicase", lambda a, b: (a > b) - (a < b))
        for statement in pragmas + statements:
            db.execute(statement)
        for table, values in rows:
            marks = ",".join("?" * len(values))
            db.execute(f"INSERT INTO {table} VALUES ({marks})", values)
        db.commit()
        db.close()
        return path.read_bytes()


def note(identifier, note_type, fields, tags=""):
    text = MARK.join(fields)
    return ("notes", (identifier, f"g{identifier}", note_type, 0, 0, tags, text, fields[0], 0, 0, ""))


def package(name, entries):
    with zipfile.ZipFile(HERE / name, "w", zipfile.ZIP_DEFLATED) as archive:
        for entry, data in entries:
            info = zipfile.ZipInfo(entry, (1980, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, data)


def old():
    """The collection format 11 with UTF-16 text and small pages, so the
    tables have interior pages and most notes have overflow pages."""
    models = {
        "10": {"name": "Vocabulary", "flds": [{"name": "Word"}, {"name": "Unused"}, {"name": "Meaning"}]},
        "11": {"name": "Cloze", "flds": [{"name": "Text"}]},
    }
    decks = {"1": {"name": "Default"}, "20": {"name": "Français::Unité 1"}, "21": {"name": "Filtered"}}
    rows = [("col", (1, json.dumps(models), json.dumps(decks)))]
    for number in range(150):
        rows.append(note(1000 + number, 10, [f"mot {number}", "", f"word {number} " + "é" * (number % 7 * 100)], " a  b "))
        rows.append(("cards", (5000 + number, 1000 + number, 20, 0, 0)))
    rows.append(note(9000, 11, ["{{c1::Paris::city}} is in {{c2::France}}."]))
    rows.append(("cards", (9001, 9000, 1, 1, 0)))
    rows.append(("cards", (9002, 9000, 21, 0, 20)))
    data = collection(
        ["PRAGMA page_size = 512", "PRAGMA encoding = 'UTF-16le'"],
        ["CREATE TABLE col (id integer primary key, models text, decks text)", NOTES, CARDS],
        rows,
    )
    package("old.apkg", [("collection.anki2", data), ("media", "{}")])


def new():
    """The collection format 18 in Zstandard compression."""
    statements = [
        NOTES,
        CARDS,
        "CREATE TABLE notetypes (id integer NOT NULL PRIMARY KEY, name text NOT NULL COLLATE unicase, mtime_secs integer NOT NULL, usn integer NOT NULL, config blob NOT NULL)",
        "CREATE TABLE fields (ntid integer NOT NULL, ord integer NOT NULL, name text NOT NULL COLLATE unicase, config blob NOT NULL, PRIMARY KEY (ntid, ord)) without rowid",
        "CREATE UNIQUE INDEX idx_fields_name_ntid ON fields (name, ntid)",
        "CREATE TABLE decks (id integer PRIMARY KEY NOT NULL, name text NOT NULL COLLATE unicase, mtime_secs integer NOT NULL, usn integer NOT NULL, common blob NOT NULL, kind blob NOT NULL)",
    ]
    rows = [
        ("notetypes", (10, "Basic", 0, 0, b"\x01")),
        ("notetypes", (11, "Chemistry", 0, 0, b"\x01")),
        ("fields", (11, 1, "Symbol", b"")),
        ("fields", (10, 1, "Back", b"")),
        ("fields", (11, 0, "Element", b"")),
        ("fields", (10, 0, "Front", b"")),
        ("decks", (1, "Default", 0, 0, b"", b"")),
        ("decks", (20, f"Science{MARK}Chemistry", 0, 0, b"", b"")),
        ("decks", (21, "Science", 0, 0, b"", b"")),
        note(1, 10, ['What is <b>this</b>?<br><img src="cell&amp;wall.jpg" alt="a cell">', "A cell&nbsp;wall [sound:cell.mp3]"], "biology"),
        note(2, 10, ["Mass of \\(E = mc^2\\)", "<ul><li>energy<li><i>mass</i></ul>"]),
        note(3, 11, ["Gold", "Au"], "metal d-block"),
        note(4, 11, ["Silver", "Ag"]),
        ("cards", (1, 1, 21, 0, 0)),
        ("cards", (2, 2, 21, 0, 0)),
        ("cards", (3, 3, 20, 0, 0)),
        ("cards", (4, 4, 20, 0, 0)),
    ]
    # Many rows give the compressed file each kind of Zstandard table.
    for number in range(400):
        rows.append(note(100 + number, 11, [f"Isotope {number * number % 397}", f"<sup>{number}</sup>X"]))
        rows.append(("cards", (100 + number, 100 + number, 20, 0, 0)))
    data = collection([], statements, rows)
    compressed = subprocess.run(["zstd", "-19", "-c"], input=data, capture_output=True, check=True).stdout
    placeholder = collection([], [NOTES], [note(1, 1, ["Please update Anki."])])
    package("new.apkg", [("meta", b"\x08\x03"), ("collection.anki2", placeholder), ("collection.anki21b", compressed)])


old()
new()
