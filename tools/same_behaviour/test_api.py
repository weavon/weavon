import tempfile
import unittest
from pathlib import Path

import part_api
from sides import Side

NO_GENERICS = {"params": [], "where_predicates": []}


def function(output="u32"):
    sig = {"inputs": [], "output": {"primitive": output}, "is_c_variadic": False}
    return {"function": {"sig": sig, "generics": NO_GENERICS, "header": {}, "has_body": True}}


def entry(ident, name, inner, visibility="public"):
    return {"id": ident, "name": name, "visibility": visibility, "inner": inner, "attrs": [], "deprecation": None}


def document(*items, root_items):
    index = {str(i["id"]): i for i in items}
    index["0"] = entry(0, "demo", {"module": {"is_crate": True, "items": root_items, "is_stripped": False}})
    return {"format_version": 61, "root": 0, "index": index, "paths": {}}


class ApiReader(unittest.TestCase):
    def entries(self, doc):
        return part_api.Reader(doc).entries

    def test_move_into_a_private_module_with_a_re_export_is_no_difference(self):
        base = document(entry(1, "f", function()), root_items=[1])
        use = {"use": {"source": "m::f", "name": "f", "id": 7, "is_glob": False}}
        head = document(
            entry(5, "m", {"module": {"is_crate": False, "items": [7, 6], "is_stripped": False}}, "default"),
            entry(7, "f", function()),
            entry(6, "f", use),
            root_items=[5, 6],
        )
        head["index"]["6"]["visibility"] = "public"
        self.assertEqual(part_api.compare("demo", self.entries(base), self.entries(head)), [])

    def test_planted_removal_of_a_public_item_is_a_difference(self):
        base = document(entry(1, "f", function()), entry(2, "g", function()), root_items=[1, 2])
        head = document(entry(1, "f", function()), root_items=[1])
        found = part_api.compare("demo", self.entries(base), self.entries(head))
        self.assertEqual(found, ["api: demo: removed demo::g"])

    def test_planted_signature_change_is_a_difference(self):
        base = document(entry(1, "f", function("u32")), root_items=[1])
        head = document(entry(1, "f", function("u64")), root_items=[1])
        self.assertEqual(part_api.compare("demo", self.entries(base), self.entries(head)), ["api: demo: changed demo::f"])

    def test_narrowing_an_item_to_crate_visibility_is_a_difference(self):
        base = document(entry(1, "f", function()), root_items=[1])
        head = document(entry(1, "f", function(), "crate"), root_items=[1])
        self.assertEqual(len(part_api.compare("demo", self.entries(base), self.entries(head))), 1)

    def test_two_impl_blocks_of_one_type_compare_as_one_impl(self):
        def doc(*blocks):
            struct = {"struct": {"kind": "unit", "generics": NO_GENERICS, "impls": [block for block, _ in blocks]}}
            target = {"resolved_path": {"id": 1, "path": "T", "args": None}}
            items = [entry(1, "T", struct)]
            for block, names in blocks:
                impl = {"impl": {"blanket_impl": None, "trait": None, "for": target, "generics": NO_GENERICS,
                                 "items": [], "is_unsafe": False, "provided_trait_methods": [], "is_negative": False,
                                 "is_synthetic": False}}
                for offset, name in enumerate(names):
                    items.append(entry(block * 10 + offset, name, function()))
                    impl["impl"]["items"].append(block * 10 + offset)
                items.append(entry(block, None, impl))
            return document(*items, root_items=[1])

        base = doc((2, ["a", "b", "c"]), (3, ["d"]))
        head = doc((3, ["d"]), (2, ["a", "b", "c"]))
        self.assertEqual(part_api.compare("demo", self.entries(base), self.entries(head)), [])
        added = doc((2, ["a", "b", "c"]), (3, ["d", "e"]))
        self.assertIn(
            "api: demo: changed impl inherent for demo::T [31e7b4bb]",
            part_api.compare("demo", self.entries(base), self.entries(added)),
        )

    def test_unknown_format_version_stops_the_part(self):
        doc = document(root_items=[])
        doc["format_version"] = 1
        with self.assertRaises(Exception):
            part_api.Reader(doc)


class ApiWithRustdoc(unittest.TestCase):
    def api(self, source):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "src").mkdir()
            (root / "Cargo.toml").write_text('[package]\nname = "demo"\nversion = "0.1.0"\nedition = "2021"\n', encoding="utf-8")
            (root / "src" / "lib.rs").write_text(source, encoding="utf-8")
            side = Side("base", "0", root, root / "target", root / "bin")
            return part_api.document(side, part_api.libraries(side, ["demo"]))["demo"]

    def test_planted_removal_of_a_pub_fn_is_found_in_a_real_crate(self):
        base = self.api("pub fn a() {}\npub fn b() {}\n")
        head = self.api("pub fn a() {}\nfn b() {}\n")
        self.assertEqual(part_api.compare("demo", base, head), ["api: demo: removed demo::b"])

    def test_move_to_a_child_module_is_no_difference_in_a_real_crate(self):
        base = self.api("pub struct S { pub x: u8 }\nimpl S { pub fn get(&self) -> u8 { self.x } }\n")
        head = self.api(
            "mod inner { pub struct S { pub x: u8 }\nimpl S { pub fn get(&self) -> u8 { self.x } } }\npub use inner::S;\n"
        )
        self.assertEqual(part_api.compare("demo", base, head), [])


if __name__ == "__main__":
    unittest.main()
