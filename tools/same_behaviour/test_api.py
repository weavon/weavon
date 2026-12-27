import json
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest.mock import patch

if __package__:
    from . import part_api
    from .sides import Side
else:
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
        return part_api.Reader(doc).describe_all()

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

    def test_methods_in_a_new_impl_block_are_no_difference(self):
        def doc(*blocks):
            target = {"resolved_path": {"id": 1, "path": "T", "args": None}}
            struct = {"struct": {"kind": "unit", "generics": NO_GENERICS, "impls": [b for b, _ in blocks]}}
            items = [entry(1, "T", struct)]
            for block, names in blocks:
                impl = {"impl": {"blanket_impl": None, "trait": None, "for": target, "generics": NO_GENERICS,
                                 "items": [], "is_unsafe": False, "provided_trait_methods": [], "is_negative": False,
                                 "is_synthetic": False}}
                for offset, (name, visibility) in enumerate(names):
                    items.append(entry(block * 10 + offset, name, function(), visibility))
                    impl["impl"]["items"].append(block * 10 + offset)
                items.append(entry(block, None, impl))
            return document(*items, root_items=[1])

        base = doc((2, [("a", "public"), ("b", "public"), ("p", "crate")]))
        head = doc((2, [("a", "public")]), (3, [("b", "public")]), (4, [("p", "crate")]))
        self.assertEqual(part_api.compare("demo", self.entries(base), self.entries(head)), [])
        narrowed = doc((2, [("a", "public")]), (3, [("b", "crate")]))
        self.assertEqual(
            part_api.compare("demo", self.entries(base), self.entries(narrowed)),
            ["api: demo: changed impl inherent for demo::T [31e7b4bb]"],
        )

    def test_a_method_moved_to_a_block_with_a_narrower_bound_is_a_difference(self):
        param = {"name": "T", "kind": {"type": {"bounds": [], "default": None, "is_synthetic": False}}}
        bound = {"trait_bound": {"trait": {"id": 99, "path": "Clone", "args": None}, "generic_params": [],
                                 "modifier": "none"}}
        bounded = {"name": "T", "kind": {"type": {"bounds": [bound], "default": None, "is_synthetic": False}}}
        any_t, clone_t = {"params": [param], "where_predicates": []}, {"params": [bounded], "where_predicates": []}

        def doc(*blocks):
            target = {"resolved_path": {"id": 1, "path": "S", "args": None}}
            struct = {"struct": {"kind": "unit", "generics": any_t, "impls": [b for b, _, _ in blocks]}}
            items = [entry(1, "S", struct)]
            for block, generics, names in blocks:
                impl = {"impl": {"blanket_impl": None, "trait": None, "for": target, "generics": generics,
                                 "items": [], "is_unsafe": False, "provided_trait_methods": [], "is_negative": False,
                                 "is_synthetic": False}}
                for offset, name in enumerate(names):
                    items.append(entry(block * 10 + offset, name, function()))
                    impl["impl"]["items"].append(block * 10 + offset)
                items.append(entry(block, None, impl))
            return document(*items, root_items=[1])

        base = doc((2, any_t, ["a", "b"]), (3, clone_t, ["c"]))
        head = doc((2, any_t, ["a"]), (3, clone_t, ["b", "c"]))
        self.assertEqual(len(part_api.compare("demo", self.entries(base), self.entries(head))), 1)
        same_shape_split = doc((2, any_t, ["a"]), (4, any_t, ["b"]), (3, clone_t, ["c"]))
        self.assertEqual(part_api.compare("demo", self.entries(base), self.entries(same_shape_split)), [])

    def test_a_type_of_another_crate_has_its_public_path(self):
        def doc(path):
            sig = {"inputs": [["x", {"resolved_path": {"id": 9, "path": "T", "args": None}}]], "output": None,
                   "is_c_variadic": False}
            f = {"function": {"sig": sig, "generics": NO_GENERICS, "header": {}, "has_body": True}}
            result = document(entry(1, "f", f), root_items=[1])
            result["paths"]["9"] = {"crate_id": 1, "path": path, "kind": "struct"}
            return result

        def entries(doc, aliases):
            return part_api.Reader(doc).describe_all(aliases)

        moved = {"dep::inner::T": "dep::T"}
        base, head = doc(["dep", "T"]), doc(["dep", "inner", "T"])
        self.assertEqual(part_api.compare("demo", entries(base, {}), entries(head, moved)), [])
        self.assertEqual(
            part_api.compare("demo", entries(base, {}), entries(head, {})), ["api: demo: changed demo::f"]
        )

    def test_unknown_format_version_stops_the_part(self):
        doc = document(root_items=[])
        doc["format_version"] = 1
        with self.assertRaises(Exception):
            part_api.Reader(doc)


