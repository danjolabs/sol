set windows-shell := ["pwsh", "-NoProfile", "-Command"]

[private]
default:
    @just --list

# Check the formatting, lint, run the tests and build, before work is handed over
check:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
    cargo test --workspace --locked
    cargo build --workspace --locked

# Build the installer from the current code into dist/, to try it
installer:
    ./packaging/windows/release.ps1 -Snapshot

# Build the release installer; HEAD must be tagged with Cargo.toml's version
release:
    ./packaging/windows/release.ps1

# Build the release installer and publish it on GitHub; push the tag first
publish:
    ./packaging/windows/release.ps1 -Publish
