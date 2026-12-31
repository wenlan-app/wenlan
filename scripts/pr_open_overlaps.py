#!/usr/bin/env python3
"""List open pull requests that change the same files, or the same place, as this branch.

Two sessions each built a fix for the same crash on 2026-12-25 without seeing
the other's open PR. Run this before and during a fix; CI's `conclusion` job
runs it with --pr --numbers and makes the description name each older
overlapping PR. `.github/workflows/same-place.yml` runs it with --same-place and
comments once when another open PR changes the same requirement of docs/ux/spec.md or
the same lines of a file; that is a warning and blocks nothing.

Usage: pr_open_overlaps.py              (files this branch changes against origin/main)
       pr_open_overlaps.py <path or requirement id>...    (before any code is written, such as UX-SAVE-1)
       pr_open_overlaps.py --pr N --numbers      (older overlapping PR numbers, for CI;
                                                 the spec counts when both change the same requirement)
       pr_open_overlaps.py --pr N --same-place [--comment]
Exit 2 when GitHub could not be asked; never "no overlap" on a failed lookup.
"""
import argparse
import fnmatch
import json
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

OWNERS = Path(__file__).resolve().parent.parent / '.github/part-owners.txt'
UX_SPEC = 'docs/ux/spec.md'
# Files that many changes touch without meaning to meet there.
SHARED = re.compile(r'(^|/)(Cargo\.lock|pnpm-lock\.yaml|package-lock\.json|CHANGELOG\.md)$|/i18n/|/contracts/|generated')
RULE = re.compile(r'- \*\*(UX-[A-Z-]+-\d+)\*\*')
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


def owners(lines):
    """The spec requirement each line belongs to, or None."""
    result, current = [], None
    for line in lines:
        started = RULE.match(line)
        if started or line.startswith('#'):
            current = started and started[1]
        result.append(current)
    return result


def rules_changed(patch, text):
    """Ids of the spec requirements whose lines `patch` adds or removes; `text` is the spec after it."""
    new = text.split('\n')
    old, added, removed, at = [], [], [], 0
    for line in patch.split('\n'):
        hunk = re.match(r'@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))?', line)
        if hunk:
            # The lines between two hunks are the same before and after. A hunk
            # that leaves no line names the line before it.
            start = int(hunk[1]) - (hunk[2] != '0')
            old += new[at:start]
            at = start
        elif line[:1] == '-':
            removed.append(len(old))
            old.append(line[1:])
        elif line[:1] == '+':
            added.append(at)
            at += 1
        elif line[:1] == ' ':
            old.append(line[1:])
            at += 1
    before, after = owners(old), owners(new)
    return ({before[i] for i in removed} | {after[i] for i in added if i < len(after)}) - {None}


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
    """What two PRs both change: requirement ids, then files where a hunk of each covers the same lines."""
    rules = sorted(mine['rules'] & other['rules'])
    files = [path for path in sorted(mine['patches'].keys() & other['patches'].keys())
             if path != UX_SPEC and not SHARED.search(path)
             and any(len(a & b) >= 2 for a in old_lines(mine['patches'][path]) for b in old_lines(other['patches'][path]))]
    return rules + files


def spec_counts(mine, other):
    """Most changes a person sees touch the spec, so sharing it counts when both change the same
    requirement, or when GitHub shows no lines for one of them (too large, or renamed)."""
    return UX_SPEC not in other['files'] or bool(mine['rules'] & other['rules']) or not (
        mine['patches'].get(UX_SPEC) and other['patches'].get(UX_SPEC))


def owned_parts():
    """(pattern, lane) pairs of .github/part-owners.txt, in order."""
    lines = OWNERS.read_text(encoding='utf-8').splitlines() if OWNERS.exists() else []
    # A line without a lane names no owner; it must not stop the warning.
    return [tuple(line.split(None, 1)) for line in lines if len(line.split(None, 1)) == 2 and not line.startswith('#')]


def owner(place, parts):
    """The lane that owns a file or a spec requirement, or None. The last line that fits wins."""
    lanes = [lane.strip() for pattern, lane in parts
             if (place.startswith(pattern) if pattern.startswith('UX-') else fnmatch.fnmatchcase(place, pattern))]
    return lanes[-1] if lanes and lanes[-1].strip() != 'shared' else None


def run(*args):
    return subprocess.run(args, check=True, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE).stdout


def ask(*args):
    """Reads from GitHub, twice if needed: one failed answer must not fail an unrelated PR's check."""
    try:
        return run('gh', 'api', *args)
    except subprocess.CalledProcessError:
        return run('gh', 'api', *args)


def pages(path):
    return [item for page in json.loads(ask(path, '--paginate', '--slurp')) for item in page]


def read(repo, pr, spec=True):
    """Adds what a PR changes; a renamed file counts under its old and new path."""
    changed = pages(f"repos/{repo}/pulls/{pr['number']}/files?per_page=100")
    pr['files'] = sorted({name for f in changed for name in (f['filename'], f.get('previous_filename')) if name})
    pr['patches'] = {f['filename']: f.get('patch') or '' for f in changed}
    pr['rules'] = set()
    if spec and pr['patches'].get(UX_SPEC):
        gone = any(f['filename'] == UX_SPEC and f['status'] == 'removed' for f in changed)
        text = '' if gone else ask('-H', 'Accept: application/vnd.github.raw', f"repos/{repo}/contents/{UX_SPEC}?ref={pr['head']['sha']}")
        pr['rules'] = rules_changed(pr['patches'][UX_SPEC], text)
    return pr


def comment(repo, number, found):
    """One comment for each new meeting: PRs an earlier comment named are not named again."""
    told = ' '.join(c['body'] for c in pages(f'repos/{repo}/issues/{number}/comments?per_page=100') if c['body'].startswith(MARK))
    new = [(other, title, places) for other, title, places in found if f' {other} ' not in told]
    if not new:
        return
    parts = owned_parts()

    def named(place):
        lane = owner(place, parts)
        return '`' + place.replace('`', '') + '`' + (f' (owner: {lane})' if lane else '')

    marks = ' '.join(str(other) for other, _, _ in new)
    lines = [f'{MARK} {marks} -->', 'Another open pull request changes the same place:', '']
    lines += [f"- #{other}: {', '.join(named(place) for place in places[:5])}{' and more' if len(places) > 5 else ''}"
              for other, _, places in new]
    lines += ['', 'Read it before you go on, and agree with its thread who lands first or whether one change can do both. '
              'Where an owner is named, that lane decides. '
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
        mine = read(repo, json.loads(ask(f'repos/{repo}/pulls/{args.pr}'))) if args.pr else None
        with ThreadPoolExecutor(8) as pool:
            prs = list(pool.map(lambda pr: read(repo, pr, not mine or UX_SPEC in mine['files']), prs))
        if args.same_place:
            found = [(pr['number'], pr['title'], places) for pr in prs if (places := same_place(mine, pr))]
            if args.comment:
                comment(repo, args.pr, found)
        else:
            my_files = mine['files'] if args.pr else args.paths or run(
                'git', 'diff', '--name-only', '--no-renames', 'origin/main...HEAD').splitlines()
            for pr in prs:
                if args.pr and not spec_counts(mine, pr):
                    pr['files'].remove(UX_SPEC)
                pr['files'] += sorted(pr['rules'])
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
