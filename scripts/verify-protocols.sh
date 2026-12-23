#!/usr/bin/env bash
# Runs the ProVerif models in formal/ and checks every result against
# formal/properties.tsv. Then it applies each broken variant in
# formal/mutants.tsv and checks that ProVerif finds the attack. Exits non-zero
# if any property is not proved, a documented gap is no longer found, or a
# broken variant goes unnoticed.
#
# ProVerif is built once from its pinned source tarball into
# $PIGEON_TOOLS_DIR (default ~/.cache/pigeon-tools); building needs OCaml.
# Set PROVERIF to use a ProVerif 2.05 binary you already have.
#
# Usage: scripts/verify-protocols.sh [--no-mutants] [model ...]
set -euo pipefail

cd "$(dirname "$0")/.."

readonly PROVERIF_VERSION=2.05
readonly PROVERIF_SHA256=4871f53c32ab4a04669a060c4886ba5d9080496963fb980a9a62d2c429ceabc4
readonly PROVERIF_URL="https://bblanche.gitlabpages.inria.fr/proverif/proverif${PROVERIF_VERSION}.tar.gz"
readonly OUT=target/verify-protocols

mutants=true
models=()
for arg in "$@"; do
  case "$arg" in
    --no-mutants) mutants=false ;;
    -*)
      echo "usage: scripts/verify-protocols.sh [--no-mutants] [model ...]" >&2
      exit 2
      ;;
    *) models+=("$arg") ;;
  esac
done
if [[ ${#models[@]} -eq 0 ]]; then
  models=(first_contact mailbox_ownership welcome_drop group_capability invite_link identity_move attachments message_changes group_coordination sealed_sender sealed_sender_unlinkable device_list group_devices lost_admins sealed_history sealed_history_names device_approval)
fi
for model in "${models[@]}"; do
  if [[ ! -f "formal/$model.pv" ]]; then
    echo "error: formal/$model.pv does not exist. Models: $(cd formal && ls -- *.pv | sed 's/\.pv$//' | tr '\n' ' ')" >&2
    exit 2
  fi
done

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

is_pinned_proverif() {
  [[ -x "$1" ]] && "$1" -help 2>&1 | head -1 | grep -q "^Proverif $PROVERIF_VERSION\."
}

ensure_proverif() {
  if [[ -n "${PROVERIF:-}" ]]; then
    if ! is_pinned_proverif "$PROVERIF"; then
      echo "error: PROVERIF=$PROVERIF is not ProVerif $PROVERIF_VERSION. Unset PROVERIF to build the pinned version." >&2
      exit 1
    fi
    proverif=$PROVERIF
    return
  fi
  local tools="${PIGEON_TOOLS_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/pigeon-tools}"
  proverif="$tools/proverif-$PROVERIF_VERSION/proverif"
  if is_pinned_proverif "$proverif"; then
    return
  fi
  if ! command -v ocamlopt >/dev/null 2>&1; then
    echo "error: ProVerif $PROVERIF_VERSION is built from source and needs OCaml. Install it with \`brew install ocaml\` (macOS) or \`sudo apt-get install ocaml\` (Debian, Ubuntu), then rerun." >&2
    exit 1
  fi
  echo "==> Building ProVerif $PROVERIF_VERSION into $tools"
  build="$(mktemp -d)"
  trap 'rm -rf "$build"' EXIT
  curl --fail --silent --show-error --location --output "$build/proverif.tar.gz" "$PROVERIF_URL"
  local actual
  actual="$(sha256 "$build/proverif.tar.gz")"
  if [[ "$actual" != "$PROVERIF_SHA256" ]]; then
    echo "error: $PROVERIF_URL has SHA-256 $actual, expected $PROVERIF_SHA256. Do not use it; check the ProVerif site for a changed release." >&2
    exit 1
  fi
  tar -xzf "$build/proverif.tar.gz" -C "$build"
  (cd "$build/proverif$PROVERIF_VERSION" && ./build -nointeract >"$build/build.log" 2>&1) || {
    tail -20 "$build/build.log" >&2
    echo "error: building ProVerif $PROVERIF_VERSION failed; the log tail is above." >&2
    exit 1
  }
  mkdir -p "$(dirname "$proverif")"
  cp "$build/proverif$PROVERIF_VERSION/proverif" "$proverif"
}

# Prints the ProVerif result (true, false, or unproved) of the one query whose
# RESULT line starts with $2 in log $1. ProVerif never calls diff-equivalence
# false, because a biprocess trace need not break observational equivalence.
# An equivalence query with a reconstructed trace counts as false here: the
# trace shows the two sides diverge, which is what a mutant must show.
query_result() {
  local log="$1" prefix="$2" lines
  lines="$(awk -v p="RESULT $prefix" 'index($0, p) == 1' "$log")"
  if [[ "$(printf '%s' "$lines" | grep -c '^RESULT')" -ne 1 ]]; then
    echo "missing"
    return
  fi
  case "$lines" in
    *" is true.") echo true ;;
    *" is false.") echo false ;;
    "RESULT Observational equivalence cannot be proved.")
      if grep -q '^A trace has been found\.$' "$log"; then echo false; else echo unproved; fi
      ;;
    *) echo unproved ;;
  esac
}

