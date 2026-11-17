#!/usr/bin/env bash
# Prove the repository's own safety gates bite rather than trusting that
# they are configured: a fresh clone must reject a malformed commit
# message and a staged spelling violation after `just bootstrap` alone,
# and contract verification must refuse a generated artifact nobody
# committed.
set -euo pipefail

root="$(git rev-parse --show-toplevel)"
cd "$root"

work="$(mktemp -d "${TMPDIR:-/tmp}/kanban-check-gates.XXXXXX")"
trap 'rm -rf "$work"' EXIT

# Identity for the probe clone's commit attempts; the Operator's own
# Git identity is irrelevant to what is being proved here.
export GIT_AUTHOR_NAME="Gate Probe"
export GIT_AUTHOR_EMAIL="gate-probe@example.invalid"
export GIT_COMMITTER_NAME="$GIT_AUTHOR_NAME"
export GIT_COMMITTER_EMAIL="$GIT_AUTHOR_EMAIL"

fail() {
  printf 'check-gates: %s\n' "$*" >&2
  exit 1
}

# Run a command that must fail, and prove it failed for the stated
# reason rather than by accident.
expect_failure() {
  local marker="$1" subject="$2"
  shift 2
  local output
  if output="$("$@" 2>&1)"; then
    fail "$subject was accepted:"$'\n'"$output"
  fi
  if ! grep -qF -- "$marker" <<<"$output"; then
    fail "$subject failed without \"$marker\":"$'\n'"$output"
  fi
}

# Attempt a commit in the probe clone and require a hook to refuse it
# without leaving a commit behind. The commit is allowed to be empty
# so a refusal is always the hook's, never the lack of staged changes.
expect_commit_rejected() {
  local clone="$1" marker="$2" message="$3" subject="$4"
  local before after
  before="$(git -C "$clone" rev-parse HEAD)"
  expect_failure "$marker" "$subject" \
    git -C "$clone" commit --allow-empty -m "$message"
  after="$(git -C "$clone" rev-parse HEAD)"
  [[ "$before" == "$after" ]] || fail "$subject still created a commit"
}

prove_clean_clone_enforces_hooks() {
  local clone="$work/clone"
  git clone --quiet "$root" "$clone"
  # The gate must judge the tree that is about to be committed, not the
  # last commit, so overlay the working tree onto the fresh clone.
  rsync --archive --delete \
    --exclude .git --exclude node_modules --exclude target \
    --exclude dist --exclude temp \
    "$root/" "$clone/"

  [[ -z "$(git -C "$clone" config --get core.hooksPath || true)" ]] \
    || fail "a fresh clone already pointed at a hooks directory"

  local clone_just=(just --justfile "$clone/justfile" --working-directory "$clone")

  # Bootstrap must refuse to leave a hook that cannot run.
  chmod -x "$clone/.githooks/commit-msg"
  expect_failure "not executable" "bootstrap with a hook that cannot run" \
    "${clone_just[@]}" bootstrap
  chmod +x "$clone/.githooks/commit-msg"

  # Bootstrap must refuse when the hook runner is absent, so the
  # spelling gate can never be silently skipped at commit time. The
  # curated PATH keeps just and git but hides pre-commit.
  local probe_bin="$work/bin"
  mkdir -p "$probe_bin"
  ln -s "$(command -v just)" "$probe_bin/just"
  ln -s "$(command -v git)" "$probe_bin/git"
  ln -s "$(command -v bash)" "$probe_bin/bash"
  expect_failure "pre-commit runner" "bootstrap without the hook runner" \
    env PATH="$probe_bin" "${clone_just[@]}" bootstrap

  "${clone_just[@]}" bootstrap >"$work/bootstrap.log" 2>&1 \
    || fail "just bootstrap failed:"$'\n'"$(cat "$work/bootstrap.log")"

  [[ "$(git -C "$clone" config --get core.hooksPath)" == ".githooks" ]] \
    || fail "just bootstrap left the tracked hooks disabled"

  # Clean prose in the staged file isolates the commit-message refusal.
  printf 'A clean sentence for the commit gate probe.\n' >"$clone/probe.md"
  git -C "$clone" add probe.md
  expect_commit_rejected "$clone" "commit-msg:" \
    "added a subject line that is far too long to be accepted" \
    "a malformed commit message"

  # A commit that a hook accepts must land; each accepted form differs
  # from its rejected twin only by the violation itself.
  expect_commit_accepted() {
    local clone="$1" message="$2" subject="$3"
    local before after
    before="$(git -C "$clone" rev-parse HEAD)"
    git -C "$clone" commit --allow-empty -m "$message" \
      || fail "$subject was rejected by a hook"
    after="$(git -C "$clone" rev-parse HEAD)"
    [[ "$before" != "$after" ]] || fail "$subject created no commit"
  }

  expect_commit_rejected "$clone" "attribution trailer" \
    "Record the release signer

The release log names the person who signed it.

Signed-off-by: Gate Probe <gate-probe@example.invalid>" \
    "a Signed-off-by trailer"
  expect_commit_accepted "$clone" \
    "Record the release signer

The release log names the person who signed it." \
    "the same message without the trailer"

  expect_commit_rejected "$clone" "subject names a ticket" \
    "Fix the queue stall under load (KAN-T31)" \
    "a ticket id in the subject"
  expect_commit_accepted "$clone" \
    "Fix the queue stall under load" \
    "the same subject without the ticket id"

  expect_commit_rejected "$clone" "body line 3 names a ticket" \
    "Keep the queue rule strict

The queue follows dr-lc-12 exactly." \
    "a requirement id in the body"
  expect_commit_accepted "$clone" \
    "Keep the queue rule strict

The queue follows the rule exactly." \
    "the same body without the requirement id"

  expect_commit_rejected "$clone" "body line 3 names a ticket" \
    "Fix the crash under load

Seen in #4127 on the CI runner." \
    "an issue reference in the body"
  expect_commit_accepted "$clone" \
    "Fix the crash under load

Seen on the CI runner under load." \
    "the same body without the issue reference"

  # A valid subject isolates the spelling refusal. The directive below
  # exempts this script from the spelling gate; the probe file it
  # writes carries no such exemption.
  # cspell:ignore mispelt
  printf 'A deliberately mispelt sentence.\n' >"$clone/probe.md"
  git -C "$clone" add probe.md
  expect_commit_rejected "$clone" "Unknown word" \
    "Add a commit gate probe" \
    "a staged spelling violation"
}

