#!/usr/bin/env bash
# Runs the replay timing benchmark at a base revision, then on the working tree, and fails if
# the working tree regressed. Each side runs its own harness, so fixtures match its mock schema.
set -euo pipefail

base_rev=${1:?usage: bench-compare.sh <base-rev>}
repo=$(git rev-parse --show-toplevel)
export CRITERION_HOME="$repo/target/criterion"
group_dir="$CRITERION_HOME/replay_timing"
base_src=$(mktemp -d)
trap 'rm -rf "$base_src"' EXIT

# -m: archived files carry the commit's mtime, which could make cargo reuse a newer base build.
git -C "$repo" archive "$base_rev" | tar -x -m -C "$base_src"
if [[ ! -f $base_src/benches/replay_timing.rs ]]; then
	echo "::notice title=No replay timing baseline::$base_rev has no replay timing benchmark."
	exit 0
fi

# Runs in an `if`, where `set -e` does not apply, hence the explicit returns.
compare_once() {
	# Criterion compares against whatever baseline it finds, so start from none.
	rm -rf "$group_dir"
	(
		cd "$base_src"
		# The base need not be warning-free under this revision's toolchain.
		CARGO_TARGET_DIR="$repo/target/bench-base" RUSTFLAGS="${RUSTFLAGS:-} --cap-lints=warn" \
			cargo bench --locked --bench replay_timing -- --save-baseline before
	) || return
	# Left in place, the base run's `new` results would hide a benchmark criterion failed to compare.
	find "$group_dir" -type d -name new -prune -exec rm -rf {} + || return
	(
		cd "$repo"
		cargo bench --locked --bench replay_timing -- --baseline-lenient before
	) || return
	python3 "$repo/scripts/bench_gate.py" "$group_dir"
}

if compare_once; then
	exit 0
fi
echo "::warning title=Replay timing regressed::Measuring both sides again to rule out noise."
if ! compare_once; then
	echo "::error title=Replay timing regressed::A second run confirmed it; see the job summary."
	exit 1
fi
