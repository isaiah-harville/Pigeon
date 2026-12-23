#!/bin/sh
set -eu

cd "$(dirname "$0")/../proto/directory/go"

if ! command -v go >/dev/null 2>&1; then
  echo "error: go is missing. Install Go 1.27 or newer from https://go.dev/dl/, then rerun." >&2
  exit 1
fi

unformatted="$(gofmt -l .)"
if [ -n "$unformatted" ]; then
  echo "error: run gofmt -w on: $unformatted" >&2
  exit 1
fi
go vet ./...
go test -count=1 ./...
