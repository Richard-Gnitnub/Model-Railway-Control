#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
set -eu

src_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
test_dir=$(mktemp -d "${TMPDIR:-/tmp}/bd4n-monitor-test.XXXXXX")
trap 'rm -rf "$test_dir"' EXIT

"${CC:-cc}" -std=c11 -Wall -Wextra -Werror -pedantic -I"$src_dir" \
    "$src_dir/monitor.c" "$src_dir/tests/monitor_test.c" -o "$test_dir/monitor-test"
"$test_dir/monitor-test"
