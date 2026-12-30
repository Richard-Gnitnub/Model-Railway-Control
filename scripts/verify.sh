#!/usr/bin/env sh
set -eu

cd "$(git rev-parse --show-toplevel)"

profile=${1-full}
case "$profile" in
    focused)
        if [ "$#" -ne 2 ]; then
            echo "Specify one Rust integration test target" >&2
            exit 2
        fi
        case "$2" in ''|*[!a-zA-Z0-9_]*) echo "Invalid test target" >&2; exit 2 ;; esac
        if ! git cat-file -e "HEAD:tests/$2.rs" 2>/dev/null; then
            echo "Unknown integration test target" >&2
            exit 2
        fi
        log=$(mktemp)
        trap 'rm -f "$log"' EXIT
        if ! cargo test --locked --test "$2" >"$log" 2>&1; then
            cat "$log" >&2
            exit 1
        fi
        cat "$log"
        if ! grep -Eq '^test result: ok\. [1-9][0-9]* passed; 0 failed; 0 ignored; 0 measured; 0 filtered out(;|$)' "$log"; then
            echo "Expected a non-empty, complete integration test target" >&2
            exit 1
        fi
        exit 0 ;;
    quick|full) [ "$#" -le 1 ] || { echo "Unexpected profile arguments" >&2; exit 2; } ;;
    *) echo "Usage: scripts/verify.sh [quick|focused TARGET|full]" >&2; exit 2 ;;
esac

for path in LICENSE README.md AGENTS.md CONTRIBUTING.md SECURITY.md THIRD_PARTY_NOTICES.md; do
    if ! size=$(git cat-file -s "HEAD:$path" 2>/dev/null) || [ "$size" -eq 0 ]; then
        printf 'Missing committed bootstrap file %s\n' "$path" >&2
        exit 1
    fi
done

expected_license_hash=3972dc9744f6499f0f9b2dbf76696f2ae7ad8af9b23dde66d6af86c9dfb36986
license_hash=$(git cat-file blob HEAD:LICENSE | sha256sum)
if [ "${license_hash%% *}" != "$expected_license_hash" ]; then
    printf 'Committed LICENSE differs from the canonical GPLv3 text\n' >&2
    exit 1
fi
empty_tree=$(git hash-object -t tree --stdin </dev/null)
git diff --check "$empty_tree" HEAD

printf 'Bootstrap checks passed for %s\n' "$(git rev-parse HEAD)"

python3 scripts/test_documentation.py
python3 scripts/test_agent_guidance.py
python3 scripts/test_backlog_report.py -v
python3 scripts/test_requirement_coverage.py -v
python3 scripts/test_automatic_drawing.py

cargo fmt --all -- --check
if [ "$profile" = quick ]; then
    python3 scripts/test_regression_report.py
    python3 scripts/test_coverage_policy.py
    python3 scripts/test_coverage_badges.py
    python3 scripts/test_pr_coverage.py
    exit 0
fi

rustc --version
cargo --version
cargo check --locked --all-targets --all-features
cargo clippy --locked --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --all-features
cargo test --locked --no-fail-fast
sh firmware/bd4n-pico2/test.sh
cargo build --release --locked

target_dir=${CARGO_TARGET_DIR:-target}
python3 tools/tv-display/build-data.py "$target_dir/release/model-railway-control" tests/fixtures \
    --html "$target_dir/tv-display/index.html"