prove_contract_verification_rejects_untracked() {
  just verify-contracts >"$work/contracts.log" 2>&1 \
    || fail "verify-contracts rejected the committed generated set:"$'\n'"$(cat "$work/contracts.log")"

  # Adding a DTO makes generation write a schema no one has staged yet.
  # Dropping a committed schema from a copy of the index reproduces that
  # state without touching the real index or the working tree.
  local victim index
  victim="$(git ls-files -- packages/contracts/src/schemas | sed -n '1p')"
  [[ -n "$victim" ]] || fail "no committed contract schema to probe"
  index="$work/index"
  cp "$(git rev-parse --absolute-git-dir)/index" "$index"
  GIT_INDEX_FILE="$index" git rm --cached --quiet -- "$victim"
  expect_failure "untracked contract artifacts" \
    "verify-contracts with an untracked generated schema" \
    env GIT_INDEX_FILE="$index" just verify-contracts
}

# The citation check must bite on a fresh citation and hold on the
# tree as it stands, so a planted comment proves both directions.
# Each form below is planted, refused, and withdrawn in turn, so a
# comment shape the judge cannot see fails this proof rather than
# the tree.
prove_citation_check_bites() {
  local tree="$work/citation-tree"
  local judge="$root/scripts/check_tracker_citations.py"
  local domain="crates/kanban-domain/src/citation_probe.rs"

  # Plant one file, require the judge to refuse it, withdraw it, and
  # require the tree to read clean again.
  plant_and_refuse() {
    local relative="$1" content="$2" subject="$3"
    mkdir -p "$tree/$(dirname "$relative")"
    printf '%s' "$content" >"$tree/$relative"
    expect_failure "names a tracker or requirement id" "$subject" \
      python3 "$judge" "$tree"
    rm "$tree/$relative"
    python3 "$judge" "$tree" >"$work/citations-clean.log" 2>&1 \
      || fail "the citation check refused a clean tree after $subject:"$'\n'"$(cat "$work/citations-clean.log")"
  }

  plant_and_refuse "$domain" \
    $'// The queue drains in order (KAN-T31).\n' \
    "the citation check with a planted citation"

  # A trailing comment after code is judged like a leading one.
  plant_and_refuse "$domain" \
    $'fn probe() {} // drains in order (KAN-T31)\n' \
    "the citation check with a planted trailing citation"

  # A block-comment line is judged wherever its block sits.
  plant_and_refuse "$domain" \
    $'/* the queue drains\n * in order (DR-PS-13)\n */\n' \
    "the citation check with a planted block-comment citation"

  # A quote or an apostrophe inside a comment hides nothing.
  plant_and_refuse "$domain" \
    $'// the "(KAN-T31)" case\n' \
    "the citation check with a planted quoted citation"
  plant_and_refuse "scripts/citation_probe.sh" \
    $'# don\'t cite (T38), it isn\'t the reason\n' \
    "the citation check with a planted citation between apostrophes"

  # A ruling, a story, and a requirement row cited by number alone.
  plant_and_refuse "$domain" \
    $'// The graph stands (Sid ruling 3).\n' \
    "the citation check with a planted ruling citation"
  plant_and_refuse "$domain" \
    $'// The queue drains in order (US6).\n' \
    "the citation check with a planted story citation"
  plant_and_refuse "$domain" \
    $'/// Refused once closed (R05).\n' \
    "the citation check with a planted requirement-row citation"

  # A rendered key or a fixture value is product data and stays clean.
  mkdir -p "$tree/$(dirname "$domain")"
  printf '%s' $'let key = "KAN-T1"; // renders as CORE-T17\n' \
    >"$tree/$domain"
  python3 "$judge" "$tree" >"$work/citations-data.log" 2>&1 \
    || fail "the citation check refused product data:"$'\n'"$(cat "$work/citations-data.log")"
  rm "$tree/$domain"

  rm -rf "$tree"

  local live
  if ! live="$(python3 "$judge" 2>&1)"; then
    fail "the working tree carries a citation:"$'\n'"$live"
  fi
}

prove_clean_clone_enforces_hooks
prove_contract_verification_rejects_untracked
prove_citation_check_bites
