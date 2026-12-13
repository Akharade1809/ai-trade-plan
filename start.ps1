# One-command setup + run for Windows. Safe to re-run.
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
function Say($m) { Write-Host "`n==> $m" -ForegroundColor Cyan }

# 1. Rust + MSVC build tools
$env:Path += ";$env:USERPROFILE\.cargo\bin"
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
  Say "Installing Visual Studio Build Tools (needed by Rust, ~3-6 GB, accept the admin prompt)"
  winget install --id Microsoft.VisualStudio.2022.BuildTools --silent --accept-package-agreements --accept-source-agreements `
    --override "--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
  Say "Installing Rust"
  $exe = "$env:TEMP\rustup-init.exe"
  Invoke-WebRequest https://win.rustup.rs/x86_64 -OutFile $exe
  & $exe -y --profile minimal --default-toolchain stable
  $env:Path += ";$env:USERPROFILE\.cargo\bin"
}
Say "Rust ready: $(cargo --version)"

# 2. .env
if (-not (Test-Path .env)) {
  Say "Setting up AI provider"
  Write-Host "Paste a Groq API key (free: https://console.groq.com/keys), or press Enter to skip (built-in rule plans)."
  $key = Read-Host "Groq API key"
  if ($key) {
    @"
ATP_LLM__PROVIDER=openai_compatible
ATP_MODEL=openai/gpt-oss-120b
ATP_LLM__BASE_URL=https://api.groq.com/openai/v1
ATP_LLM__STRUCTURED_OUTPUT=json_object
LLM_API_KEY=$key
ATP_RULE_FALLBACK=true
RUST_LOG=info
"@ | Set-Content .env -Encoding ascii
  } else {
    "ATP_LLM__ENABLED=false`nRUST_LOG=info" | Set-Content .env -Encoding ascii
  }
}

# 3. Load .env into this process, build, run
Get-Content .env | ForEach-Object {
  if ($_ -match '^\s*([A-Za-z_][A-Za-z0-9_]*)=(.*?)\s*$') { Set-Item "env:$($Matches[1])" $Matches[2] }
}
Say "Building (first time takes a few minutes)"
cargo build --release --locked
Say "Starting server at http://localhost:8080  (Ctrl+C to stop)"
cargo run --release
