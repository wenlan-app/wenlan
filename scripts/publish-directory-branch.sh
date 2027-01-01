#!/usr/bin/env bash
# Publishes tooling/plugin-directory/ as the root of its own branch.
#
# The Claude plugin directory refuses a repository whose archive is over 50 MiB
# (https://claude.com/docs/plugins/pre-submission-checklist), and main's is
# about 78 MB. The branch holds only the generated plugin, so the submission
# follows it instead of main. Each run adds one commit; history is never
# rewritten. The published plugin.json gets a version one higher than the last,
# because the directory asks for one and people get an update only when it rises.
set -euo pipefail

folder="tooling/plugin-directory"
branch="claude-plugin-directory"
remote="${1:-origin}"

manifest=".claude-plugin/plugin.json"
# The tree of $1 with its manifest's version set to $2, or taken out. Bash stops
# on no error inside $(...), so each step says it.
with_version() {
  local index blob
  index="$(mktemp -d)" || return 1
  blob="$(git show "$1:${manifest}" | jq --arg v "${2:-}" 'if $v == "" then del(.version) else .version = $v end' | git hash-object -w --stdin)" || return 1
  GIT_INDEX_FILE="${index}/index" git read-tree "$1" || return 1
  GIT_INDEX_FILE="${index}/index" git update-index --cacheinfo "100644,${blob},${manifest}" || return 1
  GIT_INDEX_FILE="${index}/index" git write-tree || return 1
  rm -rf "${index}"
}

source="$(git rev-parse "HEAD:${folder}")"
version="1.0.0"
parent="$(git ls-remote "${remote}" "refs/heads/${branch}" | cut -f1)"
if [ -n "${parent}" ]; then
  git fetch --quiet --depth=1 "${remote}" "refs/heads/${branch}"
  published="$(with_version "${parent}^{tree}")"
  wanted="$(with_version "${source}")"
  if [ "${published}" = "${wanted}" ]; then
    echo "${branch} already matches ${folder}"
    exit 0
  fi
  last="$(git show "${parent}:${manifest}" | jq -r '.version // "1.0.0"')"
  if ! [[ "${last}" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "the published version is not like 1.2.3: ${last}" >&2
    exit 1
  fi
  version="${last%.*}.$((${last##*.} + 1))"
fi
tree="$(with_version "${source}" "${version}")"
commit="$(git commit-tree "${tree}" ${parent:+-p "${parent}"} -m "Publish ${folder} from $(git rev-parse HEAD)")"
git push "${remote}" "${commit}:refs/heads/${branch}"
