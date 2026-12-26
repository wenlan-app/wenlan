#!/usr/bin/env bash
# Publishes tooling/plugin-directory/ as the root of its own branch.
#
# The Claude plugin directory refuses a repository whose archive is over 50 MiB
# (https://claude.com/docs/plugins/pre-submission-checklist), and main's is
# about 78 MB. The branch holds only the generated plugin, so the submission
# follows it instead of main. Each run adds one commit; history is never
# rewritten.
set -euo pipefail

folder="tooling/plugin-directory"
branch="claude-plugin-directory"
remote="${1:-origin}"

tree="$(git rev-parse "HEAD:${folder}")"
parent="$(git ls-remote "${remote}" "refs/heads/${branch}" | cut -f1)"
if [ -n "${parent}" ]; then
  git fetch --quiet --depth=1 "${remote}" "refs/heads/${branch}"
  if [ "$(git rev-parse "${parent}^{tree}")" = "${tree}" ]; then
    echo "${branch} already matches ${folder}"
    exit 0
  fi
fi
commit="$(git commit-tree "${tree}" ${parent:+-p "${parent}"} -m "Publish ${folder} from $(git rev-parse HEAD)")"
git push "${remote}" "${commit}:refs/heads/${branch}"
