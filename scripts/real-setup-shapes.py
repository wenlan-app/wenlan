#!/usr/bin/env python3
"""Report only allowlisted structural facts about an AI-tool home.

A path whose real location is outside the given home (a link that points
elsewhere) is reported as `link-outside` and never opened or walked.
"""
import argparse
import os
from pathlib import Path
import re
import stat
import sys
from collections import defaultdict

KEYS = set('name version description argument-hint allowed-tools homepage repository author license user-invocable metadata model tools disable-model-invocation context agent hooks when_to_use compatibility'.split())
EXTS = set('md txt json yaml yml toml py sh js ts mjs cjs html css png jpg jpeg gif svg webp mp3 mp4 wav pdf tgz gz zip pyc log map lock csv xml rs go rb bash zsh ps1 bat cmd sql ini conf cfg rtf doc docx xls xlsx ppt pptx webm mov jpeg ico ttf woff woff2 wasm c h cpp java kt swift ipynb'.split())
TOOLS = [
    ('claude', '.claude/CLAUDE.md', ['.claude/skills']),
    ('codex', '.codex/AGENTS.md', ['.codex/skills']),
    ('shared', '.agents/AGENTS.md', ['.agents/skills']),
    ('copilot', '.copilot/copilot-instructions.md', ['.copilot/skills']),
    ('gemini', '.gemini/GEMINI.md', ['.gemini/skills']),
    ('cursor', '.cursor/rules/wenlan.mdc', ['.cursor/rules', '.cursor/skills', '.cursor/skills-cursor']),
    ('muse', '.config/muse/AGENTS.md', ['.config/muse/skills']),
    ('wenlan', None, ['.wenlan/skills']),
]
# All output comes from templates and prevalidated values, never paths or input text.
def emit(template, *values):
    for value in values:
        if isinstance(value, int):
            continue
        if not isinstance(value, str) or value not in SAFE:
            raise ValueError('unsafe output value')
    print(template.format(*values))

SAFE = KEYS | EXTS | {t[0] for t in TOOLS} | set('plain link dead-link missing unreadable dir file link-dir link-file link-outside yes no inline block-folded block-literal quoted empty other truncated complete'.split())

HOME_REAL = None

def outside(path):
    real = os.path.realpath(path)
    return HOME_REAL is not None and real != HOME_REAL and not real.startswith(HOME_REAL + os.sep)

def kind(path):
    try:
        mode = path.lstat().st_mode
        if stat.S_ISLNK(mode):
            try:
                target = path.stat().st_mode
            except FileNotFoundError:
                return 'dead-link'
            if outside(path):
                return 'link-outside'
            if stat.S_ISDIR(target):
                return 'link-dir'
            return 'link-file' if stat.S_ISREG(target) else 'unreadable'
        if outside(path):
            return 'link-outside'
        if stat.S_ISDIR(mode):
            return 'dir'
        if stat.S_ISREG(mode):
            return 'file'
        return 'unreadable'
    except FileNotFoundError:
        return 'missing'
    except OSError:
        return 'unreadable'

def rule(path):
    k = kind(path)
    if k in ('file', 'link-file'):
        try:
            data = path.read_bytes()
            text = data.decode('utf-8', errors='replace')
            lines = text.splitlines()
            headings = [sum(bool(re.match(r'^#{%d}(?:\s|$)' % i, line)) for line in lines) for i in range(1, 7)]
            run = longest = 0
            for line in lines:
                run = run + 1 if not line.strip() else 0
                longest = max(longest, run)
            return ('link' if k == 'link-file' else 'plain', len(data), len(lines), *headings,
                    sum(line.startswith('@') for line in lines), max(map(len, lines), default=0), longest,
                    int(b'\r\n' in data), sum(ord(c) > 127 for c in text), text.count('<!--'), int(data.endswith(b'\n')))
        except OSError:
            k = 'unreadable'
    return (k if k in ('missing', 'dead-link', 'link-outside', 'unreadable') else 'unreadable',) + (0,) * 15

