format:
    cargo fmt --all
    fd --extension nix --type file --exec-batch nix fmt -- {}
    shfmt --write .
    ruff format .

format-check:
    cargo fmt --all --check
    fd --extension nix --type file --exec-batch nix fmt -- --check {}
    shfmt --diff .
    ruff format --check .

check-workspace:
    #!/usr/bin/env bash
    set -euo pipefail
    check_crate() {
        cargo check --locked -p "$1" --all-targets
        dependencies=$(cargo tree --locked -p "$1" --all-features --prefix none)
        if grep -E "^($2) v" <<< "$dependencies"; then
            echo "Unexpected dependency in $1" >&2
            exit 1
        fi
    }
    check_crate erm-ir 'axum|reqwest|erm-record|erm-replay'
    check_crate erm-record 'axum|erm-replay'
    check_crate erm-replay 'axum|reqwest|erm-record'
    # Cargo rejects ambiguous package names when more than one version resolves.
    for dependency in axum http tower-http; do
        cargo tree --workspace --all-features --locked -i "$dependency" > /dev/null
    done

bench:
    cargo bench --locked --bench replay_timing
