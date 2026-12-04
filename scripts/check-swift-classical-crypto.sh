#!/bin/sh
# Fails when tracked Swift code calls a classical CryptoKit asymmetric API
# (Curve25519, P256, P384, or P521). Pigeon is post-quantum only; see
# docs/adr/0002-post-quantum-only-asymmetric-cryptography.md.
#
# A file that must name one of these APIs goes in `allowed` below, one path per
# line, with the reason in the commit that adds it.
#
# Usage: scripts/check-swift-classical-crypto.sh
set -eu

cd "$(dirname "$0")/.."

allowed=""
pattern='(^|[^A-Za-z0-9_])(Curve25519|P256|P384|P521)\.'
failed=0

for file in $(git ls-files -- '*.swift'); do
  if printf '%s\n' "$allowed" | grep -qxF "$file"; then continue; fi
  if hits=$(grep -nE "$pattern" "$file"); then
    printf '%s\n' "$hits" | sed "s|^|error: $file:|" >&2
    failed=1
  fi
done

if [ "$failed" = 1 ]; then
  echo "error: Swift code uses a classical CryptoKit key type. Use ML-KEM-768 or ML-DSA-65 (MLKEM768, MLDSA65) instead; see docs/adr/0002." >&2
  exit 1
fi
echo "no classical CryptoKit key types in Swift"
