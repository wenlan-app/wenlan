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
    result = []
    for pr in open_prs:
        if pr['headRefName'].startswith(('release-please--', 'dependabot/')):
            continue
        if my_number is not None and pr['number'] >= my_number:
            continue
        shared = sorted(set(my_files) & {f['path'] for f in pr['files']})
        if shared:
            result.append((pr['number'], pr['title'], shared))
    return result


def run(*args):
    return subprocess.run(args, check=True, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE).stdout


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
            pages = run('gh', 'api', f'repos/{repo}/pulls/{args.pr}/files', '--paginate', '--slurp')
            my_files = [f['filename'] for page in json.loads(pages) for f in page]
        else:
            my_files = args.paths or run('git', 'diff', '--name-only', 'origin/main...HEAD').splitlines()
        prs = json.loads(run('gh', 'pr', 'list', '--repo', repo, '--state', 'open', '--limit', '200', '--json', 'number,title,headRefName,files'))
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
