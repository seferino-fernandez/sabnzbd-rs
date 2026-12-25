default:
    @just --list

# Full gate: everything CI checks except the PR-only duplicate check
verify:
    just hygiene
    cargo fmt --all --check
    cargo check --locked --workspace
    cargo hack check --rust-version --workspace --all-features --locked
    cargo hack check -p sabnzbd-core --feature-powerset
    cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
    just test
    just doc
    cargo deny check
    cargo shear
    just core-dependencies
    just semver-check

# Check sabnzbd-core's public API against the latest crates.io release
semver-check:
    #!/usr/bin/env bash
    set -euo pipefail
    # release-plz raises the version only after a breaking commit lands, so accept
    # breaking changes once a commit since the last release declares one.
    set --
    if tag=$(git describe --tags --abbrev=0 --match 'v*' 2>/dev/null); then
        breaking=$(git log --format=%h --extended-regexp --grep='^[a-z]+(\([^)]*\))?!: ' --grep='^BREAKING[ -]CHANGE: ' "$tag..HEAD")
        if [[ -n "$breaking" ]]; then
            set -- --release-type major
        fi
    fi
    if output=$(cargo semver-checks check-release -p sabnzbd-core --all-features "$@" 2>&1); then
        echo "$output"
        exit 0
    fi
    if [[ "$output" == *"not found in registry (crates.io)"* ]]; then
        echo "Skipping semver-check until sabnzbd-core is published on crates.io."
        exit 0
    fi
    echo "$output" >&2
    exit 1

# Compare names only, independent of the checkout path and crate versions
core-dependencies:
    cargo tree --locked -p sabnzbd-core -e normal --target x86_64-unknown-linux-gnu --prefix none | cut -d ' ' -f1 | LC_ALL=C sort -u | diff -u crates/sabnzbd-core/default-dependencies-linux-x86_64.txt -

# Spelling, TOML formatting and lint, and the ast-grep rules with their tests
hygiene:
    typos
    tombi format --check
    tombi lint --error-on-warnings
    ast-grep scan . .github
    ast-grep test

# Lint the code with Clippy, failing on any warning
lint:
    cargo clippy --locked --workspace --all-targets --all-features -- -D warnings

# Run all tests: all features, default features, core without TLS and with native TLS only, and doctests
test:
    cargo nextest run --all-targets --all-features
    cargo nextest run
    cargo nextest run -p sabnzbd-core --no-default-features --features config
    cargo nextest run -p sabnzbd-core --no-default-features --features native-tls,config
    cargo test --doc

# Build API docs, failing on rustdoc warnings
doc:
    RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features

# Generate and open the project's API documentation in a browser
docs-open:
    cargo doc --no-deps --all-features --open

# Format code with rustfmt and apply Clippy's auto-fixable suggestions
fmt:
    cargo fmt --all
    cargo clippy --all-targets --all-features --fix --allow-dirty --allow-staged

# Generate an HTML coverage report from nextest runs and open it in a browser
coverage:
    cargo llvm-cov nextest --open --html

# Run core's live tests against a disposable Docker rig
integration:
    rig/rig.sh integration

# Print a static CLI completion script (bash|elvish|fish|nushell|powershell|zsh); redirect to install
completions shell="zsh":
    cargo run --quiet -p sabnzbd-cli -- completions {{shell}}

# Print a static MCP-server completion script (bash|elvish|fish|nushell|powershell|zsh); redirect to install
completions-mcp shell="zsh":
    cargo run --quiet -p sabnzbd-mcp -- completions {{shell}}

# Generate man pages for the CLI into <dir> (created if missing; default ./man)
man dir="man":
    cargo run --quiet -p sabnzbd-cli -- man {{dir}}

# Generate man pages for the MCP server into <dir> (created if missing; default ./man)
man-mcp dir="man":
    cargo run --quiet -p sabnzbd-mcp -- man {{dir}}

# Build the project in debug mode
build:
    cargo build

# Install both the CLI and MCP server in parallel
[parallel]
install: install-cli install-mcp

# Install the sabnzbd CLI tool
install-cli:
    cargo install --path crates/sabnzbd-cli

# Install the sabnzbd MCP server
install-mcp:
    cargo install --path crates/sabnzbd-mcp

# Launch the MCP Inspector against the local sabnzbd-mcp binary
inspect *args:
    npx --yes @modelcontextprotocol/inspector cargo run --quiet -p sabnzbd-mcp -- {{args}}

# Print instructions for cutting a release via release-plz
release:
    @echo "Releases are managed by release-plz (.github/workflows/release-plz.yml):"
    @echo "  1. Merge Conventional Commits into main; release-plz opens or updates a Release PR."
    @echo "  2. Review and merge the Release PR on GitHub."
    @echo "  3. release-plz publishes crates via crates.io Trusted Publishing and creates the GitHub Release."
    @echo "  4. Publishing the GitHub Release triggers release-binaries.yml to upload binaries and update Homebrew."

# Build with cargo-audit (dependency metadata embedded), then scan the binaries for known vulnerabilities
audit:
    cargo auditable build --release
    cargo audit bin target/release/sabnzbd
    cargo audit bin target/release/sabnzbd-mcp

# Remove the target directory and all build artifacts
clean:
    cargo clean
