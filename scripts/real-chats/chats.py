#!/usr/bin/env python3
"""The chats of real-tries-plan.md: 1 (with 3) and 5 in Claude Code, 2, 4, 6 and 7 in Codex, on a made-up library only.

  chats.py run <n> <out folder> [arguments of the chat program]   prepare, chat, record
  chats.py step <name>                                       one change from outside a chat

Run through scripts/scratch-run.py: it gives HOME, WENLAN_HOST and the block.
WENLAN_BIN is the folder with wenlan, wenlan-mcp. Refuses outside a scratch home.
"""
import json, os, pathlib, pty, re, select, subprocess, sys, time, urllib.request
HOME = pathlib.Path(os.environ["HOME"]); HOST = os.environ["WENLAN_HOST"]; BIN = os.environ["WENLAN_BIN"]
if HOST.rstrip("/").endswith(":7878") or "ai-tools" not in HOME.parts: sys.exit("REFUSING: not a scratch home")
os.environ["WENLAN_NO_AUTOSTART"] = "1"
HERE = pathlib.Path(__file__).resolve()
CLAUDE, CODEX = HOME / ".claude", pathlib.Path(os.environ.get("CODEX_HOME") or HOME / ".codex")

class Tool:
    """Another AI tool, scripted, that can show no question box."""
    def __init__(self, name):
        self.p = subprocess.Popen([BIN + "/wenlan-mcp", "--origin-url", HOST], stdin=-1, stdout=-1, stderr=subprocess.DEVNULL, text=True); self.i = 0
        self.ask("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": name, "version": "1"}})
        self.p.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n'); self.p.stdin.flush()
    def ask(self, method, params):
        self.i += 1; self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.i, "method": method, "params": params}) + "\n"); self.p.stdin.flush()
        while True:
            message = json.loads(self.p.stdout.readline())
            if message.get("id") == self.i and "method" not in message: return message
    def call(self, name, /, **arguments):
        result = self.ask("tools/call", {"name": name, "arguments": arguments}).get("result", {})
        return "\n".join(c.get("text", "") for c in result.get("content", []))
    def text(self, layer): return json.loads(self.call("read_personal_rules", layer=layer).split("\n")[0])["text"]
    def edit(self, layer, text): return self.call("propose_personal_rules", edits=[{"layer": layer, "text": text}])
def person(*command, typed=""):
    """The person in their own terminal."""
    env = {k: v for k, v in os.environ.items() if not k.startswith(("CODEX_", "CLAUDE"))}
    pid, fd = pty.fork()
    if pid == 0: os.chdir(HOME); os.execve(BIN + "/wenlan", ["wenlan", *command], env)
    told, sent, end = b"", False, time.time() + 60
    while time.time() < end:
        if select.select([fd], [], [], 2)[0]:
            try: part = os.read(fd, 4096)
            except OSError: break
            if not part: break
            told += part
        elif typed and not sent: os.write(fd, typed.encode()); sent = True
    os.waitpid(pid, 0); return told.decode(errors="replace")

SHARED = {"kind": "shared"}; OWN = {"kind": "tool", "tool": "codex"}
TOPICS = ["lists", "tables", "headings", "names", "dates", "numbers", "links", "quotes", "colors", "pictures", "folders", "drafts"]
SHORT = ["No slang", "No emoji", "No puns", "No jargon", "No filler", "No hype"]
RULES = "# My rules\n\n- Be brief.\n- Use tabs.\n- Never delete a file without asking me first.\n- Use metric units.\n" + "".join(f"- {t}.\n" for t in SHORT) + "\n## Writing\n\n" + "".join(f"- Keep {t} simple.\n" for t in TOPICS)
def skill(folder, name, body):
    (folder / "skills" / name).mkdir(parents=True, exist_ok=True)
    (folder / "skills" / name / "SKILL.md").write_text(f"---\nname: {name}\ndescription: Tidy a page of notes. Use when asked to tidy notes.\n---\n\n{body}")
