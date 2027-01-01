#!/bin/sh
set -eu
sh scripts/cargo.sh build --quiet -p edit-film
exec build/cargo/debug/edit-film "$@"
