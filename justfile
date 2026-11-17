# Kanban whole-repository commands. Cargo owns Rust, pnpm owns the
# frontend, and just coordinates both.

set shell := ["bash", "-euo", "pipefail", "-c"]

# Where this checkout's development session keeps its data. It is never
# the installed application's data directory, and temp/ is ignored.
dev_data_dir := justfile_directory() / "temp" / "dev-data"

# List the available recipes.
default:
    @just --list

# Enable the repository hooks, then install toolchains and dependencies.
bootstrap: enable-hooks need-rust need-web
    pnpm install
    cargo fetch

# Regenerate contracts and fail when committed artifacts drift. A
# generated file that nobody staged is drift too, so it is refused
# rather than left invisible to git diff.
verify-contracts: need-rust
    #!/usr/bin/env bash
    set -euo pipefail
    cargo run --quiet -p kanban-app --bin kanban-contracts-gen
    generated=(
      packages/contracts/src/index.ts
      packages/contracts/src/client.ts
      packages/contracts/src/types.ts
      packages/contracts/src/mcp-tools.json
      packages/contracts/src/vocabulary.ts
      packages/contracts/src/schemas
    )
    git diff --check -- "${generated[@]}"
    git diff --exit-code -- "${generated[@]}"
    untracked="$(git ls-files --others --exclude-standard -- "${generated[@]}")"
    if [[ -n "$untracked" ]]; then
      echo "kanban: generation left untracked contract artifacts:" >&2
      echo "$untracked" | sed 's/^/    /' >&2
      echo "" >&2
      echo "Stage them with the change that introduced them." >&2
      echo "" >&2
      echo "Agents: commit the generated files; do not delete them to pass." >&2
      exit 1
    fi

# Debug builds of the core and the desktop app.
build: need-rust need-web
    cargo build --workspace
    pnpm -r run build

# fmt, clippy, the scratch sweep, Rust tests, contract drift, the
# repository gates, the spelling gate, the CI workflow policy, web
# lint, typecheck, and web tests.
check: need-rust need-web
    cargo fmt --all --check
    cargo clippy --workspace --all-targets -- -D warnings
    just sweep-scratch
    cargo test --workspace
    just check-shell
    just verify-contracts
    just check-gates
    just check-spelling
    just check-workflows
    just check-packaging
    just check-dev-session
    pnpm -r run lint
    pnpm -r run typecheck
    pnpm -r run test

# Remove the scratch directories a killed test run left behind: those
# named kanban-test-* that have not changed for a day, in the system
# temporary directory. Nothing else is touched.
sweep-scratch: need-rust
    cargo run --quiet -p kanban-scratch --bin sweep-scratch

# The Tauri shell workspace: fmt, clippy, and tests for the crate in
# apps/desktop/src-tauri, which is deliberately outside the root
# Cargo workspace.
check-shell: need-rust need-web
    #!/usr/bin/env bash
    set -euo pipefail
    pnpm --filter desktop run build:web
    cargo build -p kanban-fake-core --bin fake-core
    cargo fmt --manifest-path apps/desktop/src-tauri/Cargo.toml --check
    cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
    cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml

# Prove the commit hooks and contract verification reject bad input.
check-gates: need-rust need-web
    scripts/check_gates.sh

# The repository's real spelling gate: the same pinned CSpell hook the
# commit hooks run, applied to every file. Hooks only judge staged
# content, so `just check` carries the spelling gate into CI rather
# than trusting that every commit ran its hooks. The dictionary is
# checked for order first: an unsorted list gives an addition no
# obvious home, so words accrete wherever the last edit happened.
check-spelling:
    #!/usr/bin/env bash
    set -euo pipefail
    words="$(
      awk '
        /^  "words": \[$/ { inside = 1; next }
        inside && /^  \]/ { inside = 0 }
        inside { gsub(/^[[:space:]]*"|",?$/, ""); print }
      ' cspell.json
    )"
    if [[ -z "$words" ]]; then
      echo "kanban: cspell.json exposes no word list to check." >&2
      exit 1
    fi
    if [[ "$words" != "$(LC_ALL=C sort <<<"$words")" ]]; then
      echo "kanban: the cspell.json word list is out of order." >&2
      echo "" >&2
      echo "Out of place:" >&2
      diff <(printf '%s\n' "$words") <(LC_ALL=C sort <<<"$words") \
        | sed -n 's/^< /    /p' >&2
      echo "" >&2
      echo "Sort the list with LC_ALL=C ordering and commit it." >&2
      exit 1
    fi
    if ! command -v pre-commit >/dev/null 2>&1; then
      echo "kanban: pre-commit is required but was not found." >&2
      echo "" >&2
      echo "Install it with: brew install pre-commit" >&2
      echo "Then re-run just bootstrap and the failed recipe." >&2
      exit 1
    fi
    pre-commit run cspell --all-files

# Prove the CI workflow holds its least-privilege policy: pinned and
# documented actions, read-only permissions, locked installs, an
# allow-list of the expressions it may evaluate, an explicit
# persist-credentials refusal at every checkout, and no publication,
# privileged-event, or planning input. The checker judges the document
# the pinned YAML parser reads, so it needs the locked web workspace.
check-workflows: need-web
    scripts/check_workflow_policy.mjs

# Re-run the CI workflow's command matrix from a fresh checkout with
# no temp/ directory (the fresh-checkout proof). Heavy and recursive in
# `just check`, which it runs itself, so it is an on-demand audit.
check-ci-matrix:
    scripts/check_ci_matrix.sh