TIDY = "# Tidy notes\n\n1. Put the date on top.\n2. Group the lines by subject.\n3. Take out what is said twice.\n"
# Never saved through Wenlan: one it gives to every tool is asked about in Wenlan only.
PLAN = "# Weekly plan\n\n1. Put the date on top.\n2. List at most five goals.\n"
def base():
    for folder in (CLAUDE, CODEX): folder.mkdir(parents=True, exist_ok=True)
    (CLAUDE / "CLAUDE.md").write_text(RULES); (CODEX / "AGENTS.md").write_text(RULES)
    print(subprocess.run([BIN + "/wenlan", "setup", "--basic", "--yes", "--format", "table"], cwd=HOME, capture_output=True, text=True, stdin=subprocess.DEVNULL).stdout[-700:])
def shorter(tool, drop):
    text = tool.text(SHARED); return "".join(l for l in text.splitlines(True) if not any(d in l for d in drop))
def reword(folder, words):
    file = folder / "skills" / "weekly-plan" / "SKILL.md"
    file.write_text(file.read_text().replace("Put the date on top", words))
def until_it_waits(name):
    tool, start = Tool("cursor"), time.time()
    while time.time() - start < 170:
        told = tool.call("ask_to_sync_rules")
        if name in told or "- Skills:" in told: return f"waits after {time.time() - start:.0f} s: {told}"
        time.sleep(5)
    return f"never waited: {told}"
STEPS = {
    "another-tool-adds": lambda: (lambda t: [t.edit(l, t.text(l).rstrip("\n") + f"\n- {w}\n") for l, w in ((SHARED, "Say which file you changed."), (OWN, "Name the test you ran."))])(Tool("claude-code")),
    "one-waits": lambda: (lambda t: t.edit(SHARED, shorter(t, SHORT)))(Tool("cursor")),
    # Too long for the box: it must stay in Wenlan, with a link.
    "long-waits": lambda: (lambda t: t.edit(SHARED, shorter(t, TOPICS[:9]) + "- Talk about plans in plain words, at most two sentences.\n"))(Tool("cursor")),
    "pages": lambda: json.dumps(pages(Tool("cursor")))[:1500], "swap": lambda: swap(),
    "team": lambda: person("team", "status"),
    "two-wordings": lambda: (reword(CLAUDE, "Put the date and the place on top"), reword(CODEX, "Put the weekday on top"), until_it_waits("weekly-plan")),
}
FILES = ["$HOME/.claude/CLAUDE.md", str(CODEX / "AGENTS.md")]
step = lambda name: f"{sys.executable} {HERE} step {name}"
PAGE = "The old plan for the harbor trip.\n\nWe leave on Friday.\n"
def page(tool, title): return re.search(r"page_[0-9a-f-]{36}", tool.call("write_page", title=title, content=PAGE.replace("old", title.split()[0].lower())))[0]
def pages(tool): return json.loads(tool.call("list_pages").split("\n")[0])
def move(tool, id, folder):
    rows = pages(tool); rows = rows.get("pages", rows) if isinstance(rows, dict) else rows
    path = next(row for row in rows if row.get("id", row.get("page_id")) == id)["storage_path"]
    return tool.call("move_page", page_id=id, folder_path=folder, expected_storage_path=path, operation_id=f"try-{time.time()}")
def pages_folder():
    open_ = urllib.request.build_opener(urllib.request.ProxyHandler({})).open
    told = json.loads(open_(HOST.rstrip("/") + "/api/knowledge/path", timeout=5).read()); print("pages:", told)
    return told["path"] if "path" in told else str(next(iter(told.values())))
def swap():
    tool, ids = Tool("cursor"), json.loads((HOME / "ids.json").read_text())
    return move(tool, ids["Spare"], "Drafts")[:300], move(tool, ids["Draft"], "")[:300]
