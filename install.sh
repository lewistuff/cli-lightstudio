#!/usr/bin/env bash
#
# Install litra-studio: build + place on PATH, create short aliases, and
# (on macOS) register the background agent that makes the light follow the webcam.
#
# Usage:
#   ./install.sh                 # install everything
#   ./install.sh --no-aliases    # skip the lon/loff/lst symlinks
#   ./install.sh --no-service    # skip the launchd background agent
#
set -euo pipefail

# Run from the project directory regardless of where the script is called from.
cd "$(dirname "$0")"

want_aliases=1
want_service=1
for arg in "$@"; do
  case "$arg" in
    --no-aliases) want_aliases=0 ;;
    --no-service) want_service=0 ;;
    -h|--help) grep '^#' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "Unknown option: $arg" >&2; exit 2 ;;
  esac
done

# Where `cargo install` places binaries (honours CARGO_INSTALL_ROOT / CARGO_HOME).
bindir="${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}/bin"
bin="$bindir/litra-studio"

# --- Preflight: check all prerequisites up front and report every problem ---
errors=()
warnings=()

# Must be run from the project directory.
[ -f Cargo.toml ] || errors+=("Cargo.toml not found — run this script from the project directory.")

# Rust toolchain.
if ! command -v cargo >/dev/null 2>&1; then
  errors+=("cargo not found — install Rust: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh")
fi

# Platform + C toolchain (needed for macOS frameworks and the hidapi C build).
if [ "$(uname)" != "Darwin" ]; then
  errors+=("This tool is macOS-only (it links CoreMediaIO); it will not build on $(uname).")
elif ! xcode-select -p >/dev/null 2>&1; then
  errors+=("Xcode Command Line Tools not installed (needed to compile hidapi) — run: xcode-select --install")
fi

# Non-fatal: will the installed commands actually be found?
case ":$PATH:" in
  *":$bindir:"*) ;;
  *) warnings+=("$bindir is not on your PATH — add it so 'litra-studio' (and lon/loff/lst) are found.") ;;
esac

if [ ${#warnings[@]} -gt 0 ]; then
  for w in "${warnings[@]}"; do echo "WARNING: $w" >&2; done
fi
if [ ${#errors[@]} -gt 0 ]; then
  echo "Cannot install — the following prerequisites are missing:" >&2
  for e in "${errors[@]}"; do echo "  - $e" >&2; done
  exit 1
fi
# --- end preflight ---

echo "==> Building and installing to $bindir"
# `cargo install` replaces the binary atomically (write + rename), so this is
# safe even if the background agent is currently running the old one.
cargo install --path . --force

if [ "$want_aliases" -eq 1 ]; then
  echo "==> Creating aliases: lon, loff, lst"
  for a in lon loff lst; do
    ln -sf "$bin" "$bindir/$a"
  done
fi

if [ "$want_service" -eq 1 ] && [ "$(uname)" = "Darwin" ]; then
  echo "==> Installing the webcam-follow background agent"
  # This unloads any previous agent and loads the new one, so it picks up the
  # freshly installed binary.
  "$bin" service install
elif [ "$want_service" -eq 1 ]; then
  echo "==> Skipping background agent (only supported on macOS)"
fi

echo
echo "Done. Installed: $bin"
if ! command -v litra-studio >/dev/null 2>&1; then
  echo "NOTE: $bindir is not on your PATH. Add it, e.g.:"
  echo "  echo 'export PATH=\"$bindir:\$PATH\"' >> ~/.zshrc"
fi
echo "Try:  litra-studio status   (or: lst)"
