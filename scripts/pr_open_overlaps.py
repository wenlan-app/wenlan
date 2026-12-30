#!/usr/bin/env python3
"""List open pull requests that change the same files, or the same place, as this branch.

Two sessions each built a fix for the same crash on 2026-12-25 without seeing
the other's open PR. Run this before and during a fix; CI's `conclusion` job
runs it with --pr --numbers and makes the description name each older
overlapping PR. `.github/workflows/same-place.yml` runs it with --same-place and
comments once when another open PR changes the same rule of docs/ux/spec.md or
the same lines of a file; that is a warning and blocks nothing.

Usage: pr_open_overlaps.py              (files this branch changes against origin/main)
       pr_open_overlaps.py <path or rule id>...    (before any code is written, such as UX-SAVE-1)
       pr_open_overlaps.py --pr N --numbers      (older overlapping PR numbers, for CI;
                                                 the spec counts when both change the same rule)
       pr_open_overlaps.py --pr N --same-place [--comment]
Exit 2 when GitHub could not be asked; never "no overlap" on a failed lookup.
"""
import argparse
import json
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

UX_SPEC = 'docs/ux/spec.md'
# Files that many changes touch without meaning to meet there.
SHARED = re.compile(r'(^|/)(Cargo\.lock|pnpm-lock\.yaml|package-lock\.json|CHANGELOG\.md)$|/i18n/|/contracts/|generated')
MARK = '<!-- same-place:'


def overlaps(my_files, open_prs, my_number=None):
    """Other open PRs sharing a path with my_files. `files` holds plain paths."""
    result = []
    for pr in open_prs:
        if my_number is not None and pr['number'] >= my_number:
            continue
        shared = sorted(set(my_files) & set(pr['files']))
        if shared:
            result.append((pr['number'], pr['title'], shared))
    return result


def rules_changed(patch, text):
    """Ids of the spec rules whose lines `patch` adds or removes; `text` is the spec after it."""
    owner, current = [None], None
    for line in text.split('\n'):
        started = re.match(r'- \*\*(UX-[A-Z]+-\d+)\*\*', line)
        if started or line.startswith('#'):
            current = started and started[1]
        owner.append(current)
    found, at = set(), 0
    for line in patch.split('\n'):
        hunk = re.match(r'@@ -\d+(?:,\d+)? \+(\d+)', line)
        if hunk:
            at = int(hunk[1])
            continue
        if line[:1] in ('+', '-'):
            removed = re.match(r'-- \*\*(UX-[A-Z]+-\d+)\*\*', line)
            found.add(removed[1] if removed else owner[at] if at < len(owner) else None)
        at += line[:1] != '-'
    return found - {None}


def old_lines(patch):
    """For each hunk, the lines that were there before: changed ones and the three around them."""
    hunks = []
    for line in patch.split('\n'):
        if line.startswith('@@'):
            hunks.append(set())
        elif hunks and line[:1] in (' ', '-') and len(line.strip()) > 12:
            hunks[-1].add(line[1:].strip())
    return hunks


def same_place(mine, other):
    """What two PRs both change: rule ids, then files where a hunk of each covers the same lines."""
    rules = sorted(mine['rules'] & other['rules'])
    files = [path for path in sorted(mine['patches'].keys() & other['patches'].keys())
             if path != UX_SPEC and not SHARED.search(path)
             and any(len(a & b) >= 2 for a in old_lines(mine['patches'][path]) for b in old_lines(other['patches'][path]))]
    return rules + files


def run(*args):
    return subprocess.run(args, check=True, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE).stdout


def pages(path):
    return [item for page in json.loads(run('gh', 'api', path, '--paginate', '--slurp')) for item in page]


