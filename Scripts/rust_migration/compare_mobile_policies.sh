#!/usr/bin/env bash
set -euo pipefail

arch=$1
archive=$2
compare() {
    # Keep the driver, compiler and log filter in this group's process group.
    set +m
    local policy failed=0
    for policy in "$@"; do
        if ! python3 "Scripts/rust_migration/$policy/check.py" --arch "$arch" --archive "$archive" 2>&1 |
                sed "s/^/[$policy] /"; then
            echo "[$policy] comparison failed" >&2
            failed=1
        fi
    done
    return "$failed"
}

# Actions signals the step shell first. Cancel only its active comparison groups.
set -m
# shellcheck disable=SC2329  # Invoked by the signal traps.
cancel() {
    local group
    for group in $(jobs -pr); do
        kill -TERM -- "-$group" 2>/dev/null || true
    done
    wait || true
    exit "$1"
}
trap 'cancel 130' INT
trap 'cancel 143' TERM
compare mobile-refresh mobile-connection mobile-dashboard-clock &
first=$!
compare island-reading mobile-registration mobile-follow &
second=$!

failed=0
wait "$first" || failed=1
wait "$second" || failed=1
exit "$failed"
