import contextlib
import io
import json
import os
import tempfile
import unittest
import unittest.mock
from pathlib import Path

import bench_gate

MS = 1_000_000.0


def write_estimates(bench_dir: Path, kind: str, mean: float) -> None:
    (bench_dir / kind).mkdir(parents=True, exist_ok=True)
    estimate = {"point_estimate": mean, "confidence_interval": {}}
    (bench_dir / kind / "estimates.json").write_text(json.dumps({"mean": estimate}))


def write_change(bench_dir: Path, lower: float, upper: float) -> None:
    (bench_dir / "change").mkdir(parents=True)
    interval = {"lower_bound": lower, "upper_bound": upper}
    estimate = {"point_estimate": (lower + upper) / 2, "confidence_interval": interval}
    (bench_dir / "change" / "estimates.json").write_text(json.dumps({"mean": estimate}))


def write_compared(bench_dir: Path, before: float, new: float, lower: float) -> None:
    """The upper bound sits well past every threshold, so only the lower bound decides."""
    write_estimates(bench_dir, bench_gate.BASELINE, before)
    write_estimates(bench_dir, "new", new)
    write_change(bench_dir, lower, lower + 1.0)


def run_gate(group_dir: Path) -> tuple[int, str]:
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        status = bench_gate.main(["bench_gate.py", str(group_dir)])
    return status, out.getvalue()


class GateTest(unittest.TestCase):
    def setUp(self) -> None:
        self.group = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(unittest.mock.patch.dict(os.environ))
        os.environ.pop("GITHUB_STEP_SUMMARY", None)

    def test_compared_benchmarks_regress_only_past_both_thresholds(self) -> None:
        rel = bench_gate.REL_THRESHOLD
        above_rel = rel + 0.01
        at_abs = 1 * MS + bench_gate.ABS_THRESHOLD_NS
        above_abs = at_abs + 1_000
        cases = [
            ("both exceeded", 1 * MS, above_abs, above_rel, 1),
            ("relative within noise", 1 * MS, above_abs, 0.05, 0),
            ("relative at its threshold", 1 * MS, above_abs, rel, 0),
            ("absolute within noise", 0.1 * MS, 0.1 * MS + 20_000, 0.5, 0),
            ("absolute at its threshold", 1 * MS, at_abs, above_rel, 0),
            ("improved", 1 * MS, 0.5 * MS, -0.6, 0),
        ]
        for name, before, new, lower, expected in cases:
            with self.subTest(name), tempfile.TemporaryDirectory() as group:
                write_compared(Path(group) / "frame_gap" / "1ms", before, new, lower)

                status, report = run_gate(Path(group))

                self.assertEqual(status, expected, report)
                self.assertIn("frame_gap/1ms", report)

    def test_benchmarks_without_comparison_do_not_fail(self) -> None:
        write_estimates(self.group / "added", "new", 5 * MS)
        write_estimates(self.group / "dropped", bench_gate.BASELINE, 1 * MS)

        status, report = run_gate(self.group)

        self.assertEqual(status, 0, report)
        self.assertIn("| added | — | 5000.0 µs | — | new |", report)
        self.assertIn("| dropped | 1000.0 µs | — | — | removed |", report)

    def test_regression_is_reported_in_the_step_summary(self) -> None:
        summary = self.group / "summary.md"
        summary.write_text("earlier step\n")
        os.environ["GITHUB_STEP_SUMMARY"] = str(summary)
        for name in ("d", "b", "a", "c"):
            write_compared(self.group / "frame_gap" / name, 1 * MS, 2 * MS, 0.5)

        status, report = run_gate(self.group / "frame_gap")

        self.assertEqual(status, 1)
        self.assertIn("Regressed: a, b, c, d", report)
        self.assertIn("| [+50.0%, +150.0%] |", report)
        text = summary.read_text()
        self.assertTrue(text.startswith("earlier step\n"), text)
        self.assertRegex(
            text, r"(?s)\| a \|.*\| regressed \|.*\| b \|.*\| regressed \|"
        )

    def test_wrong_arguments_are_a_usage_error(self) -> None:
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(bench_gate.main(["bench_gate.py"]), 2)

    def test_missing_estimates_fail_loudly(self) -> None:
        with self.assertRaises(bench_gate.GateError):
            run_gate(self.group)

    def test_uncompared_benchmark_fails_loudly(self) -> None:
        write_estimates(self.group / "failed", bench_gate.BASELINE, 1 * MS)
        write_estimates(self.group / "failed", "new", 1 * MS)

        with self.assertRaises(bench_gate.GateError):
            run_gate(self.group)

    def test_change_without_bounds_fails_loudly(self) -> None:
        write_compared(self.group / "frame_gap" / "1ms", 1 * MS, 2 * MS, 0.5)
        change = self.group / "frame_gap" / "1ms" / "change" / "estimates.json"
        change.write_text(json.dumps({"mean": {"confidence_interval": {}}}))

        with self.assertRaises(KeyError):
            run_gate(self.group)

    def test_change_without_baseline_fails_loudly(self) -> None:
        write_estimates(self.group / "orphan", "new", 1 * MS)
        write_change(self.group / "orphan", 0.5, 0.6)

        with self.assertRaises(bench_gate.GateError):
            run_gate(self.group)


if __name__ == "__main__":
    unittest.main()
