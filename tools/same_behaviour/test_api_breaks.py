import tempfile
import unittest
from pathlib import Path

if __package__:
    from . import api_breaks, part_api
    from .sides import Side
else:
    import api_breaks, part_api
    from sides import Side

CASES = (
    ("removed_function", "pub fn f() {} pub fn g() {}", "pub fn f() {}", True),
    ("added_function", "pub fn f() {}", "pub fn f() {} pub fn g() {}", False),
    ("argument_type", "pub fn f(x: u32) {}", "pub fn f(x: u64) {}", True),
    ("argument_name", "pub fn f(x: u32) {}", "pub fn f(y: u32) {}", False),
    ("tuple_type", "pub fn f() -> (u8, u16) { (0, 0) }", "pub fn f() -> (u8, u32) { (0, 0) }", True),
    ("function_becomes_const", "pub fn f() {}", "pub const fn f() {}", False),
    ("function_loses_const", "pub const fn f() {}", "pub fn f() {}", True),
    ("function_must_be_used", "pub fn f() -> u8 { 0 }", "#[must_use] pub fn f() -> u8 { 0 }", False),
    ("constant_value", "pub const C: [u8; 2] = [1, 2];", "pub const C: [u8; 2] = [3, 4];", False),
    ("constant_type", "pub const C: [u8; 2] = [1, 2];", "pub const C: &[u8] = &[1, 2];", True),
    ("enum_variant_added", "pub enum E { A }", "pub enum E { A, B }", True),
    ("open_enum_variant_added", "#[non_exhaustive] pub enum E { A }", "#[non_exhaustive] pub enum E { A, B }", False),
    ("enum_variant_renamed", "#[non_exhaustive] pub enum E { A }", "#[non_exhaustive] pub enum E { B }", True),
    ("enum_becomes_open", "pub enum E { A }", "#[non_exhaustive] pub enum E { A }", True),
    ("variant_field_added", "pub enum E { A { x: u8 } }", "pub enum E { A { x: u8, y: u8 } }", True),
    ("field_added", "pub struct S { pub x: u8 }", "pub struct S { pub x: u8, pub y: u8 }", True),
    ("private_field_added", "pub struct S { pub x: u8 }", "pub struct S { pub x: u8, y: u8 }", True),
    ("field_added_beside_a_private_field", "pub struct S { pub x: u8, z: u8 }", "pub struct S { pub x: u8, pub y: u8, z: u8 }", False),
    ("private_tuple_field_added", "pub struct S(pub u8);", "pub struct S(pub u8, u8);", True),
    ("field_type", "pub struct S(pub Vec<u8>);", "pub struct S(pub Box<[u8]>);", True),
    ("method_added", "pub struct S; impl S { pub fn a(&self) {} }", "pub struct S; impl S { pub fn a(&self) {} pub fn b(&self) {} }", False),
    ("method_removed", "pub struct S; impl S { pub fn a(&self) {} pub fn b(&self) {} }", "pub struct S; impl S { pub fn a(&self) {} }", True),
    ("trait_impl_added", "pub struct S;", "pub struct S; impl Clone for S { fn clone(&self) -> S { S } }", False),
    ("trait_impl_removed", "#[derive(Clone)] pub struct S;", "pub struct S;", True),
    ("impl_for_each_type_added", "pub trait T {}", "pub trait T {} impl<A: Copy> T for A {}", True),
    ("type_with_no_unwind_safety_added", "", "pub struct S(pub Box<dyn Fn()>);", False),
    ("associated_type_changed", "pub struct S; impl core::ops::Deref for S { type Target = u8; fn deref(&self) -> &u8 { &0 } }",
     "pub struct S; impl core::ops::Deref for S { type Target = u16; fn deref(&self) -> &u16 { &0 } }", True),
    ("required_trait_method_added", "pub trait T { fn a(&self); }", "pub trait T { fn a(&self); fn b(&self); }", True),
    ("provided_trait_method_added", "pub trait T { fn a(&self); }", "pub trait T { fn a(&self); fn b(&self) {} }", False),
    ("required_associated_type_added", "pub trait T {}", "pub trait T { type A; }", True),
    ("associated_constant_with_a_value_added", "pub trait T { const B: u8; }", "pub trait T { const B: u8; const A: u8 = 1; }", False),
    ("trait_method_loses_its_body", "pub trait T { fn a(&self) {} }", "pub trait T { fn a(&self); }", True),
    ("trait_implementor_added", "pub trait T {} pub struct S;", "pub trait T {} pub struct S; impl T for S {}", False),
    ("bound_added", "pub fn f<A>(_: A) {}", "pub fn f<A: Copy>(_: A) {}", True),
    ("auto_trait_lost", "pub struct S { x: u8 }", "pub struct S { x: *const u8 }", True),
)  # fmt: skip


def entries(folder, source):
    (folder / "src").mkdir(parents=True)
    (folder / "Cargo.toml").write_text('[package]\nname = "demo"\nversion = "0.1.0"\nedition = "2021"\n', encoding="utf-8")
    (folder / "src" / "lib.rs").write_text(source, encoding="utf-8")
    side = Side("base", "0", folder, folder / "target", folder / "bin")
    return part_api.document(side, part_api.libraries(side, ["demo"]))["demo"]


