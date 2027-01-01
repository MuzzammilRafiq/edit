#!/bin/sh
# Create a project exactly as a user gets it, using this copy of Edit.
# Usage: npm run playground -- [NAME] [FILE...]
set -eu
repo=$(cd "$(dirname "$0")/.." && pwd)
base=${EDIT_PLAYGROUND:-$repo/playground}
bin=${EDIT_BIN:-$HOME/.local/bin}
edit=$repo/build/cargo/debug/edit

(cd "$repo" && npm run --silent build)

# Agents run `edit` by name, so put this build on the PATH.
if [ "$(readlink "$bin/edit" || true)" != "$edit" ]; then
    if [ -e "$bin/edit" ] || [ -L "$bin/edit" ]; then
        echo "$bin/edit belongs to something else. Move it or set EDIT_BIN." >&2
        exit 1
    fi
    mkdir -p "$bin"
    ln -s "$edit" "$bin/edit"
    echo "Linked $bin/edit"
fi
case ":$PATH:" in
    *":$bin:"*) ;;
    *) echo "Add $bin to your PATH so agents can run edit." >&2 ;;
esac

if [ $# -gt 0 ]; then
    name=$1
    shift
else
    n=1
    while [ -e "$base/test-$n" ]; do n=$((n + 1)); done
    name=test-$n
fi
case "$name" in
    ''|.|..|*/*) echo "Use a single project name inside the playground." >&2; exit 1 ;;
esac
# Resolve files from where the command was typed.
cd "${INIT_CWD:-$PWD}"
mkdir -p "$base"
base=$(cd "$base" && pwd -P)
# Let edit init create independent Git history inside the ignored playground.
GIT_CEILING_DIRECTORIES="$base" "$edit" init "$base/$name" "$@"