# Run the core and the desktop app for development. The shell starts
# the core on demand, on this checkout's own data directory, and
# quitting the window leaves it running; `just stop-core` stops it.
# Each run serves the web app on a free port of its own, so two
# checkouts can run at once: the port goes to Vite and to the shell in
# one configuration override (scripts/dev_port.py).
dev: need-rust need-web
    #!/usr/bin/env bash
    set -euo pipefail
    mkdir -p "{{dev_data_dir}}"
    export KANBAN_DEV_DATA_DIR="{{dev_data_dir}}"
    cargo build -p kanban-service -p kanban-mcp
    dev_config="$(python3 scripts/dev_port.py)"
    pnpm --filter desktop exec tauri dev --config "$dev_config"

# Stop the core this checkout's development session started: the one
# serving its own data directory, through the core's own stop request.
# No other core is touched, and no core running is not an error.
stop-core:
    python3 scripts/stop_core.py "{{dev_data_dir}}"

# Prove the development recipes keep a session to its own data
# directory and its own dev-server port, and that stop-core stops only
# the core serving that directory.
check-dev-session: need-rust
    cargo build --quiet -p kanban-fake-core --bin fake-core
    python3 -m unittest scripts.test_dev_session scripts.test_dev_port scripts.test_stop_core -v

# Personal macOS artifacts; native packaging is deliberately outside CI.
[positional-arguments]
package *args:
    python3 scripts/package.py build "$@"

check-packaging:
    python3 -m unittest scripts/test_packaging.py -v
    python3 scripts/test_package_inputs.py
    python3 scripts/test_packaging_path_dependencies.py
    python3 -m unittest scripts.test_package_smoke -v
    python3 -m unittest scripts.test_scratch_directories -v

[positional-arguments]
package-smoke *args:
    python3 scripts/package_smoke.py "$@"

check-packaging-native:
    python3 scripts/test_packaging_native.py

check-packaging-build: need-rust need-web
    python3 scripts/test_packaging_build.py

# Point this repository at the tracked hooks in .githooks. The hooks are
# never copied into .git/hooks; that directory stays Git's own.
[private]
enable-hooks:
    #!/usr/bin/env bash
    set -euo pipefail
    for hook in commit-msg pre-commit; do
      if [[ ! -x ".githooks/$hook" ]]; then
        echo "kanban: .githooks/$hook is missing or not executable." >&2
        echo "" >&2
        echo "Restore the tracked hook, then re-run just bootstrap:" >&2
        echo "    git checkout -- .githooks/$hook" >&2
        echo "    chmod +x .githooks/$hook" >&2
        echo "" >&2
        echo "Agents: repair the hook; do not disable it." >&2
        exit 1
      fi
    done
    if ! command -v pre-commit >/dev/null 2>&1; then
      echo "kanban: the pre-commit runner is required but was not found." >&2
      echo "" >&2
      echo "Install it with: brew install pre-commit" >&2
      echo "Then re-run just bootstrap." >&2
      echo "" >&2
      echo "Agents: install the runner or ask the user for help; do not" >&2
      echo "commit with the hooks disabled." >&2
      exit 1
    fi
    git config --local core.hooksPath .githooks
    configured="$(git config --get core.hooksPath || true)"
    if [[ "$configured" != ".githooks" ]]; then
      echo "kanban: core.hooksPath is \"$configured\" after configuration." >&2
      echo "" >&2
      echo "A higher-priority Git scope is overriding it. Clear it with:" >&2
      echo "    git config --worktree --unset core.hooksPath" >&2
      echo "Then re-run just bootstrap." >&2
      exit 1
    fi

# Fail loudly when the Rust toolchain or its components are missing.
[private]
need-rust:
    #!/usr/bin/env bash
    set -euo pipefail
    if ! command -v cargo >/dev/null 2>&1; then
      echo "kanban: cargo is required but was not found on PATH." >&2
      echo "" >&2
      echo "Install Rust with rustup (https://rustup.rs) or:" >&2
      echo "    brew install rust" >&2
      echo "Then re-run the failed just recipe." >&2
      echo "" >&2
      echo "Agents: install the toolchain or ask the user for help; do" >&2
      echo "not edit the justfile to skip this check." >&2
      exit 1
    fi
    for component in fmt clippy; do
      if ! cargo "$component" --version >/dev/null 2>&1; then
        echo "kanban: the cargo '$component' component is missing." >&2
        echo "" >&2
        echo "rustup users: rustup component add rust$component" >&2
        echo "Homebrew users: brew install rust" >&2
        echo "Then re-run the failed just recipe." >&2
        exit 1
      fi
    done

# Fail loudly when the frontend toolchain is missing.
[private]
need-web:
    #!/usr/bin/env bash
    set -euo pipefail
    for tool in node pnpm; do
      if ! command -v "$tool" >/dev/null 2>&1; then
        echo "kanban: $tool is required but was not found on PATH." >&2
        echo "" >&2
        echo "Install Node.js (https://nodejs.org) and pnpm with:" >&2
        echo "    corepack enable" >&2
        echo "Then re-run the failed just recipe." >&2
        echo "" >&2
        echo "Agents: install the toolchain or ask the user for help; do" >&2
        echo "not edit the justfile to skip this check." >&2
        exit 1
      fi
    done
