#!/usr/bin/env python3
"""List open pull requests that change the same files as this branch.

Two sessions each built a fix for the same crash on 2026-12-25 without seeing
the other's open PR. Run this before and during a fix; CI's `conclusion` job
runs it with --pr and makes the description name each older overlapping PR.

Usage: pr_open_overlaps.py              (files this branch changes against origin/main)
       pr_open_overlaps.py <path>...    (these files, before any code is written)
       pr_open_overlaps.py --pr N --numbers   (older overlapping PR numbers, for CI)
Exit 2 when GitHub could not be asked; never "no overlap" on a failed lookup.
"""
import argparse
import json
import os
import subprocess
import sys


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


def run(*args):
    return subprocess.run(args, check=True, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE).stdout


def pr_files(repo, number):
    """Every path a PR changes; a renamed file counts under its old and new path."""
    pages = json.loads(run('gh', 'api', f'repos/{repo}/pulls/{number}/files', '--paginate', '--slurp'))
    return sorted({name for page in pages for f in page for name in (f['filename'], f.get('previous_filename')) if name})


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--pr', type=int)
    parser.add_argument('--numbers', action='store_true')
    parser.add_argument('paths', nargs='*')
    args = parser.parse_args()
    if bool(args.pr) != args.numbers or (args.pr and args.paths):
        parser.error('--pr N and --numbers must be used together without paths')
    try:
        repo = os.environ.get('GITHUB_REPOSITORY') or run('gh', 'repo', 'view', '--json', 'nameWithOwner', '--jq', '.nameWithOwner').strip()
        if args.pr:
            my_files = pr_files(repo, args.pr)
        else:
            my_files = args.paths or run('git', 'diff', '--name-only', 'origin/main...HEAD').splitlines()
        listed = json.loads(run('gh', 'pr', 'list', '--repo', repo, '--state', 'open', '--limit', '1000', '--json', 'number,title,headRefName,files'))
        # Release and dependency PRs are opened by bots and share lock and version
        # files with most changes; naming them would say nothing.
        mine = None if args.pr else run('git', 'rev-parse', '--abbrev-ref', 'HEAD').strip()
        prs = [pr for pr in listed
               if not pr['headRefName'].startswith(('release-please--', 'dependabot/'))
               and pr['headRefName'] != mine
               and pr['number'] != args.pr and (args.pr is None or pr['number'] < args.pr)]
        for pr in prs:
            # The list gives 100 files at most and only a renamed file's new path;
            # ask for the full list only where that could hide a shared file.
            partial = len(pr['files']) >= 100 or any(f.get('changeType') in ('RENAMED', 'COPIED') for f in pr['files'])
            pr['files'] = pr_files(repo, pr['number']) if partial else [f['path'] for f in pr['files']]
        found = overlaps(my_files, prs, args.pr)
        if args.numbers:
            print(','.join(str(number) for number, _, _ in found))
        elif found:
            for number, title, paths in found:
                print(f"#{number} {title}: {', '.join(paths)}")
        else:
            print('No open PR touches these files.')
        return 0
    except (subprocess.CalledProcessError, OSError) as error:
        print(getattr(error, 'stderr', None) or str(error), file=sys.stderr, end='\n')
        return 2


if __name__ == '__main__':
    sys.exit(main())