class ReleaseSide(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        (self.root / "spec").mkdir()
        (self.root / "rust-toolchain.toml").write_text("", encoding="utf-8")
        self.fixture = self.root / "spec/api-baseline.toml"
        self.baseline = (
            'baseline = "0.3.3"\nroots = ["weavon"]\n'
            'dependencies = ["weavon", "weavon-a", "weavon-b"]\n'
            '[features]\nweavon = ["old-feature"]\n'
        )
        self.fixture.write_text(self.baseline, encoding="utf-8")
        self.policy = part_api.api_breaks.parse_policy('baseline = "0.3.3"\nrelease = "0.4.0"', "0.3.3", "0.3.3")
        self.messages = []

    def compare(self, *, features=("old-feature",), base=None, head=None):
        packages = [
            {"name": "weavon", "targets": [{"name": "weavon", "kind": ["lib"]}],
             "features": dict.fromkeys(features, []),
             "dependencies": [{"name": "weavon-base", "kind": None}, {"name": "weavon-private", "kind": None}]},
            {"name": "weavon-base", "targets": [], "dependencies": [{"name": "weavon-opc-kernel", "kind": "build"}]},
            {"name": "weavon-opc-kernel", "targets": [], "dependencies": []},
            {"name": "weavon-private", "targets": [], "publish": [], "dependencies": []},
        ]

        def docs(side, names):
            self.assertEqual(names, {"weavon": "weavon"})
            return {"weavon": (base if side.role == "base" else head) or {}}

        with patch.object(part_api, "workspace_packages", return_value=packages), patch.object(part_api, "document", docs):
            return part_api.check_release(self.root, self.root / "target", self.policy, ["weavon"], self.messages.append)

    def test_release_pins_indirect_workspace_dependencies_even_if_head_drops_them(self):
        self.assertEqual(self.compare(features=("old-feature", "added")), 0)
        manifest = tomllib.loads((self.root / "target/api-breaks/base/Cargo.toml").read_text(encoding="utf-8"))
        self.assertEqual(manifest["dependencies"], {
            "weavon": "=0.3.3",
            "weavon-a": "=0.3.3",
            "weavon-b": "=0.3.3",
        })

    def test_feature_and_item_removals_both_need_approval(self):
        self.assertEqual(self.compare(features=(), base={"weavon::gone": "old"}), 1)
        self.assertIn("weavon: removed feature old-feature", "\n".join(self.messages))
        self.assertIn("weavon: removed weavon::gone", "\n".join(self.messages))

    def test_approved_removal_fails_again_when_the_item_returns(self):
        item = {"weavon::gone": "old"}
        self.assertEqual(self.compare(base=item), 1)
        (self.root / "docs").mkdir()
        (self.root / "docs/UPGRADE-0.4.md").write_text("Replace weavon::gone with weavon::new.", encoding="utf-8")
        self.policy = part_api.api_breaks.parse_policy(
            'baseline = "0.3.3"\nrelease = "0.4.0"\n'
            '[[break]]\nchange = "weavon: removed weavon::gone"\n'
            'reason = "The functions were identical."\nmigrate = "Call weavon::new."\n',
            "0.3.3", "0.3.3",
        )
        self.assertEqual(self.compare(base=item), 0)
        self.assertEqual(self.compare(base=item, head=item), 1)
        self.assertIn("approval with no breaking change: weavon: removed weavon::gone", "\n".join(self.messages))

    def test_failed_metadata_is_an_operational_error(self):
        with patch.object(part_api, "workspace_packages", side_effect=part_api.KitError("cargo metadata failed")):
            code = part_api.check_release(self.root, self.root / "target", self.policy, ["weavon"], self.messages.append)
        self.assertEqual(code, 2)
        self.assertIn("cargo metadata failed", self.messages[0])

    def test_missing_malformed_or_incomplete_baseline_is_an_operational_failure(self):
        self.fixture.unlink()
        self.assertEqual(self.compare(), 2)
        for value in (
            "[",
            self.baseline.replace("0.3.3", "0.3.2"),
            self.baseline.replace('roots = ["weavon"]', 'roots = []'),
            self.baseline.replace('"weavon", ', ''),
            self.baseline.replace('"weavon-b"', '"weavon-a"'),
            self.baseline.split("[features]")[0],
        ):
            with self.subTest(value=value):
                self.fixture.write_text(value, encoding="utf-8")
                self.assertEqual(self.compare(), 2)

    def test_tagged_baseline_has_the_six_stable_roots_and_non_dev_closure(self):
        snapshot = tomllib.loads((part_api.REPO / "spec/api-baseline.toml").read_text(encoding="utf-8"))
        self.assertEqual(snapshot["baseline"], "0.3.3")
        self.assertEqual(set(snapshot["roots"]), {"weavon", "weavon-ast", "weavon-ast-core", "weavon-core", "weavon-templates", "weavon-c"})
        self.assertEqual(set(snapshot["features"]), set(snapshot["roots"]))
        self.assertIn("reader-pdf", snapshot["features"]["weavon"])
        self.assertEqual(snapshot["dependencies"], sorted(set(snapshot["dependencies"])))
        self.assertEqual(len(snapshot["dependencies"]), 61)
        self.assertIn("weavon-buildutil", snapshot["dependencies"])
        self.assertNotIn("weavon-harness", snapshot["dependencies"])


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

    def test_impl_methods_in_a_child_module_are_no_difference_in_a_real_crate(self):
        base = self.api("pub struct S;\nimpl S { pub fn a(&self) {} pub fn b(&self) {} fn c(&self) {} }\n")
        head = self.api(
            "pub struct S;\nimpl S { pub fn a(&self) {} }\n"
            "mod more { impl super::S { pub fn b(&self) {} pub(crate) fn c(&self) {} } }\n"
        )
        self.assertEqual(part_api.compare("demo", base, head), [])
        hidden = self.api("pub struct S;\nimpl S { pub fn a(&self) {} }\nmod more { impl super::S { fn b(&self) {} } }\n")
        self.assertEqual(len(part_api.compare("demo", base, hidden)), 1)

    def test_move_to_a_child_module_is_no_difference_in_a_real_crate(self):
        base = self.api("pub struct S { pub x: u8 }\nimpl S { pub fn get(&self) -> u8 { self.x } }\n")
        head = self.api(
            "mod inner { pub struct S { pub x: u8 }\nimpl S { pub fn get(&self) -> u8 { self.x } } }\npub use inner::S;\n"
        )
        self.assertEqual(part_api.compare("demo", base, head), [])


if __name__ == "__main__":
    unittest.main()