def front(data):
    text = data.decode('utf-8', errors='replace')
    lines = text.splitlines()
    if not lines or lines[0].strip() != '---':
        return (0, [], 0, 'missing', 0)
    try:
        end = next(i for i in range(1, len(lines)) if lines[i].strip() in ('---', '...'))
    except StopIteration:
        return (0, [], 0, 'missing', 0)
    keys, other, desc, length = set(), 0, 'missing', 0
    for i in range(1, end):
        match = re.match(r'^([^\s:#][^:]*):(?:\s|$)(.*)$', lines[i])
        if not match:
            continue
        key, value = match.group(1), match.group(2).strip()
        if key in KEYS:
            keys.add(key)
        else:
            other += 1
        if key == 'description':
            if value in ('>', '>-', '>+', '|', '|-', '|+'):
                desc = 'block-folded' if value[0] == '>' else 'block-literal'
                parts = []
                for line in lines[i + 1:end]:
                    if line and not line[0].isspace():
                        break
                    parts.append(line.strip())
                length = len((' ' if value[0] == '>' else '\n').join(parts).strip())
            elif not value:
                desc, length = 'empty', 0
            elif value[0] in "\"'":
                desc, length = 'quoted', len(value[1:-1] if value.endswith(value[0]) else value[1:])
            else:
                desc, length = 'inline', len(value)
    return (1, sorted(keys), other, desc, length)

def entry(path):
    k = kind(path)
    files = size = largest = depth = executable = links = dead = empty = other = 0
    extensions = set()
    truncated = False
    unreadable = False
    stack = [(path, 0)]
    while stack:
        p, level = stack.pop()
        pk = kind(p)
        if p != path and pk in ('link-dir', 'link-file', 'dead-link'):
            links += 1
            dead += pk == 'dead-link'
            continue
        if pk in ('dir', 'link-dir'):
            try:
                children = list(p.iterdir())
                empty += not children
                # Ordering is irrelevant except when the cap is reached. Sort by
                # names internally, but never emit them.
                stack.extend((child, level + 1) for child in sorted(children, reverse=True))
            except OSError:
                unreadable = True
        elif pk in ('file', 'link-file'):
            if files == 20000:
                truncated = True
                break
            try:
                st = p.stat()
                files += 1
                size += st.st_size
                largest = max(largest, st.st_size)
                depth = max(depth, level)
                executable += bool(st.st_mode & 0o111)
                ext = p.suffix[1:].lower()
                if ext:
                    if ext in EXTS and len(ext) <= 8:
                        extensions.add(ext)
                    else:
                        other += 1
            except OSError:
                unreadable = True
        elif pk == 'unreadable':
            unreadable = True
    skill = path / 'SKILL.md'
    sk = kind(skill) if k in ('dir', 'link-dir') else 'missing'
    data = None
    if sk in ('file', 'link-file'):
        try:
            data = skill.read_bytes()
        except OSError:
            unreadable = True
    fm = front(data) if data is not None else (0, [], 0, 'missing', 0)
    return (k, int(path.name.startswith('.')), files, size, largest, depth, executable, links, dead,
            empty, int(data is not None), len(data or b''), int(sk == 'link-file'), int(unreadable),
            'truncated' if truncated else 'complete', sorted(extensions), other, fm, data)

def show_rule(r):
    emit('rule kind={} bytes={} lines={} headings-1={} headings-2={} headings-3={} headings-4={} headings-5={} headings-6={} at-lines={} longest-line={} blank-run={} crlf={} non-ascii={} comments={} newline={}', *r)

