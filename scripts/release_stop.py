#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""The release stop: no release when a promise got worse since the last version, or its
check could not run, unless the maintainer says so (docs/RELEASING.md, "The release stop").

  python3 scripts/release_stop.py --base origin/main --version 0.0.0 [--key FILE] [--ask]

Reads the newest `product-check/release` mark (scripts/product-check.sh posts it) among
main's commits up to BASE that hold the same product, and exits 0 only when it is green
or the maintainer signed for exactly this version, commit and result. --ask prints what
such a signature must cover, for scripts/release-exception.sh.
"""

import argparse
import base64
import binascii
import json
import os
import subprocess
import sys
import tempfile

MARK = "product-check/release"
YES = "product-check/release-exception"
NOT_RUN = "the check did not run at all"
RUN_IT = "The maintainer's Mac runs it by itself during a merge hold, once main is live there; for a release branch: dev-channel.sh release-check release (docs/RELEASING.md)"


def git(*args):
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout.strip()


def same_product(path):
    """A file that changes nothing a person or an AI tool gets from Wenlan."""
    return path.startswith(("docs/", ".github/")) or ("/" not in path and path.endswith(".md")) \
        or os.path.basename(path) == "AGENTS.md"


def candidates(base):
    """Main's commits from base back, up to and including the last one that changed the product."""
    for sha in git("rev-list", "--first-parent", "--max-count=100", base).splitlines():
        yield sha
        if not all(same_product(p) for p in git("diff", "--name-only", "--no-renames", sha + "^1", sha).splitlines()):
            return


def newest(statuses, context):
    ours = [s for s in statuses if s.get("context") == context]
    return max(ours, key=lambda s: (s["created_at"], s.get("id", 0))) if ours else None


def covered(version, sha, result):
    """The exact text the maintainer signs: another version, commit or result needs a new yes."""
    return "Release Wenlan %s\nCommit %s\nResult: %s\n" % (version, sha, result)


def signed(text, signature, key):
    try:
        raw = base64.b64decode(signature, validate=True)
    except (binascii.Error, ValueError):
        return False
    with tempfile.TemporaryDirectory() as d:
        sig = os.path.join(d, "sig")
        with open(sig, "wb") as f:
            f.write(raw)
        return subprocess.run(["openssl", "dgst", "-sha256", "-verify", key, "-signature", sig],
                              input=text.encode(), capture_output=True).returncode == 0


def find(base, last, statuses_of):
    """(commit, statuses, green, result) of the newest usable mark, else base's own."""
    for sha in candidates(base):
        statuses = statuses_of(sha)
        mark = newest(statuses, MARK)
        # A mark that compares with an older version says nothing about this release.
        if mark and (mark.get("description") or "").endswith("since " + last):
            return sha, statuses, mark["state"] == "success", mark["description"]
    sha = git("rev-parse", base)
    return sha, statuses_of(sha), False, NOT_RUN


def decide(version, last, found, key):
    sha, statuses, green, result = found
    if green:
        return True, "The promises were checked on %s: %s." % (sha[:12], result)
    yes = newest(statuses, YES)
    if yes and key and signed(covered(version, sha, result), yes.get("description") or "", key):
        return True, "The maintainer signed for %s although: %s." % (version, result)
    return False, ("No release: %s (%s, compared with %s).\n%s\nOr the maintainer says yes at the Mac: "
                   "bash scripts/release-exception.sh %s" % (result, sha[:12], last, RUN_IT, version))


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[1])
    ap.add_argument("--base", required=True)
    ap.add_argument("--version")
    ap.add_argument("--is-current", metavar="SHA", help="exit 0 only if SHA holds the same product as BASE")
    ap.add_argument("--key", help="the maintainer's public key (PEM), read from main")
    ap.add_argument("--repo", default=os.environ.get("GITHUB_REPOSITORY", "wenlan-app/wenlan"))
    ap.add_argument("--ask", action="store_true")
    args = ap.parse_args(argv)
    if args.is_current:
        return 0 if args.is_current in candidates(args.base) else 1
    if not args.version:
        ap.error("--version is needed")

    def statuses_of(sha):
        out = subprocess.run(["gh", "api", "repos/%s/commits/%s/statuses?per_page=100" % (args.repo, sha)],
                             check=True, capture_output=True, text=True).stdout
        return json.loads(out)

    # The version main holds is the last one released.
    last = "v" + git("show", args.base + ":version.txt")
    found = find(args.base, last, statuses_of)
    if args.ask:
        if found[2]:
            print("nothing to sign: " + found[3], file=sys.stderr)
            return 1
        print(json.dumps({"commit": found[0], "result": found[3],
                          "text": covered(args.version, found[0], found[3])}))
        return 0
    ok, why = decide(args.version, last, found, args.key)
    print(why)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
