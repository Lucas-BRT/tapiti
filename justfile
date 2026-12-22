set shell := ["bash", "-euo", "pipefail", "-c"]

# List available recipes
default:
    @just --list

# Check Rust and Topcoat formatting
fmt:
    cargo fmt --all -- --check
    cd apps/site && topcoat fmt --check $(find src -name '*.rs')

# Format Rust and Topcoat sources
fmt-fix:
    cargo fmt --all
    cd apps/site && topcoat fmt $(find src -name '*.rs')

# Run workspace Clippy with warnings denied
clippy:
    cargo clippy --locked --workspace --all-targets -- -D warnings

# Run workspace tests via cargo-nextest
test:
    cargo nextest run --locked --workspace

# Check Fluent localizations for the site
l10n:
    topcoat l10n check --package tapiti-site

# Run all local checks (fmt, clippy, test, l10n)
check: fmt clippy test l10n

# Run the desktop app
desktop:
    cargo run --locked -p tapiti-desktop

# Run the headless CLI
cli *args:
    cargo run --locked -p tapiti-cli -- {{args}}

# Print deterministic floor hashes across sizes and layouts
cli-hash count="10":
    cargo run --locked --release -p tapiti-cli -- hash --count {{count}}

# Build the lab WebAssembly module (st | simd)
wasm mode="st":
    scripts/build-wasm.sh {{mode}}

# Build WASM and serve the site in dev mode
site: wasm
    topcoat dev -p tapiti-site

# Run generator Criterion benchmarks
bench:
    cargo bench --locked -p tapiti-core --bench generator

# Run WASM benchmark in Node
bench-wasm size="2" stages="60": (wasm "simd")
    node scripts/bench-wasm.mjs {{size}} {{stages}}

# Check walk script against core
walk-check:
    node scripts/walk-check.mjs

# Run site and lab smoke tests against a running site
smoke url="http://127.0.0.1:3000":
    node scripts/site-smoke.mjs {{url}}
    node scripts/lab-smoke.mjs {{url}}/lab

# Capture site screenshots at desktop and mobile widths
shots dir="shots" url="http://127.0.0.1:3000":
    node scripts/site-shots.mjs {{dir}} {{url}}

# Regenerate the social card (og.png) from a running site
og-card url="http://127.0.0.1:3000":
    node scripts/og-card.mjs {{url}}

# Re-bundle the Three.js subset
vendor-three:
    node scripts/vendor-three.mjs

# Check pinned toolchain and tool versions
pins:
    .github/scripts/check-pins.sh

# Time every step the app runs for a map (JSON lines): draws, phases, validation, mesh, metrics
profile *args:
    cargo run --locked --release -p tapiti-cli -- profile {{args}}