def read(repo, pr):
    """Adds what a PR changes; a renamed file counts under its old and new path."""
    changed = pages(f"repos/{repo}/pulls/{pr['number']}/files?per_page=100")
    pr['files'] = sorted({name for f in changed for name in (f['filename'], f.get('previous_filename')) if name})
    pr['patches'] = {f['filename']: f.get('patch') or '' for f in changed}
    pr['rules'] = set()
    if UX_SPEC in pr['patches']:
        text = run('gh', 'api', '-H', 'Accept: application/vnd.github.raw', f"repos/{repo}/contents/{UX_SPEC}?ref={pr['head']['sha']}")
        pr['rules'] = rules_changed(pr['patches'][UX_SPEC], text)
    return pr


def comment(repo, number, found):
    """One comment for each new meeting: PRs an earlier comment named are not named again."""
    told = ' '.join(c['body'] for c in pages(f'repos/{repo}/issues/{number}/comments?per_page=100') if c['body'].startswith(MARK))
    new = [(other, title, places) for other, title, places in found if f' {other} ' not in told]
    if not new:
        return
    marks = ' '.join(str(other) for other, _, _ in new)
    lines = [f'{MARK} {marks} -->', 'Another open pull request changes the same place:', '']
    lines += [f"- #{other}: {', '.join(f'`{place}`' for place in places[:5])}{' and more' if len(places) > 5 else ''}"
              for other, _, places in new]
    lines += ['', 'Read it before you go on, and agree with its thread who lands first or whether one change can do both. '
              'This is a warning and blocks nothing.']
    run('gh', 'api', f'repos/{repo}/issues/{number}/comments', '-f', 'body=' + '\n'.join(lines))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--pr', type=int)
    parser.add_argument('--numbers', action='store_true')
    parser.add_argument('--same-place', action='store_true')
    parser.add_argument('--comment', action='store_true')
    parser.add_argument('paths', nargs='*')
    args = parser.parse_args()
    if bool(args.pr) != (args.numbers or args.same_place) or (args.pr and args.paths) or (args.comment and not args.same_place):
        parser.error('--pr N goes with --numbers or --same-place, without paths; --comment goes with --same-place')
    try:
        repo = os.environ.get('GITHUB_REPOSITORY') or 'wenlan-app/wenlan'
        # Release and dependency PRs are opened by bots and share lock and version
        # files with most changes; naming them would say nothing.
        prs = [pr for pr in pages(f'repos/{repo}/pulls?state=open&per_page=100')
               if not pr['head']['ref'].startswith(('release-please--', 'dependabot/')) and pr['number'] != args.pr
               and (not args.numbers or pr['number'] < args.pr)]
        with ThreadPoolExecutor(8) as pool:
            prs = list(pool.map(lambda pr: read(repo, pr), prs))
        if args.pr:
            mine = read(repo, json.loads(run('gh', 'api', f'repos/{repo}/pulls/{args.pr}')))
        if args.same_place:
            found = [(pr['number'], pr['title'], places) for pr in prs if (places := same_place(mine, pr))]
            if args.comment:
                comment(repo, args.pr, found)
        else:
            my_files = mine['files'] if args.pr else args.paths or run(
                'git', 'diff', '--name-only', '--no-renames', 'origin/main...HEAD').splitlines()
            for pr in prs:
                # Most changes a person sees touch the spec: in CI only the same rule counts.
                pr['files'] = [path for path in pr['files']
                               if path != UX_SPEC or not args.pr or mine['rules'] & pr['rules']] + sorted(pr['rules'])
            found = overlaps(my_files, prs, args.pr)
        if args.numbers:
            print(','.join(str(number) for number, _, _ in found))
        elif found:
            for number, title, paths in found:
                print(f"#{number} {title}: {', '.join(paths)}")
        else:
            print('No open PR touches these files.' if not args.same_place else 'No open PR changes the same place.')
        return 0
    except (subprocess.CalledProcessError, OSError) as error:
        print(getattr(error, 'stderr', None) or str(error), file=sys.stderr, end='\n')
        return 2


if __name__ == '__main__':
    sys.exit(main())