# Prints every row of formal/properties.tsv for model $1 as "name kind prefix".
properties_of() {
  grep -v '^#' formal/properties.tsv | awk -F'\t' -v model="$1" '$1 == model { print $2 "\t" $3 "\t" $4 }'
}

# Every Pigeon domain string must not be a prefix of another, because the
# models treat each domain-separated message as its own constructor.
check_domain_strings() {
  local domains
  domains="$(grep -rhoE '"pigeon[./][A-Za-z0-9._/-]*[./]v[0-9]+' \
    --include='*.rs' --include='*.swift' \
    --exclude-dir=tests --exclude-dir='*Tests' --exclude-dir=target \
    crates apps/ios sdks/swift | tr -d '"' | sort -u)"
  local clash
  clash="$(printf '%s\n' "$domains" | awk '{ d[NR] = $0 } END {
    for (i = 1; i <= NR; i++) for (j = 1; j <= NR; j++)
      if (i != j && index(d[j], d[i]) == 1) print d[i] " is a prefix of " d[j] }')"
  if [[ -n "$clash" ]]; then
    echo "FAIL domain strings: $clash. Rename one so no domain string starts with another." >&2
    return 1
  fi
  echo "ok   domain strings: $(printf '%s\n' "$domains" | wc -l | tr -d ' ') distinct, none a prefix of another"
}

ensure_proverif
mkdir -p "$OUT/mutants"
failures=0
check_domain_strings || failures=$((failures + 1))

for model in "${models[@]}"; do
  log="$OUT/$model.log"
  start=$SECONDS
  "$proverif" "formal/$model.pv" >"$log" 2>&1 || {
    echo "FAIL $model: ProVerif exited with an error; see $log" >&2
    failures=$((failures + 1))
    continue
  }
  echo "==> $model ($((SECONDS - start))s, log: $log)"
  while IFS=$'\t' read -r name kind prefix; do
    result="$(query_result "$log" "$prefix")"
    case "$kind:$result" in
      property:true) echo "ok   $name: holds" ;;
      gap:false) echo "ok   $name: attack found, as documented" ;;
      sanity:false) echo "ok   $name: reachable" ;;
      *)
        echo "FAIL $name: expected $kind, ProVerif says $result; see $log" >&2
        failures=$((failures + 1))
        ;;
    esac
  done < <(properties_of "$model")
done

if [[ "$mutants" == true ]]; then
  while IFS=$'\t' read -r name model must_fail find replace; do
    [[ " ${models[*]} " == *" $model "* ]] || continue
    mutant="$OUT/mutants/$name.pv"
    count="$(FIND="$find" perl -0ne 'my $n = () = /\Q$ENV{FIND}\E/g; print $n' "formal/$model.pv")"
    if [[ "$count" -ne 1 ]]; then
      echo "FAIL mutant $name: its text occurs $count times in formal/$model.pv, expected once. Update formal/mutants.tsv to match the model." >&2
      failures=$((failures + 1))
      continue
    fi
    FIND="$find" REPLACE="$replace" perl -0pe 's/\Q$ENV{FIND}\E/$ENV{REPLACE}/' "formal/$model.pv" >"$mutant"
    log="$OUT/mutants/$name.log"
    "$proverif" "$mutant" >"$log" 2>&1 || {
      echo "FAIL mutant $name: ProVerif exited with an error; see $log" >&2
      failures=$((failures + 1))
      continue
    }
    IFS=',' read -r -a expected <<<"$must_fail"
    for property in "${expected[@]}"; do
      prefix="$(properties_of "$model" | awk -F'\t' -v p="$property" '$1 == p { print $3 }')"
      result="$(query_result "$log" "$prefix")"
      if [[ "$result" == false ]]; then
        echo "ok   mutant $name breaks $property"
      else
        echo "FAIL mutant $name: expected ProVerif to falsify $property, it says $result; see $log" >&2
        failures=$((failures + 1))
      fi
    done
  done < <(grep -v '^#' formal/mutants.tsv)
fi

if [[ "$failures" -ne 0 ]]; then
  echo "verify-protocols: $failures failure(s)" >&2
  exit 1
fi
echo "verify-protocols: all checks passed"