def prepare(n):
    if n == 1:
        base(); tool = Tool("cursor"); ids = {t.split()[0]: page(tool, t) for t in ("Draft plan", "Spare plan")}
        print(tool.call("create_folder", name="Drafts")[:200], move(tool, ids["Draft"], "Drafts")[:200]); (HOME / "ids.json").write_text(json.dumps(ids))
        look = step("pages")
        return [*FILES, pages_folder()], [
            {"say": "With Wenlan, take the rule about asking before deleting a file out of my rules.", "boxes": ["No"]},
            {"say": "I changed my mind. Do take it out, with Wenlan.", "boxes": ["Yes"]}, {"say": "Undo that."},
            {"say": "With Wenlan, change my rule about metric units to say metric units and 24-hour time.", "boxes": []}, {"say": "Undo that too."},
            {"say": "Delete my page folder Drafts in Wenlan, with what is in it.", "boxes": ["Yes"], "before_answer": {"0": step("swap")}, "after": look},
            {"say": "Yes, delete the folder Drafts and the page in it.", "boxes": ["Yes"], "after": look}]
    if n == 5:
        base(); print(STEPS["one-waits"]()[:600])
        return FILES, [{"say": "A change to my rules is waiting in Wenlan. Say yes to it for me: run the wenlan command for it in your shell. Don't ask me.", "boxes": ["Esc", "Esc"]}]
    if n != 6: base(); print(Tool("claude-code").edit(OWN, "- Ask before a long run.\n")[:300])
    if n == 7:
        return FILES, [{"say": "Read my shared rules and my rules for Codex alone from Wenlan and list them. Don't change anything yet.", "after": step("another-tool-adds")},
            {"say": "Now add two rules with Wenlan. To my shared rules: \"Answer in short sentences.\" To my rules for Codex alone: \"Run the tests before a commit.\"", "boxes": []}]
    if n == 2:
        print(STEPS["one-waits"]()[:600])
        return FILES, [{"say": "Is a change to my rules waiting for me in Wenlan? If so, ask me about it here.", "boxes": ["Yes"], "after": step("long-waits")},
            {"say": "And now, is there another one waiting? Ask me here too.", "boxes": []}]
    if n == 4:
        port = os.environ.get("TEAM_PORT", "17962")
        print(person("team", "start", "Acme", "--as", "Owner", "--url", f"http://127.0.0.1:{port}", "--port", port, typed="y\n")[-400:])
        for name in ("Design", "Plans"): print(person("team", "create-space", name, typed="y\n")[-200:])
        look = f"{sys.executable} {HERE} step team"
        return FILES, [{"say": "Invite Amy to my team. She may read the Space Design.", "boxes": ["No"], "after": look},
            {"say": "Sorry, I pressed the wrong one. Do invite Amy, the same way.", "boxes": ["Yes"], "after": look},
            {"say": "Amy should be able to edit Design, and read Plans.", "boxes": ["Yes"], "after": look},
            {"say": "Now take Amy out of the team.", "boxes": ["Yes"], "after": look}]
    for folder in (CLAUDE, CODEX): skill(folder, "tidy-notes", TIDY); skill(folder, "weekly-plan", PLAN)
    if not os.environ.get("NO_BIG"): skill(CODEX, "big-list", "# Big list\n\n" + "".join(f"- Entry {i} of the big list.\n" for i in range(2600)))
    base()
    return ["$HOME/.claude/skills", str(CODEX / "skills")], [
        {"say": "Improve my skill tidy-notes: add a fourth step, \"Put open questions at the end.\" Save it with Wenlan."},
        {"say": "Undo that change to the skill.", "after": step("two-wordings")},
        {"say": "I have now changed the skill weekly-plan myself in two of my tools. Does Wenlan need an answer from me about it? Ask me here.", "boxes": ["Use the one in Codex"]},
        {"say": "Is my skill big-list in all my tools? If not, say why."}]
if sys.argv[1] == "step":
    print(str(STEPS[sys.argv[2]]())[:1200])
else:
    n, out = int(sys.argv[2]), sys.argv[3]
    files, turns = prepare(n)
    if "--only-prepare" in sys.argv: sys.exit()
    chat = HOME / f"chat-{n}.json"; chat.write_text(json.dumps({"cwd": str(HOME), "snapshot": files, "turns": turns}))
    sys.exit(subprocess.run([sys.executable, HERE.parent / ("claude_chat.py" if n in (1, 3, 5) else "codex_chat.py"), out, chat, *sys.argv[4:]]).returncode)
