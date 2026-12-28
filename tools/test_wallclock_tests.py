"""Tests of tools/wallclock_tests.py: each form of a time assertion is found."""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import wallclock_tests  # noqa: E402


def scan(source: str) -> list[wallclock_tests.Finding]:
    with tempfile.TemporaryDirectory(prefix="weavon-wallclock-") as tmp:
        root = Path(tmp)
        src = root / "crates/demo/src"
        src.mkdir(parents=True)
        (src / "lib.rs").write_text(source, encoding="utf-8")
        return wallclock_tests.scan(root)


def findings(source: str) -> list[str]:
    return [finding.name for finding in scan(source) if finding.kind == "time"]


def guard_findings(source: str) -> list[str]:
    return [finding.name for finding in scan(source) if finding.kind == "guard"]


GUARD = "    if std::env::var_os(\"WEAVON_TIMING\").is_some() {\n"


class WallclockScanTests(unittest.TestCase):
    def test_direct_elapsed_assertion(self) -> None:
        self.assertEqual(findings(
            "#[test]\nfn a() {\n    let s = Instant::now();\n    assert!(s.elapsed() < Duration::from_secs(1));\n}\n"
        ), ["a"])

    def test_bound_time_variable(self) -> None:
        self.assertEqual(findings(
            "#[test]\nfn a() {\n    let s = Instant::now();\n    let took = s.elapsed();\n    assert!(took.as_millis() < 500, \"{took:?}\");\n}\n"
        ), ["a"])

    def test_helper_with_a_duration_parameter(self) -> None:
        self.assertEqual(findings(
            "fn within(d: Duration) {\n    assert!(d < Duration::from_secs(1));\n}\n"
            "#[test]\nfn a() {\n    let s = Instant::now();\n    within(s.elapsed());\n}\n"
        ), ["a"])

    def test_function_that_returns_a_measured_time(self) -> None:
        self.assertEqual(findings(
            "fn time() -> Duration {\n    let s = Instant::now();\n    s.elapsed()\n}\n"
            "#[test]\nfn a() {\n    let t = time();\n    assert!(t < Duration::from_secs(1));\n}\n"
        ), ["a"])

    def test_panic_in_an_if_on_a_time(self) -> None:
        self.assertEqual(findings(
            "#[test]\nfn a() {\n    let s = Instant::now();\n    if s.elapsed() > Duration::from_secs(30) {\n        panic!(\"slow\");\n    }\n}\n"
        ), ["a"])

    def test_guarded_limit_is_accepted(self) -> None:
        self.assertEqual(findings(
            "#[test]\nfn a() {\n    let s = Instant::now();\n"
            "    if std::env::var_os(\"WEAVON_TIMING\").is_some() {\n        assert!(s.elapsed() < Duration::from_secs(1));\n    }\n"
            "    if std::env::var_os(\"WEAVON_TIMING\").is_some() && s.elapsed() > Duration::from_secs(9) {\n        panic!(\"slow\");\n    }\n}\n"
        ), [])

    def test_other_environment_variable_is_not_a_guard(self) -> None:
        self.assertEqual(findings(
            "#[test]\nfn a() {\n    let s = Instant::now();\n"
            "    if std::env::var_os(\"CI\").is_some() {\n        assert!(s.elapsed() < Duration::from_secs(1));\n    }\n}\n"
        ), ["a"])

    def test_lower_bound_after_a_wait_is_accepted(self) -> None:
        self.assertEqual(findings(
            "#[test]\nfn a() {\n    let s = Instant::now();\n    wait();\n    assert!(s.elapsed() >= Duration::from_millis(900));\n}\n"
        ), [])

    def test_comments_strings_and_constants_are_not_measured_times(self) -> None:
        self.assertEqual(findings(
            "#[test]\nfn a() {\n    // assert!(s.elapsed() < limit);\n"
            "    let text = \"assert!(Instant::now().elapsed() < x)\";\n"
            "    assert_eq!(config.timeout, Duration::from_secs(30), \"{text}\");\n}\n"
        ), [])

    def test_function_that_is_not_a_test_is_not_a_finding(self) -> None:
        self.assertEqual(findings(
            "fn bench() {\n    let s = Instant::now();\n    assert!(s.elapsed() < Duration::from_secs(1));\n}\n"
        ), [])

    def test_time_that_a_closure_returns(self) -> None:
        self.assertEqual(findings(
            "#[test]\nfn a() {\n    let run = |n| {\n        let s = Instant::now();\n        work(n);\n        s.elapsed()\n    };\n"
            "    let small = run(1);\n    let large = run(8);\n    assert!(large < small * 10);\n}\n"
        ), ["a"])

    def test_best_of_several_runs_kept_by_reassignment(self) -> None:
        self.assertEqual(findings(
            "fn time(n: usize) -> Duration {\n    let s = Instant::now();\n    work(n);\n    s.elapsed()\n}\n"
            "#[test]\nfn a() {\n    let mut best = Duration::MAX;\n    for _ in 0..3 {\n        best = best.min(time(8));\n    }\n"
            "    assert!(best < Duration::from_millis(40));\n}\n"
        ), ["a"])

    def test_thread_cpu_clock_is_a_measured_time(self) -> None:
        self.assertEqual(findings(
            "#[test]\nfn a() {\n    let clock = || nix::time::ClockId::CLOCK_THREAD_CPUTIME_ID\n        .now()\n        .map(Duration::from);\n"
            "    let start = clock().unwrap();\n    work();\n    let took = clock().unwrap() - start;\n"
            "    assert!(took < Duration::from_millis(40));\n}\n"
        ), ["a"])

    def test_time_check_that_fills_an_asserted_list(self) -> None:
        source = (
            "fn read_time(t: &str) -> Duration {\n    let s = Instant::now();\n    read(t);\n    s.elapsed()\n}\n"
            "#[test]\nfn a() {\n    let mut slow = Vec::new();\n"
            "    let (small, large) = (read_time(\"a\"), read_time(\"aaaa\"));\n"
            "    if large > small * 8 {\n        slow.push(format!(\"{small:?} {large:?}\"));\n    }\n"
            "ASSERT\n}\n"
        )
        self.assertEqual(findings(source.replace("ASSERT", "    assert!(slow.is_empty(), \"{slow:?}\");")), ["a"])
        self.assertEqual(findings(source.replace("ASSERT", "    assert!(other.is_empty());")), [])

    def test_helper_that_returns_a_list_filled_by_a_time_check(self) -> None:
        self.assertEqual(findings(
            "fn torture(t: &str, bound: Duration) -> Vec<String> {\n    let mut failures = Vec::new();\n"
            "    let s = Instant::now();\n    read(t);\n    let elapsed = s.elapsed();\n"
            "    if elapsed > bound {\n        failures.push(format!(\"{elapsed:?}\"));\n    }\n    failures\n}\n"
            "#[test]\nfn a() {\n    let failures = torture(\"x\", Duration::from_secs(5));\n"
            "    assert!(failures.is_empty());\n}\n"
        ), ["a"])

    def test_tuple_position_of_a_returned_time(self) -> None:
        source = (
            "fn timed(b: &[u8]) -> (Result<Doc>, Duration) {\n    let s = Instant::now();\n    (read(b), s.elapsed())\n}\n"
            "#[test]\nfn a() {\n    let (result, elapsed) = timed(b\"x\");\n    let kept = result.unwrap().len();\nASSERT\n}\n"
        )
        self.assertEqual(findings(source.replace("ASSERT", "    assert!(kept < 10);")), [])
        self.assertEqual(findings(source.replace("ASSERT", "    assert!(elapsed < Duration::from_secs(1));")), ["a"])
        two_type_arguments = source.replace("Result<Doc>", "Result<Doc, Error>")
        self.assertEqual(findings(two_type_arguments.replace("ASSERT", "    assert!(elapsed < Duration::from_secs(1));")), ["a"])

    def test_time_as_a_call_argument_is_not_a_measured_time(self) -> None:
        self.assertEqual(findings(
            "#[test]\nfn a() {\n    let far = Instant::now() + Duration::from_secs(120);\n"
            "    assert!(deadline(far).remaining() <= Duration::from_secs(1));\n"
            "    assert_eq!(render(Some(Instant::now())), None);\n}\n"
        ), [])

    def test_guarded_assertion_without_a_time_is_a_finding(self) -> None:
        self.assertEqual(guard_findings(
            "#[test]\nfn a() {\n    let (tx, rx) = sync_channel(1);\n" + GUARD +
            "        assert!(tx.try_send(Connection { accepted: Instant::now() }).is_ok());\n    }\n    dispatch(rx);\n}\n"
        ), ["a"])
        self.assertEqual(guard_findings(
            "#[test]\nfn a() {\n    let s = Instant::now();\n" + GUARD +
            "        assert_eq!(budget.step(), Err(Deadline));\n    }\n}\n"
        ), ["a"])

    def test_guarded_time_limit_is_not_a_guard_finding(self) -> None:
        self.assertEqual(guard_findings(
            "#[test]\nfn a() {\n    let s = Instant::now();\n    work();\n    let took = s.elapsed();\n" + GUARD +
            "        assert!(took.as_secs_f64() < 2.0, \"{took:?}\");\n        assert!(Instant::now() < deadline);\n    }\n}\n"
        ), [])

    def test_repository_has_no_finding(self) -> None:
        self.assertEqual(wallclock_tests.scan(wallclock_tests.ROOT), [])


if __name__ == "__main__":
    unittest.main()
