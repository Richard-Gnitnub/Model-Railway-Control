#!/usr/bin/env sh
set -eu

cd "$(git rev-parse --show-toplevel)"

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
python3 scripts/test_automatic_drawing.py

rustc --version
cargo --version
cargo fmt --all -- --check
cargo check --locked --all-targets --all-features
cargo clippy --locked --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --all-features
cargo test --locked --no-fail-fast
sh firmware/bd4n-pico2/test.sh
cargo build --release --locked

target_dir=${CARGO_TARGET_DIR:-target}
python3 tools/tv-display/build-data.py "$target_dir/release/model-railway-control" tests/fixtures \
    --html "$target_dir/tv-display/index.html"
