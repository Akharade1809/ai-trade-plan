#!/usr/bin/env bash
# One-command setup + run for macOS / Linux. Safe to re-run.
#   ./start.sh
# Installs anything missing (compiler tools, Rust), creates .env, builds, starts the server.
set -euo pipefail
cd "$(dirname "$0")"

say() { printf '\n\033[1;36m==> %s\033[0m\n' "$*"; }
die() { printf '\n\033[1;31mERROR: %s\033[0m\n' "$*" >&2; exit 1; }

OS="$(uname -s)"

# ---- 1. C compiler / linker (Rust needs one) --------------------------------
if ! command -v cc >/dev/null 2>&1; then
  case "$OS" in
    Darwin)
      say "Installing Apple command line tools (a popup will appear: click Install, wait to finish)"
      xcode-select --install >/dev/null 2>&1 || true
      until command -v cc >/dev/null 2>&1; do sleep 5; done
      ;;
    Linux)
      say "Installing compiler tools (may ask for your password)"
      if   command -v apt-get >/dev/null; then sudo apt-get update && sudo apt-get install -y build-essential curl ca-certificates
      elif command -v dnf     >/dev/null; then sudo dnf install -y gcc make curl ca-certificates
      elif command -v pacman  >/dev/null; then sudo pacman -Sy --noconfirm base-devel curl
      else die "No compiler found. Install gcc, then re-run ./start.sh"; fi
      ;;
    *) die "Unsupported OS: $OS. On Windows double-click start.bat instead." ;;
  esac
fi
command -v curl >/dev/null 2>&1 || die "curl is missing. Install curl, then re-run."

# ---- 2. Rust ---------------------------------------------------------------
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
if ! command -v cargo >/dev/null 2>&1; then
  say "Installing Rust (one time, ~1 minute)"
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
  . "$HOME/.cargo/env"
fi
say "Rust ready: $(cargo --version)"

# ---- 3. .env (LLM settings) --------------------------------------------------
if [ ! -f .env ]; then
  say "Setting up AI provider"
  echo "The app can make plans with an AI model (Groq, free key from https://console.groq.com/keys)."
  echo "Paste the Groq key, or just press Enter to skip (the app then uses built-in rule-based plans)."
  read -r -p "Groq API key: " KEY || KEY=""
  if [ -n "$KEY" ]; then
    cat > .env <<ENV
ATP_LLM__PROVIDER=openai_compatible
ATP_MODEL=openai/gpt-oss-120b
ATP_LLM__BASE_URL=https://api.groq.com/openai/v1
ATP_LLM__STRUCTURED_OUTPUT=json_object
LLM_API_KEY=$KEY
ATP_RULE_FALLBACK=true
RUST_LOG=info
ENV
  else
    printf 'ATP_LLM__ENABLED=false\nRUST_LOG=info\n' > .env
  fi
fi

# ---- 4. Build + run ----------------------------------------------------------
say "Building (first time takes a few minutes, please wait)"
cargo build --release --locked 2>&1 | tail -n 3 || die "Build failed."

say "Starting server at http://localhost:8080  (press Ctrl+C to stop)"
echo "Try it from a second terminal:"
echo "  curl -s -X POST localhost:8080/api-orchestrator/genai/trade-plan/v1 -H 'content-type: application/json' -d @fixtures/nifty_request.json"
echo
ATP_RELEASE=1 exec ./run.sh
