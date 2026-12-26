#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Put files on a GitHub release, never replacing one that is already there.
#
#   RELEASE_TAG=v0.0.0 RELEASE_SHA=<commit> upload-release-asset.sh FILE...
#
# Each upload has a time limit, longer on each try, and is tried again. An upload normally takes under
# 40 seconds; on 0.24.3 one hung for 12 minutes and the whole release waited for it.
# A cut upload can leave an unfinished asset (state "starter") that blocks its name;
# only such a leftover is removed. A finished asset with the same name must hold the
# same bytes, or this fails.
set -euo pipefail

limit="${UPLOAD_LIMIT_SECONDS:-120}"
tries=3

for asset in "$@"; do
  name="$(basename "$asset")"
  done=0
  for ((try = 1; try <= tries + 1; try++)); do
    tag_sha="$(gh api --method GET \
      -H 'Accept: application/vnd.github+json' \
      -H 'X-GitHub-Api-Version: 2026-03-10' \
      "/repos/$GITHUB_REPOSITORY/git/ref/tags/$RELEASE_TAG" --jq '.object.sha')"
    if [[ "$tag_sha" != "$RELEASE_SHA" ]]; then
      echo "ERROR: $RELEASE_TAG moved from release SHA $RELEASE_SHA to $tag_sha." >&2
      exit 1
    fi
    found="$(gh release view "$RELEASE_TAG" --repo "$GITHUB_REPOSITORY" --json assets \
      --jq '.assets[] | [.name, .state, .apiUrl] | @tsv' | awk -F '\t' -v n="$name" '$1 == n {print $2 "\t" $3}')"
    state="${found%%$'\t'*}"
    if [[ "$state" == "starter" ]]; then
      echo "Removing the unfinished upload of $name."
      gh api --method DELETE "${found#*$'\t'}"
    elif [[ -n "$state" ]]; then
      existing="$(mktemp -d)"
      gh release download "$RELEASE_TAG" --repo "$GITHUB_REPOSITORY" --pattern "$name" --dir "$existing"
      cmp "$asset" "$existing/$name" || {
        echo "Existing release asset $name differs; refusing to clobber." >&2
        exit 1
      }
      rm -rf "$existing"
      echo "$name is on the release with identical bytes."
      done=1
      break
    fi
    # The last round only looks whether a cut upload arrived after all.
    ((try <= tries)) || break
    if timeout "$((limit * try))" gh release upload "$RELEASE_TAG" "$asset" --repo "$GITHUB_REPOSITORY"; then
      done=1
      break
    fi
    echo "Upload of $name failed or took over $((limit * try))s (try $try of $tries)."
  done
  if ((!done)); then
    echo "ERROR: could not upload $name." >&2
    exit 1
  fi
done
