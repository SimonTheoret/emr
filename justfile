format:
    cargo fmt
    fd --extension nix --type file --exec-batch nix fmt -- {}
    shfmt --write .
    ruff format .

format-check:
    cargo fmt --check
    fd --extension nix --type file --exec-batch nix fmt -- --check {}
    shfmt --diff .
    ruff format --check .

bench:
    cargo bench --locked --bench replay_timing

bench-compare base="main":
    scripts/bench-compare.sh {{ base }}
