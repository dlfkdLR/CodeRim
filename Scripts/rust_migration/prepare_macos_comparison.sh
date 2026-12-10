#!/usr/bin/env bash
set -euo pipefail

destination=${1:?comparison directory required}
if [[ -n ${EXPECTED_MACOS_ARCH:-} ]]; then
    arch=$(uname -m)
    translated=$(/usr/sbin/sysctl -in sysctl.proc_translated)
    if [[ "$arch" != "$EXPECTED_MACOS_ARCH" || "$translated" == 1 ]]; then
        echo "Expected a native $EXPECTED_MACOS_ARCH desktop, got $arch (translated=$translated)" >&2
        exit 1
    fi
fi
script_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
unpack_candidate() (
    source "$script_dir/../../Config/Release.env"
    mkdir -p "$destination"/{qa,candidate}
    cd "$destination/qa"
    gh run download "$GITHUB_RUN_ID" --repo "$GITHUB_REPOSITORY" --name "macos-migration-qa-$GITHUB_SHA" --dir .
    unset GH_TOKEN
    python3 -I "$script_dir/check_macos_package.py" --verify-archives . --version "$MARKETING_VERSION" --bundle-id "$BUNDLE_IDENTIFIER"
    ditto -x -k "CodeRim-$MARKETING_VERSION.zip" ../candidate
)
unpack_reference() (
    unset GH_TOKEN
    mkdir -p "$destination/reference"
    cd "$destination/reference"
    download=(curl --fail --location --silent --show-error --retry 2 -o reference.zip)
    "${download[@]}" https://github.com/dlfkdLR/CodeRim/releases/download/v2.1.41/CodeRim-2.1.41.zip || {
        status=$?
        [[ "$status" == 6 ]] || return "$status"
        # The release asset API serves the same pinned ZIP from a separate hostname.
        "${download[@]}" -H 'Accept: application/octet-stream' https://api.github.com/repos/dlfkdLR/CodeRim/releases/assets/793516703
    }
    echo '4ac0af13250c2517683f3dd423df612db04a496913625cfea4021b19a0d4cf78  reference.zip' | shasum -a 256 -c -
    ditto -x -k reference.zip .
)

case "${2:-both}" in
    both)
        # Both packages have their own destination and their own integrity checks.
        set -m
        cancel_packages() {
            trap '' INT TERM
            local group groups
            groups=$(jobs -pr)
            if [[ -n "$groups" ]]; then
                for group in $groups; do kill -TERM -- "-$group" 2>/dev/null || true; done
                sleep 0.25
                for group in $groups; do kill -KILL -- "-$group" 2>/dev/null || true; done
            fi
            wait || true
            exit "$1"
        }
        trap 'cancel_packages 130' INT
        trap 'cancel_packages 143' TERM
        unpack_candidate &
        candidate_pid=$!
        unpack_reference &
        reference_pid=$!
        wait "$candidate_pid" || cancel_packages "$?"
        wait "$reference_pid"
        ;;
    candidate) unpack_candidate ;;
    reference) unpack_reference ;;
    *) echo "Expected both, candidate or reference" >&2; exit 2 ;;
esac