def scan_folder(path, tool, duplicates):
    k = kind(path)
    if k in ('dir', 'link-dir'):
        try:
            paths = list(path.iterdir())
        except OSError:
            k, paths = 'unreadable', []
    else:
        paths = []
    emit('folder kind={}', 'link' if k in ('link-dir', 'link-file') else k)
    entries = [(entry(p), p.name) for p in paths]
    for row, name in entries:
        if row[0] in ('dir', 'link-dir'):
            duplicates[name].append((tool, row[-1]))
    entries.sort(key=lambda item: item[0][:-1])
    for index, (r, _) in enumerate(entries, 1):
        emit('entry #{} kind={} dot={} files={} bytes={} largest={} depth={} executable={} links={} dead-links={} empty-dirs={} skill={} skill-bytes={} skill-link={} unreadable={} {}', index, *r[:15])
        for ext in r[15][:20]:
            emit('extension {}', ext)
        emit('extensions +{} more other={}', max(0, len(r[15]) - 20), r[16])
        fm = r[17]
        emit('front-matter={} description={} description-length={} other-keys={}', fm[0], fm[3], fm[4], fm[2])
        for key in fm[1]:
            emit('key {}', key)
    dirs = [r for r, _ in entries if r[0] in ('dir', 'link-dir')]
    emit('summary entries={} dirs-with-skill={} dirs-without-skill={} loose={} dot-folders={} dead-links={}', len(entries), sum(r[10] for r in dirs), sum(not r[10] for r in dirs), len(entries) - len(dirs), sum(r[1] for r in dirs), sum(r[0] == 'dead-link' for r, _ in entries))
    emit('skill-file-links={}', sum(r[12] for r, _ in entries))

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('home', nargs='?')
    parser.add_argument('--allow-real-home', action='store_true')
    args = parser.parse_args()
    if args.home is None:
        root = Path(os.environ.get('WENLAN_REAL_COPY_ROOT', str(Path.home() / 'wenlan-real-copy')))
        try:
            copies = [p for p in root.iterdir() if (p / 'ai-tools/home').is_dir()]
            home = max(copies, key=lambda p: (p.stat().st_mtime_ns, p.name)) / 'ai-tools/home'
        except (OSError, ValueError):
            print('Run real-data-copy.sh first.', file=sys.stderr)
            return 2
    else:
        home = Path(args.home)
    try:
        real_home = os.path.samefile(home, Path.home())
    except OSError:
        real_home = False
    if not args.allow_real_home and real_home:
        print('Refusing real HOME; use --allow-real-home to override.', file=sys.stderr)
        return 2
    global HOME_REAL
    HOME_REAL = os.path.realpath(home)
    duplicates = defaultdict(list)
    for tool, rule_path, folders in TOOLS:
        emit('tool {}', tool)
        if rule_path:
            show_rule(rule(home / rule_path))
        else:
            rules = home / '.wenlan/rules'
            try:
                rows = [rule(p) for p in rules.iterdir()]
                emit('rules kind={}', 'link' if kind(rules) == 'link-dir' else 'dir')
                for index, row in enumerate(sorted(rows), 1):
                    emit('rule #{}', index)
                    show_rule(row)
            except FileNotFoundError:
                emit('rules kind={}', 'missing')
            except OSError:
                emit('rules kind={}', 'unreadable')
        for folder in folders:
            scan_folder(home / folder, tool, duplicates)
    groups = [items for items in duplicates.values() if len({tool for tool, _ in items}) > 1]
    identical = [g for g in groups if all(data is not None for _, data in g) and len({data for _, data in g}) == 1]
    different = [g for g in groups if all(data is not None for _, data in g) and len({data for _, data in g}) > 1]
    emit('cross-tool names={} identical={} different={} unavailable={}', len(groups), len(identical), len(different), len(groups) - len(identical) - len(different))
    for group in sorted((sorted(len(data) for _, data in g if data is not None) for g in groups)):
        for size in group:
            emit('cross-tool skill-bytes={}', size)
    return 0

if __name__ == '__main__':
    sys.exit(main())
