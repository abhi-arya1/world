#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

echo "Checking src/ 800-line file limit..."
over=$(find src -name '*.rs' -exec wc -l {} + | awk '$2 != "total" && $1 > 800 { print $1, $2 }')
if [[ -n "$over" ]]; then
  echo "ERROR: Files exceeding 800 lines:"
  echo "$over"
  exit 1
fi

echo "Checking no std::env::set_var or remove_var in src/..."
if rg -n "env::(set_var|remove_var)" src/; then
  echo "ERROR: Do not mutate process environment variables in src/"
  exit 1
fi

echo "Checking tokio stays feature-minimal (no features = [\"full\"])..."
if rg -n 'tokio\s*=.*features\s*=.*"full"' Cargo.toml; then
  echo "ERROR: Do not enable tokio features = [\"full\"] in Cargo.toml; list only required features."
  exit 1
fi

echo "Checking install.sh syntax and site mirror..."
sh -n install.sh
if [[ -f site/public/install.sh ]]; then
  diff -q install.sh site/public/install.sh >/dev/null || {
    echo "ERROR: site/public/install.sh differs from install.sh" >&2
    exit 1
  }
fi
if [[ -f site/public/SKILL.md ]]; then
  diff -q skills/world/SKILL.md site/public/SKILL.md >/dev/null || {
    echo "ERROR: site/public/SKILL.md differs from skills/world/SKILL.md" >&2
    exit 1
  }
fi

echo "Running cargo test..."
cargo test --locked

echo "All guardrails passed."
