#!/usr/bin/env bash
set -euo pipefail

# Resolve an existing `diffo` binary or build it from a Diffo checkout.
# Prints the absolute path to the `diffo` executable on stdout.

find_diffo_root() {
  local candidate
  for candidate in "${DIFFO_HOME:-}" "$PWD" "$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." 2>/dev/null && pwd || true)"; do
    if [[ -n "$candidate" && -f "$candidate/Cargo.toml" && -d "$candidate/crates/diffo-cli" ]]; then
      echo "$candidate"
      return 0
    fi
  done
  return 1
}

# 1. Explicit env override
if [[ -n "${DIFFO_BIN:-}" && -x "${DIFFO_BIN}" ]]; then
  echo "$DIFFO_BIN"
  exit 0
fi

# 2. Already on PATH
if command -v diffo >/dev/null 2>&1; then
  command -v diffo
  exit 0
fi

# 3. Locate Diffo checkout
ROOT="$(find_diffo_root || true)"
if [[ -z "$ROOT" ]]; then
  echo "error: diffo binary not found on PATH and no Diffo checkout detected." >&2
  echo "Set DIFFO_HOME=/path/to/Diffo or clone https://github.com/pae-labs/Diffo.git" >&2
  exit 1
fi

if [[ -x "$ROOT/target/release/diffo" ]]; then
  echo "$ROOT/target/release/diffo"
  exit 0
fi

if [[ -x "$ROOT/target/debug/diffo" ]]; then
  echo "$ROOT/target/debug/diffo"
  exit 0
fi

# 4. Build diffo-cli
for tool in cargo uv; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "error: required tool '$tool' not found on PATH." >&2
    exit 1
  fi
done

echo "Building diffo in $ROOT ..." >&2
(
  cd "$ROOT"
  uv sync --frozen >&2
  cargo build --locked -p diffo-cli >&2
)

if [[ -x "$ROOT/target/debug/diffo" ]]; then
  echo "$ROOT/target/debug/diffo"
  exit 0
fi

echo "error: build finished but $ROOT/target/debug/diffo was not produced." >&2
exit 1
