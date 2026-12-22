set windows-shell := ["pwsh", "-NoProfile", "-Command"]

[private]
default:
    @just --list

# Build the installer from the current code into dist/, to try it
installer:
    ./packaging/windows/release.ps1 -Snapshot

# Build the release installer; HEAD must be tagged with Cargo.toml's version
release:
    ./packaging/windows/release.ps1

# Build the release installer and publish it on GitHub; push the tag first
publish:
    ./packaging/windows/release.ps1 -Publish
