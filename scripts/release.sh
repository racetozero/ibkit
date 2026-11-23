#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

usage() {
  echo "Usage: scripts/release.sh <check|release> <version> [target]" >&2
  echo "Example: scripts/release.sh check 0.2.0 aarch64-apple-darwin" >&2
  exit 2
}

fail() {
  echo "Release error: $*" >&2
  exit 2
}

require_command() {
  command -v "$1" >/dev/null 2>&1 || fail "$1 is required. Install it, then run the release again."
}

mode="${1:-}"
version="${2:-}"
target="${3:-}"

case "$mode" in
  check | release) ;;
  *) usage ;;
esac

if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$ ]]; then
  fail "you gave the version '$version'. Give a Cargo SemVer value without the v prefix, such as 0.2.0"
fi

require_command cargo
require_command dist
require_command git
require_command jq

host_target="$(rustc -vV | sed -n 's/^host: //p')"
[[ -n "$host_target" ]] || fail "rustc did not report a host target"
target="${target:-$host_target}"
tag="v$version"

check_versions() {
  local cargo node py chart app
  cargo="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
  node="$(jq -r .version crates/ibkit-node/package.json)"
  py="$(sed -n 's/^version = "\(.*\)"/\1/p' crates/ibkit-py/Cargo.toml | head -1)"
  chart="$(sed -n 's/^version: //p' charts/ibkit-gateway/Chart.yaml)"
  app="$(sed -n 's/^appVersion: "\(.*\)"/\1/p' charts/ibkit-gateway/Chart.yaml)"
  for other in "$cargo" "$node" "$py" "$chart" "$app"; do
    [[ "$other" == "$version" ]] || fail "you asked for $version, but Cargo.toml has $cargo, crates/ibkit-node/package.json $node, crates/ibkit-py/Cargo.toml $py and charts/ibkit-gateway/Chart.yaml $chart (appVersion $app). Set them all to $version"
  done
}

verify_archive() {
  local archive_name checksum_name binary_path

  case "$target" in
    *-windows-*) archive_name="ibkit-cli-$target.zip" ;;
    *) archive_name="ibkit-cli-$target.tar.gz" ;;
  esac
  checksum_name="$archive_name.sha256"

  [[ -f "target/distrib/$archive_name" ]] || fail "target/distrib/$archive_name was not built"
  [[ -f "target/distrib/$checksum_name" ]] || fail "target/distrib/$checksum_name was not built"

  if command -v sha256sum >/dev/null 2>&1; then
    (cd target/distrib && sed '/^[[:space:]]*$/d' "$checksum_name" | sha256sum --check -)
  elif command -v shasum >/dev/null 2>&1; then
    (cd target/distrib && sed '/^[[:space:]]*$/d' "$checksum_name" | shasum -a 256 -c -)
  else
    fail "sha256sum or shasum is required to verify the archive"
  fi

  if [[ "$target" == "$host_target" ]]; then
    binary_path="target/$target/dist/ibkit"
    [[ "$target" == *-windows-* ]] && binary_path="$binary_path.exe"
    [[ -x "$binary_path" ]] || fail "$binary_path is not executable"
    "$binary_path" --version
  fi

  echo "Release archive is ready: target/distrib/$archive_name"
}

run_checks() {
  echo "Checking release $tag for $target"
  check_versions
  dist plan --tag="$tag"
  # The SDK crates are separate workspaces with their own lockfiles.
  for manifest in crates/ibkit-py/Cargo.toml crates/ibkit-node/Cargo.toml; do
    cargo metadata --locked --format-version 1 --manifest-path "$manifest" >/dev/null ||
      fail "the lockfile next to $manifest is stale. Run cargo update --workspace --manifest-path $manifest and commit it"
  done
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets --all-features -- -D warnings
  cargo nextest run --workspace --all-targets
  # The dry run verifies each crate against the others through a local
  # registry. Cargo treats a registry crate of the same version as
  # unchanged, so it reuses what an earlier dry run unpacked and compiled.
  # Remove the unpacked copies and build in a fresh target directory, so
  # the current sources are verified.
  find "${CARGO_HOME:-$HOME/.cargo}/registry/src" -mindepth 2 -maxdepth 2 -type d \
    -path '*/registry/src/-*' -name "ibkit*-$version" -exec rm -rf {} +
  rm -rf target/publish-check
  cargo publish --workspace --locked --dry-run --allow-dirty --target-dir target/publish-check

  dist build --allow-dirty --tag="$tag" --target="$target"

  verify_archive
}

if [[ "$mode" == "check" ]]; then
  run_checks
  exit 0
fi

branch="$(git branch --show-current)"
[[ "$branch" == "main" ]] || fail "you are on $branch. Switch to main, then run the release again"
[[ -z "$(git status --porcelain=v1)" ]] || fail "the worktree has changes. Commit or remove them first"

if git ls-remote --exit-code --tags origin "refs/tags/$tag" >/dev/null 2>&1; then
  fail "$tag already exists on origin. Release a new version, or delete the tag on origin if nothing was published from it"
else
  remote_status=$?
  [[ "$remote_status" -eq 2 ]] || fail "could not check $tag on origin"
fi

local_tag=false
if git rev-parse --quiet --verify "refs/tags/$tag" >/dev/null; then
  [[ "$(git rev-list -n 1 "$tag")" == "$(git rev-parse HEAD)" ]] ||
    fail "local $tag does not point to HEAD. Delete it with git tag -d $tag"
  local_tag=true
fi

run_checks
[[ -z "$(git status --porcelain=v1)" ]] || fail "release checks changed the worktree"

if [[ "${IBKIT_RELEASE_CONFIRM:-}" != "$tag" ]]; then
  [[ -t 0 ]] || fail "set IBKIT_RELEASE_CONFIRM=$tag for a non-interactive release"
  echo "This will push main and publish $tag."
  read -r -p "Type $tag to continue: " confirmation
  [[ "$confirmation" == "$tag" ]] || fail "release was cancelled"
fi

git push origin main
if [[ "$local_tag" == false ]]; then
  git tag -a "$tag" -m "ibkit $tag"
fi
git push origin "$tag"

echo "Published $tag. GitHub Actions will publish the packages and create the release."
