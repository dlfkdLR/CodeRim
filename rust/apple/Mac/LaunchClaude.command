#!/bin/sh
# Terminal needs a launchable file. Rust checks the selection and starts the CLI.
set -eu
CDPATH=
here="$(cd -P "$(/usr/bin/dirname "$0")/../MacOS" && /bin/pwd -P)"
exec "$here/coderim-desktop" --run-selected claude
