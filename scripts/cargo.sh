#!/bin/sh
# Support rustup installs that haven't been added to the user's shell profile.
if ! command -v cargo >/dev/null && [ -f "$HOME/.cargo/env" ]; then
    . "$HOME/.cargo/env"
fi
exec cargo "$@"
