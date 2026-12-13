#!/usr/bin/env bash
# Run the ai-trade-plan service.
#   ./run.sh              start server (http://0.0.0.0:8080)
#   ./run.sh --test       run test suite instead
#   ./run.sh --smoke      start server, curl fixture once, stop
# Reads .env if present. No ANTHROPIC_API_KEY => rule-based plans only.
set -euo pipefail
cd "$(dirname "$0")"

[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
[ -d /opt/homebrew/opt/rustup/bin ] && export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
if ! command -v cargo >/dev/null 2>&1; then
  echo "cargo not found. Install Rust: brew install rustup && rustup-init -y && . ~/.cargo/env" >&2
  exit 1
fi

# .env fills in only variables not already set, so `ATP_MODEL=x ./run.sh` still wins.
if [ -f .env ]; then
  while IFS= read -r line || [ -n "$line" ]; do
    line="${line%%#*}"                      # strip comments
    [[ "$line" =~ ^[[:space:]]*([A-Za-z_][A-Za-z0-9_]*)=(.*)$ ]] || continue
    key="${BASH_REMATCH[1]}"; val="${BASH_REMATCH[2]}"
    val="${val%"${val##*[![:space:]]}"}"    # trim trailing spaces
    [ -z "${!key+x}" ] && export "$key=$val"
  done < .env
fi
export RUST_LOG="${RUST_LOG:-info}"   # RUST_LOG=ai_trade_plan=debug ./run.sh to log request bodies

echo ">> provider=${ATP_LLM__PROVIDER:-anthropic} model=${ATP_MODEL:-default}" >&2

case "${1:-}" in
  --test) exec cargo test ;;
  --smoke)
    cargo build
    ./target/debug/ai-trade-plan & PID=$!
    trap 'kill $PID 2>/dev/null || true' EXIT
    for _ in $(seq 1 60); do
      curl -sf -o /dev/null localhost:8080/metrics && break
      sleep 1
    done
    curl -s -X POST localhost:8080/api-orchestrator/genai/trade-plan/v1 \
      -H 'content-type: application/json' -d @fixtures/nifty_request.json
    echo
    ;;
  *) exec cargo run ${ATP_RELEASE:+--release} ;;
esac
