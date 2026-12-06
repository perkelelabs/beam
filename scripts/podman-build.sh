#!/usr/bin/env bash
set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
IMAGE="${BEAM_BUILDER_IMAGE:-localhost/lnxmaster-builder:f45}"
CARGO_HOME_VOL="beam-cargo-home"
CARGO_TARGET_VOL="beam-target"

CMD="${1:-build}"
shift || true

podman volume exists "$CARGO_HOME_VOL" || podman volume create "$CARGO_HOME_VOL" >/dev/null
podman volume exists "$CARGO_TARGET_VOL" || podman volume create "$CARGO_TARGET_VOL" >/dev/null

run_cargo() {
    podman run --rm \
        -v "${PROJECT_DIR}:/src:Z" \
        -v "${CARGO_HOME_VOL}:/cargo-home" \
        -v "${CARGO_TARGET_VOL}:/cargo-target" \
        -e CARGO_HOME=/cargo-home \
        -e CARGO_TARGET_DIR=/cargo-target \
        -w /src \
        "$IMAGE" \
        "$@"
}

case "$CMD" in
    fmt)
        run_cargo cargo fmt --check "$@"
        ;;
    fmt-fix)
        run_cargo cargo fmt "$@"
        ;;
    test)
        run_cargo cargo test "$@"
        ;;
    check)
        run_cargo cargo clippy --all-targets -- -D warnings "$@"
        ;;
    build)
        run_cargo cargo build --release "$@"
        ;;
    install)
        run_cargo cargo build --release "$@"
        mkdir -p "${HOME}/.local/bin"
        podman run --rm \
            -v "${CARGO_TARGET_VOL}:/cargo-target:ro" \
            -v "${HOME}/.local/bin:/out:Z" \
            "$IMAGE" \
            install -m 755 /cargo-target/release/beam /out/beam
        echo "Installed ${HOME}/.local/bin/beam"
        ;;
    *)
        echo "Usage: $0 [fmt|fmt-fix|test|check|build|install]" >&2
        exit 1
        ;;
esac
