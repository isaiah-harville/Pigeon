#!/usr/bin/env bash
set -euo pipefail

PORT="${1:-8000}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PUBLIC_DIR="$ROOT/public"
DOCC_HOSTING_BASE_PATH="${DOCC_HOSTING_BASE_PATH:-api}"

cd "$ROOT"

echo "Building Zensical site..."
uv run --group docs zensical build --strict

for crate in pigeon-core pigeon-mesh pigeon-relay; do
  echo "Building $crate rustdoc..."
  doc_target="${TMPDIR:-/tmp}/$crate-docs"
  rm -rf "$doc_target" "$PUBLIC_DIR/api/$crate"
  cargo doc \
    --manifest-path "crates/$crate/Cargo.toml" \
    --no-deps \
    --document-private-items \
    --target-dir "$doc_target"
  mkdir -p "$PUBLIC_DIR/api/$crate"
  cp -R "$doc_target/doc" "$PUBLIC_DIR/api/$crate/doc"
done

cat <<EOF

Docs are ready:
  http://localhost:$PORT/

API docs:
  http://localhost:$PORT/api/pigeon-core/doc/pigeon_core/
  http://localhost:$PORT/api/pigeon-mesh/doc/pigeon_mesh/
  http://localhost:$PORT/api/pigeon-relay/doc/pigeon_relay/

Press Ctrl-C to stop the server.
EOF

cd "$PUBLIC_DIR"
uv run -m http.server "$PORT"
