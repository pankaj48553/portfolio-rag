#!/usr/bin/env bash
#
# Lightweight load test for the /chat endpoint.
#
# Requires: curl, jq, awk, bc (or awk for math).
# Usage: BASE_URL=http://127.0.0.1:8080 ./scripts/load_test.sh [concurrency] [total]
#
# Concurrency defaults to 10, total to 100. Results are printed as a short
# summary; per-request details go to stderr.

set -euo pipefail

BASE_URL="${BASE_URL:-http://127.0.0.1:8080}"
CONCURRENCY="${1:-10}"
TOTAL="${2:-100}"
QUESTION="${3:-What is Pankaj's primary stack?}"

if ! command -v curl >/dev/null 2>&1; then
  echo "curl is required" >&2
  exit 1
fi

start_ms() { awk -v s="$(date +%s%N)" 'BEGIN{printf "%.0f", s/1000000}'; }

launch() {
  local i="$1"
  local start
  start=$(start_ms)
  local code
  code=$(curl -s -o /tmp/load_resp.json -w "%{http_code}" \
    -X POST "${BASE_URL}/api/v1/chat" \
    -H "Content-Type: application/json" \
    -d "{\"question\":\"${QUESTION}\"}" 2>/dev/null || echo "000")
  local end
  end=$(start_ms)
  printf "%s %s %s\n" "$code" "$((end - start))" "$i"
}

export -f start_ms launch
export BASE_URL QUESTION

seq 1 "$TOTAL" \
  | xargs -P "$CONCURRENCY" -I {} bash -c 'launch "$@"' _ {}
