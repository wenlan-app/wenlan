#!/usr/bin/env python3
"""One Claude Code chat in its real terminal, read from the screen, with every
question box answered by a script and everything written down. Same chat.json as
codex_chat.py, plus "allow": a pattern for the tool approvals to say Yes to.

  claude_chat.py <out folder> <chat.json> [--claude PATH] [claude arguments]
"""
import json, os, pathlib, re, shutil, subprocess, sys, time
from screen import Screen
out = pathlib.Path(sys.argv[1]).resolve(); chat = json.load(open(sys.argv[2])); rest = sys.argv[3:]
claude = "claude"
if "--claude" in rest: at = rest.index("--claude"); claude = rest[at + 1]; del rest[at : at + 2]
out.mkdir(parents=True, exist_ok=False); seen = open(out / "what-the-person-saw.md", "w")
def tell(text): seen.write(text + "\n"); seen.flush(); print(text, flush=True)
def snap(name):
    for path in chat.get("snapshot", []):
        source = pathlib.Path(os.path.expandvars(path)); to = out / "disk" / name / f"{source.parent.name}-{source.name}"
        to.parent.mkdir(parents=True, exist_ok=True)
        if source.is_dir(): shutil.copytree(source, to, dirs_exist_ok=True, symlinks=True)
        elif source.is_file(): shutil.copy(source, to)
        else: (to.parent / (to.name + ".MISSING")).touch()
def shell(command):
    done = subprocess.run(command, shell=True, capture_output=True, text=True, timeout=200)
    tell(f"\n[from outside the chat] {command}\n{(done.stdout + done.stderr).strip()[:1500]}")
home = pathlib.Path(os.environ.get("CLAUDE_CONFIG_DIR") or pathlib.Path(os.environ["HOME"]) / ".claude")
known = set(home.glob("projects/*/*.jsonl"))
def transcript(): new = set(home.glob("projects/*/*.jsonl")) - known; return max(new, key=lambda f: f.stat().st_mtime) if new else None
def ended():
    file = transcript(); return file.read_text().count('"subtype":"turn_duration"') if file else 0
window = Screen([claude, *rest], chat["cwd"], {**os.environ, "TERM": "xterm-256color"})
def at_cursor(): return next((line.strip()[1:].strip() for line in reversed(window.text().split("\n")) if re.match(r"\s*❯ \S", line)), "")
def box():
    text = window.text(); start = text.rfind("requests your input"); asks = max((m.start() for m in re.finditer(r"Do you want to [^\n]*\?", text)), default=-1)
    if start < 0 and asks < 0: return None
    return ("wenlan", text[text.rfind("\n", 0, start) + 1:]) if start > asks else ("approve", text[text.rfind("────", 0, asks) + 4:])
def move(key, wanted, tries=8):
    for _ in range(tries):
        text = window.text()
        if wanted(text): return True
        window.press(key)
    tell("  [could not reach the choice, closed instead]\n" + window.text()); window.press("Esc"); return False
def pick(label):
    """The keys a person presses; each step is checked on the screen."""
    text = window.text()
    if re.search(r"^\s*(❯ )?Accept\s+(❯ )?Decline\s*$", text, re.M) and "Your answer" not in text and "Choice" not in text and "▸" not in text and "✔" not in text:
        on = {"Yes": "❯ Accept", "No": "❯ Decline"}.get(label)
        if label == "Enter": return window.press("Enter")
        if move("Left" if label == "Yes" else "Right", lambda t: on in t): window.press("Enter")
        return
    if label != "Enter":
        window.press("Right"); tell("  opened:\n" + (box() or ("", window.text()))[1])
        label = "Not now" if label == "No" else label
        there = lambda t: re.search(r"❯ [◯◉] " + re.escape(label) + r"\s*$", t, re.M)
        for key in ["Up"] * 6 + ["Down"] * 6:
            if there(window.text()): break
            window.press(key)
        if not there(window.text()): tell("  [no such choice, closed]"); window.press("Esc"); return
        window.press("Enter")
    if move("Down", lambda t: "❯ Accept" in t): tell("  before sending:\n" + (box() or ("", window.text()))[1]); window.press("Enter")
try:
    window.read(chat.get("wait_for_start", 12))
    if re.search(r"trust (this|the files)", window.text()):
        tell("## Asked at the start\n" + window.text())
        if move("Down", lambda t: re.search(r"❯ (\d\. )?Yes", t)): window.press("Enter"); window.read(8)
    if re.search(r"fullscreen renderer", window.text()):
        tell("## Asked at the start\n" + window.text())
        if move("Down", lambda t: re.search(r"❯ (\d\. )?Not now", t)): window.press("Enter"); window.read(6)
    if not re.search(r"mode on|for shortcuts", window.text()): tell(window.text()); raise SystemExit("Not at the prompt, so no message was sent")
    tell("## Start\n" + window.text()); snap("0-start")
    for number, turn in enumerate(chat["turns"], 1):
        boxes, count, before, turns, start, refused = list(turn.get("boxes", [])), 0, turn.get("before_answer", {}), ended(), time.time(), False
        tell(f"\n## Person\n{turn['say']}"); window.press(turn["say"]); window.press("Enter")
        while ended() == turns and time.time() - start < 420:
            if not window.read(1): raise SystemExit("Claude Code stopped")
            shown = box()
            if not shown:
                # A tool the script says No to stops the turn without an end mark.
                if refused and time.time() - window.last > 20: tell("[stopped at the No]"); break
                continue
            window.read(1.5); kind, text = box() or shown
            if kind == "approve":
                yes = re.search(chat.get("allow", "wenlan"), text); tell(f"\n[Claude Code asks before a tool]\n{text}\n  answered: {'Yes' if yes else 'No'}")
                if yes: move("Down", lambda t: re.search(r"❯ (\d\. )?Yes", t)) and window.press("Enter")
                else: window.press("Esc"); refused = True
            else:
                tell(f"\n[BOX {count}]\n{text}")
                if str(count) in before: shell(before[str(count)])
                label = boxes.pop(0) if boxes else None; count += 1
                tell(f"  answer: {label or 'Esc, this box was not planned'}")
                window.press("Esc") if label in (None, "Esc") else pick(label)
            window.read(2)
        window.read(2); tell("\n## Screen at the end\n" + window.text())
        if ended() == turns and not refused: tell("[the turn did not end in 7 minutes]"); break
        if boxes: tell(f"\n[planned answers not used: {boxes}]")
        if turn.get("after"): shell(turn["after"])
        snap(f"{number}-after")
finally:
    try: os.kill(window.pid, 15)
    except OSError: pass
    file = transcript()
    if file: shutil.copy(file, out / "events.jsonl")
