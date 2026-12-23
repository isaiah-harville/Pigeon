#!/bin/sh
set -eu

cd "$(dirname "$0")/.."

max=500
status=0
for file in $(git ls-files -- '*.yml' '*.yaml'); do
  lines=$(wc -l <"$file" | tr -d " ")
  if [ "$lines" -gt "$max" ]; then
    echo "$file:1:1: $lines lines, over the limit of $max."
    status=1
  fi
done
exit "$status"
