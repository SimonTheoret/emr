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
