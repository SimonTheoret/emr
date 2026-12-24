"""Fail when criterion shows a benchmark regressed against the `before` baseline.

Usage: bench_gate.py <criterion group dir>, e.g. target/criterion/replay_timing.
"""

import json
import os
import sys
from dataclasses import dataclass
from enum import Enum
from pathlib import Path

BASELINE = "before"
# A regression must clear both, so runner noise on tiny deviations does not fail a PR.
REL_THRESHOLD = 0.10
ABS_THRESHOLD_NS = 50_000

type Nanoseconds = float


class GateError(Exception):
    """The criterion output is not laid out as expected."""


class Verdict(Enum):
    REGRESSED = "regressed"
    UNCHANGED = "unchanged"
    NEW = "new"
    REMOVED = "removed"


@dataclass(frozen=True)
class Comparison:
    """One benchmark's mean before and after, and the CI of its relative change."""

    benchmark: str
    before: Nanoseconds | None
    new: Nanoseconds | None
    change_lower: float | None
    change_upper: float | None

    def give_verdict(self) -> Verdict:
        if self.before is None:
            return Verdict.NEW
        if self.new is None or self.change_lower is None:
            return Verdict.REMOVED
        regressed = (
            self.change_lower > REL_THRESHOLD
            and self.new - self.before > ABS_THRESHOLD_NS
        )
        return Verdict.REGRESSED if regressed else Verdict.UNCHANGED


def read_json(path: Path) -> dict:
    return json.loads(path.read_text())


def read_mean(path: Path) -> Nanoseconds | None:
    return read_json(path)["mean"]["point_estimate"] if path.exists() else None


def read_comparison(group_dir: Path, bench_dir: Path) -> Comparison:
    """Read one benchmark. bench-compare.sh deletes the base run's `new` results, so `new`
    exists only if this revision ran the benchmark."""
    name = bench_dir.relative_to(group_dir).as_posix()
    before = bench_dir / BASELINE / "estimates.json"
    new = bench_dir / "new" / "estimates.json"
    change = bench_dir / "change" / "estimates.json"
    if change.exists() and not before.exists():
        raise GateError(f"{change} has no {BASELINE} baseline beside it")
    if before.exists() and new.exists() and not change.exists():
        raise GateError(f"{name} ran but criterion did not compare it; see its errors")
    change_ci = (
        read_json(change)["mean"]["confidence_interval"] if change.exists() else None
    )
    return Comparison(
        benchmark=name,
        before=read_mean(before),
        new=read_mean(new),
        change_lower=None if change_ci is None else change_ci["lower_bound"],
        change_upper=None if change_ci is None else change_ci["upper_bound"],
    )


def read_comparisons(group_dir: Path) -> list[Comparison]:
    bench_dirs = sorted(
        {
            p.parent.parent
            for kind in (BASELINE, "new")
            for p in group_dir.glob(f"**/{kind}/estimates.json")
        }
    )
    if not bench_dirs:
        raise GateError(f"no criterion estimates under {group_dir}")
    return [read_comparison(group_dir, d) for d in bench_dirs]


def format_duration(value: Nanoseconds | None) -> str:
    return "—" if value is None else f"{value / 1000:.1f} µs"


def format_change(comparison: Comparison) -> str:
    if comparison.change_lower is None or comparison.change_upper is None:
        return "—"
    return f"[{comparison.change_lower:+.1%}, {comparison.change_upper:+.1%}]"


def give_report(comparisons: list[Comparison]) -> str:
    rows = [
        "| Benchmark | Before | Now | Mean change (CI) | Verdict |",
        "| --- | --- | --- | --- | --- |",
    ]
    rows += [
        f"| {c.benchmark} | {format_duration(c.before)} | {format_duration(c.new)} "
        f"| {format_change(c)} | {c.give_verdict().value} |"
        for c in comparisons
    ]
    thresholds = (
        f"Regressed: CI lower bound above {REL_THRESHOLD:+.0%} "
        f"and mean up by more than {ABS_THRESHOLD_NS / 1000:.0f} µs."
    )
    return "\n".join(["## Replay timing", "", *rows, "", thresholds, ""])


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    comparisons = read_comparisons(Path(argv[1]))
    report = give_report(comparisons)
    print(report)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a") as file:
            file.write(report)
    regressed = [
        c.benchmark for c in comparisons if c.give_verdict() is Verdict.REGRESSED
    ]
    if regressed:
        print(f"Regressed: {', '.join(regressed)}")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
