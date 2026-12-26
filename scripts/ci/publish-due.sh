#!/usr/bin/env bash
# For the "publish" workflow: is there something to publish? Prints due=true or due=false, and why on the error output.
# Asked for by a person: always. After a push: only the merge of a pull request into that branch, and only when its version has no tag yet.
# Another commit pushed straight to the branch publishes nothing: what is published gets installed on the master the night after.
# Pushing by hand the head of an open pull request makes GitHub call it merged: only protecting the branch closes that.
# Reads GITHUB_EVENT_NAME, GITHUB_REPOSITORY, GITHUB_REF_NAME and GITHUB_SHA; run from a checkout of that commit.
set -euo pipefail
cd "$(dirname "$0")/../.."
answer() { echo "due=$1"; echo "$2" >&2; exit 0; }

[ "$GITHUB_EVENT_NAME" != workflow_dispatch ] || answer true "asked for by a person"
version="$(sed -n 's/^version = "\([0-9]*\.[0-9]*\.[0-9]*\)"$/\1/p' Cargo.toml | sed -n 1p)"
[ -n "$version" ] || { echo "no version in Cargo.toml" >&2; exit 1; }
# a question that fails stops here: it is not an absent tag
tag="$(git ls-remote --tags origin "refs/tags/v$version")"
[ -z "$tag" ] || answer false "$version is already published"
merges="$(gh api "repos/$GITHUB_REPOSITORY/commits/$GITHUB_SHA/pulls" --jq "[.[] | select(.merged_at != null and .merge_commit_sha == \"$GITHUB_SHA\" and .base.ref == \"$GITHUB_REF_NAME\")] | length")"
[ "$merges" != 0 ] || answer false "$version was not merged from a pull request: Actions → publish → Run workflow publishes it"
answer true "$version, merged and not published yet"