class BreakingChanges(unittest.TestCase):
    def test_each_change_of_a_real_crate_is_breaking_or_permitted(self):
        with tempfile.TemporaryDirectory() as folder:
            base, head = (
                entries(Path(folder, side), "\n".join(f"pub mod {name} {{ {source} }}" for name, source in sources))
                for side, sources in (
                    ("base", [(name, old) for name, old, _, _ in CASES]),
                    ("head", [(name, new) for name, _, new, _ in CASES]),
                )
            )
        found = api_breaks.breaking_changes("demo", base, head)
        for name, _, _, breaking in CASES:
            with self.subTest(change=name):
                self.assertEqual(any(f"demo::{name}::" in change for change in found), breaking)


class Approvals(unittest.TestCase):
    CHANGE = "demo: changed demo::S [0123456789ab]"

    def setUp(self):
        self.guide = Path(self.enterContext(tempfile.TemporaryDirectory())) / "UPGRADE-0.4.md"
        self.guide.write_text("Replace demo::f and the old-format feature.", encoding="utf-8")

    def errors(self, found, *approved, reason="A reason.", migrate="Use the new API.", release="0.4.0", owner=""):
        text = f'baseline = "0.3.3"\nrelease = "{release}"\n{owner}' + "".join(
            f'[[break]]\nchange = "{change}"\nreason = "{reason}"\nmigrate = "{migrate}"\n' for change in approved
        )
        policy = api_breaks.parse_policy(text, "0.3.3", "0.3.3")
        return api_breaks.approval_errors(found, policy, self.guide)

    def test_an_approved_change_passes(self):
        self.assertEqual(self.errors([self.CHANGE], self.CHANGE), [])

    def test_a_change_with_no_entry_fails(self):
        other = "demo: removed demo::f"
        self.assertEqual(self.errors([self.CHANGE, other], self.CHANGE), [f"breaking change that 0.4.0 does not approve: {other}"])

    def test_a_second_change_of_an_approved_item_fails(self):
        again = self.CHANGE.replace("0123", "4567")
        self.assertEqual(len(self.errors([again], self.CHANGE)), 2)

    def test_an_entry_with_no_change_fails(self):
        self.assertEqual(self.errors([], self.CHANGE), [f"approval with no breaking change: {self.CHANGE}"])

    def test_an_entry_with_no_reason_fails(self):
        self.assertEqual(len(self.errors([self.CHANGE], self.CHANGE, reason=" ")), 1)

    def test_approvals_for_an_old_baseline_fail(self):
        with self.assertRaisesRegex(ValueError, "baseline"):
            api_breaks.parse_policy('baseline = "0.3.2"\nrelease = "0.4.0"', "0.3.3", "0.3.3")

    def test_migration_and_unique_changes_are_required(self):
        self.assertIn("migrate", self.errors([self.CHANGE], self.CHANGE, migrate=" ")[0])
        self.assertIn("duplicate", self.errors([self.CHANGE], self.CHANGE, self.CHANGE)[0])

    def test_a_change_alone_cannot_approve_a_break(self):
        text = f'baseline = "0.3.3"\nrelease = "0.4.0"\n[[break]]\nchange = "{self.CHANGE}"\n'
        policy = api_breaks.parse_policy(text, "0.3.3", "0.3.3")
        errors = api_breaks.approval_errors([self.CHANGE], policy, self.guide)
        self.assertEqual(len(errors), 2)
        self.assertIn("reason", errors[0])
        self.assertIn("migrate", errors[1])

    def test_removed_feature_needs_an_exact_approval_that_expires_on_restoration(self):
        removed = "demo: removed feature old-format"
        self.assertIn(removed, self.errors([removed])[0])
        self.assertEqual(self.errors([removed], removed), [])
        self.assertEqual(self.errors([], removed), [f"approval with no breaking change: {removed}"])

    def test_guide_is_required_only_with_entries_and_must_name_removed_paths(self):
        removed = "demo: removed demo::f"
        self.assertEqual(self.errors([removed], removed), [])
        self.guide.write_text("Replace demo::foo.", encoding="utf-8")
        self.assertIn("demo::f", self.errors([removed], removed)[0])
        self.guide.unlink()
        self.assertIn("UPGRADE-0.4.md", self.errors([self.CHANGE], self.CHANGE)[0])
        self.assertEqual(self.errors([]), [])

    def test_patch_exception_requires_a_real_calendar_date_at_the_top_level(self):
        self.assertEqual(self.errors([], release="0.3.4"), [])
        for value in ("", '"2025-02-29"', '"2026-13-10"', '"20261201"', '"2026-W01-1"', '2026-12-01', 'true'):
            with self.subTest(value=value):
                owner = f"owner_approval = {value}\n" if value else ""
                errors = self.errors([self.CHANGE], self.CHANGE, release="0.3.4", owner=owner)
                self.assertIn("owner_approval", errors[0])
        self.assertEqual(self.errors([self.CHANGE], self.CHANGE, release="0.3.4", owner='owner_approval = "2024-02-29"\n'), [])


if __name__ == "__main__":
    unittest.main()
