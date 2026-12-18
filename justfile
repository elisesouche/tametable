# Tametable tasks. Run `just` to list them. Needs the dev shell (direnv, or
# `nix develop`); `bin/tametable` enters it for you.

set shell := ["bash", "-euo", "pipefail", "-c"]

port := "7700"

# List the recipes.
default:
    @just --list --unsorted

# Build the UI (web/dist), installing dependencies first if needed.
web:
    [ -d web/node_modules ] || pnpm --dir web install
    pnpm --dir web build

# Build the UI, then serve it in the browser. No vault means the last one.
serve vault="" port=port: web
    #!/usr/bin/env bash
    set -euo pipefail
    url="http://127.0.0.1:{{port}}"
    vault=""
    [ -n "{{vault}}" ] && vault="$(cd "{{invocation_directory()}}" && realpath "{{vault}}")"
    open_browser() { [ -n "${NO_OPEN:-}" ] || xdg-open "$url" >/dev/null 2>&1 || true; }
    # Already running: switch its vault if asked, then just show it.
    if curl -fs "$url/api/vaults" >/dev/null 2>&1; then
      if [ -n "$vault" ]; then
        curl -fsS -X POST "$url/api/vault/open" -H 'content-type: application/json' \
          --data "$(printf '{"path":"%s"}' "$vault")" >/dev/null
      fi
      echo "Tametable already running on $url"
      open_browser
      exit 0
    fi
    cargo build --release -q -p tametable-cli
    # Open the browser once the server answers.
    (
      for _ in $(seq 1 100); do
        curl -fs "$url/api/vaults" >/dev/null 2>&1 && { open_browser; exit 0; }
        sleep 0.1
      done
    ) &
    exec target/release/tametable serve --port {{port}} ${vault:+"$vault"}

# Build and run the desktop app (Tauri window). No vault: the last one, else the UI asks (SPC v v).
desktop vault="": web
    #!/usr/bin/env bash
    set -euo pipefail
    vault=""
    [ -n "{{vault}}" ] && vault="$(cd "{{invocation_directory()}}" && realpath "{{vault}}")"
    cargo build --release --manifest-path crates/tametable-desktop/Cargo.toml
    WEBKIT_DISABLE_DMABUF_RENDERER=1 exec crates/tametable-desktop/target/release/tametable-desktop ${vault:+"$vault"}

# UI development: the Rust server (debug build) on :7700 plus Vite with hot reload.
dev vault:
    #!/usr/bin/env bash
    set -euo pipefail
    vault="$(cd "{{invocation_directory()}}" && realpath "{{vault}}")"
    [ -d web/node_modules ] || pnpm --dir web install
    trap 'kill 0' EXIT
    cargo run -q -p tametable-cli -- serve "$vault" --port 7700 &
    pnpm --dir web dev

# Rust and web tests, clippy and svelte-check.
test:
    cargo test --workspace
    cargo clippy --workspace --all-targets
    pnpm --dir web test
    pnpm --dir web check

# Format the Rust code.
fmt:
    cargo fmt --all
    cargo fmt --manifest-path crates/tametable-desktop/Cargo.toml

# Browser smoke test, on a throwaway copy of the vault (the test mutates it).
e2e vault: web
    #!/usr/bin/env bash
    set -euo pipefail
    src="$(cd "{{invocation_directory()}}" && realpath "{{vault}}")"
    copy="$(mktemp -d "$PWD/target/e2e-XXXXXX")"
    cp -r "$src/." "$copy"
    cargo build --release -q -p tametable-cli
    target/release/tametable serve "$copy" --port 7712 & server=$!
    trap 'kill $server' EXIT
    sleep 1
    chromium="$(nix build nixpkgs#chromium --no-link --print-out-paths)/bin/chromium"
    node web/e2e/smoke.mjs "$chromium" "$copy" http://127.0.0.1:7712/

# Browser test of navigation and saving, on a fresh vault under target/.
e2e-nav: web
    #!/usr/bin/env bash
    set -euo pipefail
    vault="$(mktemp -d "$PWD/target/e2e-nav-XXXXXX")"
    cargo build --release -q -p tametable-cli
    target/release/tametable init "$vault" >/dev/null
    target/release/tametable serve "$vault" --port 7714 & server=$!
    trap 'kill $server' EXIT
    sleep 1
    chromium="$(nix build nixpkgs#chromium --no-link --print-out-paths)/bin/chromium"
    node web/e2e/navigation.mjs "$chromium" "$vault" http://127.0.0.1:7714/
