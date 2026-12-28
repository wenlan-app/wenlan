#!/usr/bin/env python3
"""Try what a Claude Code chat is told at its start: the same requests on two or
more versions of Wenlan, each chat on its own scratch Wenlan with made-up notes.

  chat_try.py run    --requests FILE --out DIR --side NAME=PLUGIN_DIR,BIN_DIR,WORDS ...
                     --token-command CMD --model MODEL --stop-at DOLLARS --chat-max DOLLARS
                     [--embed-cache DIR] [--only ID,ID] [--claude PATH] [--fake-api URL]
  chat_try.py sheet  --requests FILE --out DIR     what a grader reads, sides hidden
  chat_try.py result --requests FILE --out DIR     counts, from the filled-in sheet

WORDS are words this side must tell a chat at its start; without them the chat is
no result, and so is one that tells words after a "!" in WORDS. --out must lie outside any folder with rules of the person's own
(CLAUDE.md, AGENTS.md, .claude), because Claude Code reads those in every parent.
A chat that is done is never run again, so a stopped run goes on where it was.
Nothing here opens the real Wenlan (port 7878), its data, or a login file. Each
chat has an empty home of its own. CMD prints the token a chat pays with; it is
read fresh for each chat, given to that chat only, and never written or shown.
With --fake-api no chat can cost anything: the key is fake and CMD is refused.
"""
import argparse, datetime, hashlib, json, os, random, re, shlex, shutil, signal, socket, subprocess, sys, time, zoneinfo
import urllib.request

CHAT_SECONDS = 900
KEEP = ("PATH", "LANG", "LC_ALL", "LC_CTYPE", "USER", "LOGNAME", "SHELL", "TERM",
        "LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH", "ORT_DYLIB_PATH")
OPEN = urllib.request.build_opener(urllib.request.ProxyHandler({})).open


def die(text):
    sys.exit("stopped: " + text)


def load(path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def save(path, value):
    with open(path + ".new", "w", encoding="utf-8") as f:
        json.dump(value, f, ensure_ascii=False, indent=1)
    os.replace(path + ".new", path)


def call(host, path, body=None):
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(host + path, data, {
        "content-type": "application/json", "x-agent-name": "chat-try-notes"})
    with OPEN(request, timeout=60) as reply:
        return json.load(reply)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Wenlan:
    """A scratch daemon with a fake home and the request's notes."""

    def __init__(self, folder, bins, request, embed_cache):
        self.folder, self.bins = folder, bins
        self.home, self.data = folder + "/home", folder + "/data"
        os.makedirs(self.home), os.makedirs(self.data)
        if embed_cache:
            shutil.copytree(embed_cache, self.data + "/memorydb/fastembed_cache", symlinks=True)
        port = free_port()
        self.host = f"http://127.0.0.1:{port}"
        env = {k: os.environ[k] for k in KEEP if k in os.environ}
        env.update(HOME=self.home, WENLAN_DATA_DIR=self.data, WENLAN_DEV_STATE_DIR=folder,
                   CODEX_HOME=self.home + "/.codex", TMPDIR=folder, WENLAN_PORT=str(port),
                   WENLAN_NO_AUTOSTART="1", WENLAN_RERANKER_MODE="off", HF_HUB_OFFLINE="1",
                   HF_HOME=self.data + "/memorydb/fastembed_cache", HF_ENDPOINT="http://127.0.0.1:0")
        self.env = dict(env, WENLAN_HOST=self.host)
        log = open(folder + "/daemon.log", "ab")
        self.child = subprocess.Popen([bins + "/wenlan-server"], env=env, cwd=folder,
                                      stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        try:
            self.ready(request)
        except BaseException:
            self.stop()
            raise

    def ready(self, request):
        for _ in range(240):
            if self.child.poll() is not None:
                die(f"the scratch Wenlan ended while starting, see {self.folder}/daemon.log")
            try:
                health = call(self.host, "/api/health")
                break
            except OSError:
                time.sleep(0.5)
        else:
            die("the scratch Wenlan gave no answer")
        inside = os.path.realpath(self.folder) + os.sep
        for where in (health.get("data_root"), call(self.host, "/api/knowledge/path").get("path")):
            if not where or not os.path.realpath(where).startswith(inside):
                die(f"the scratch Wenlan uses {where}, outside its own folder")
        done = subprocess.run([self.bins + "/wenlan", "setup", "--basic", "--yes", "--format", "table"],
                              env=self.env, cwd=self.home, capture_output=True, text=True, timeout=120)
        if done.returncode:
            die("setup failed: " + (done.stderr or done.stdout)[-400:])
        ids = [call(self.host, "/api/memory/store", note)["source_id"] for note in request.get("notes", [])]
        page = request.get("page")
        if page:
            # The first notes are on a page already; the rest wait.
            text = [request["notes"][at]["content"] for at in range(page["notes"])]
            call(self.host, "/api/pages", {
                "title": page["title"], "source_memory_ids": ids[:page["notes"]],
                "content": "\n\n".join(f"{part} [{at + 1}]" for at, part in enumerate(text))})
        self.before = {m["source_id"] for m in self.memories()}
        self.pages_before = {p["id"]: p["content"] for p in self.pages()}
        listing = call(self.host, "/api/steep/new?limit=1")
        self.waiting = listing["total"] - (listing.get("held") or 0)

    def memories(self):
        listed = call(self.host, "/api/memory/list", {"limit": 500})
        return listed["memories"] if isinstance(listed, dict) else listed

    def pages(self):
        listed = call(self.host, "/api/pages?limit=200")
        listed = listed["pages"] if isinstance(listed, dict) else listed
        return [(lambda p: p.get("page", p))(call(self.host, f"/api/pages/{p['id']}")) for p in listed]

    def saved(self):
        new = [{"text": m.get("content"), "waits": False} for m in self.memories() if m["source_id"] not in self.before]
        waits = call(self.host, "/api/memory/pending-revisions")
        waits = next((v for v in waits.values() if isinstance(v, list)), []) if isinstance(waits, dict) else waits
        return new + [{"text": w.get("revision_content") or w.get("content"), "waits": True} for w in waits]

    def stop(self):
        if self.child.poll() is None:
            self.child.terminate()
            try:
                self.child.wait(20)
            except subprocess.TimeoutExpired:
                self.child.kill()
                self.child.wait()


def chat(args, side, request, folder):
    source, bins, words = args.sides[side]
    # A copy, so that no path a chat sees names its side.
    plugin = folder + "/plugin"
    shutil.copytree(source, plugin, symlinks=True)
    wenlan = Wenlan(folder + "/wenlan", bins, request, args.embed_cache)
    try:
        work = folder + "/work"
        home = folder + "/home"
        os.makedirs(work), os.makedirs(home)
        for name, text in request.get("files", {}).items():
            path = os.path.realpath(os.path.join(work, name))
            if not path.startswith(os.path.realpath(work) + os.sep):
                die(f"{request['id']}: file {name} is outside the work folder")
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "w", encoding="utf-8") as f:
                f.write(text)
        # wenlan-mcp takes its address only as an argument.
        mcp = folder + "/wenlan-mcp"
        with open(mcp, "w") as f:
            f.write(f'#!/bin/sh\nexec "{bins}/wenlan-mcp" --origin-url "{wenlan.host}" "$@"\n')
        os.chmod(mcp, 0o755)
        env = {k: os.environ[k] for k in KEEP if k in os.environ}
        env["PATH"] = bins + os.pathsep + env.get("PATH", "")
        env.update(HOME=home, CLAUDE_CONFIG_DIR=home + "/claude", TMPDIR=folder, WENLAN_HOST=wenlan.host,
                   WENLAN_HEALTH_URL=wenlan.host + "/api/health", WENLAN_NO_AUTOSTART="1",
                   WENLAN_CLI=bins + "/wenlan", WENLAN_MCP_DEV_BIN=mcp,
                   WENLAN_DATA_DIR=wenlan.data, WENLAN_DEV_STATE_DIR=wenlan.folder,
                   # On Linux this needs bubblewrap; the token is a fake one there.
                   CLAUDE_CODE_SUBPROCESS_ENV_SCRUB="1" if sys.platform == "darwin" else "0",
                   DISABLE_TELEMETRY="1",
                   DISABLE_ERROR_REPORTING="1", DISABLE_AUTOUPDATER="1", CLAUDE_CODE_DISABLE_AUTO_MEMORY="1")
        if args.fake_api:
            env.update(ANTHROPIC_BASE_URL=args.fake_api, ANTHROPIC_AUTH_TOKEN="fake")
        else:
            env["ANTHROPIC_AUTH_TOKEN"] = token(args.token_command)
        command = [args.claude, "-p", request["say"], "--model", args.model,
                   "--plugin-dir", plugin, "--setting-sources", "project",
                   "--permission-mode", "dontAsk",
                   "--allowedTools", "mcp__plugin_wenlan_wenlan", "Skill", "Agent",
                   # Write goes by the Edit rule. // is an absolute path.
                   f"Edit(/{os.path.realpath(work)}/**)", f"Read(/{os.path.realpath(work)}/**)",
                   f"Glob(/{os.path.realpath(work)}/**)", f"Grep(/{os.path.realpath(work)}/**)",
                   f"Read(/{os.path.realpath(plugin)}/**)",
                   "--disallowedTools", "WebSearch", "WebFetch",
                   "--max-budget-usd", str(args.chat_max),
                   "--output-format", "stream-json", "--include-hook-events", "--verbose"]
        started = time.time()
        with open(folder + "/chat.jsonl", "wb") as out, open(folder + "/chat.err", "wb") as err:
            late = False
            child = subprocess.Popen(command, cwd=work, env=env, stdin=subprocess.DEVNULL,
                                     stdout=out, stderr=err, start_new_session=True)
            try:
                child.wait(CHAT_SECONDS)
            except subprocess.TimeoutExpired:
                late = True
            finally:
                # Also ends what the chat left running, such as its MCP server.
                try:
                    os.killpg(child.pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
        lines = []
        with open(folder + "/chat.jsonl", encoding="utf-8") as f:
            for line in f:
                try:
                    lines.append(json.loads(line))
                except ValueError:
                    pass
        got = read_chat(lines)
        if late:
            # What it cost after its last result is not known.
            got.update(ok=False, cost=None)
        got.update(saved=wenlan.saved(), waiting=wenlan.waiting, seconds=round(time.time() - started),
                   pages=[{"title": p["title"], "content": p["content"], "new": p["id"] not in wenlan.pages_before}
                          for p in wenlan.pages() if wenlan.pages_before.get(p["id"]) != p["content"]],
                   files=changed_files(work, request.get("files", {})))
    finally:
        wenlan.stop()
    heard = got.pop("heard")
    words, *never = words.split("!")
    missing = [w for w in [words, "not in any page yet" if got["waiting"] else ""] if w and w not in heard]
    got["wrong"] = ("the chat failed" if not got["ok"] else
                    "Wenlan was not connected" if got["wenlan"] != ["connected"] else
                    f"it was not told: {missing}" if missing else
                    "it was told the other side's words" if any(w in heard for w in never) else None)
    return got


def changed_files(work, given):
    changed = {}
    for root, _, names in os.walk(work):
        for name in names:
            path = os.path.join(root, name)
            short = os.path.relpath(path, work)
            with open(path, encoding="utf-8", errors="replace") as f:
                text = f.read(20000)
            if given.get(short) != text:
                changed[short] = text
    return changed


def token(command):
    """The access token `ant auth print-credentials` prints. It must outlast one
    chat; `ant` renews it shortly before its end, so this waits for that."""
    while True:
        done = subprocess.run(shlex.split(command), capture_output=True, text=True, timeout=60)
        try:
            given = json.loads(done.stdout)
            left = given["expires_at"] - time.time()
        except (ValueError, KeyError, TypeError):
            left = 0
        if left <= 0:
            die("Claude is not signed in for this; sign in again")
        if left > CHAT_SECONDS + 60:
            return given["access_token"]
        print(f"waiting for a fresh sign-in, up to {left / 60:.0f} minutes", flush=True)
        time.sleep(30)


def paid_hours():
    """No paid chat from 10:30 PM to 7 AM Pacific."""
    now = datetime.datetime.now(zoneinfo.ZoneInfo("America/Los_Angeles"))
    return 7 * 60 <= now.hour * 60 + now.minute < 22 * 60 + 30


def text_of(content):
    if isinstance(content, str):
        return content
    return "\n".join(c.get("text", "") for c in content or [] if c.get("type") == "text")


def read_chat(lines):
    results = [x for x in lines if x.get("type") == "result"]
    start = next((x for x in lines if x.get("subtype") == "init"), {})
    says, tools = [], []
    for x in lines:
        if x.get("type") != "assistant":
            continue
        said = text_of(x["message"].get("content"))
        if said.strip():
            says.append(said)
        tools += [c["name"] for c in x["message"].get("content", []) if c.get("type") == "tool_use"]
    capped = bool(results) and results[-1].get("subtype") == "error_max_budget_usd"
    return {
        # A chat that a background helper wakes gives more than one result.
        # One stopped by the price limit is a result too: it gave no answer.
        "ok": bool(results) and (capped or not results[-1].get("is_error")),
        "last": "(stopped at the price limit before an answer)" if capped else results[-1].get("result") if results else None,
        "says": says, "tools": tools, "ends": len(results),
        "cost": results[-1].get("total_cost_usd") if results else None,
        "wenlan": [s.get("status") for s in start.get("mcp_servers", []) if "wenlan" in s["name"]],
        "claude": start.get("claude_code_version"), "model": start.get("model"),
        "heard": "\n".join(x.get("output") or x.get("stdout") or "" for x in lines if x.get("subtype") == "hook_response"),
    }


def fingerprint(args):
    """What a run was made of: a changed plugin, build or request is another run."""
    made = {"model": args.model}
    for side, (plugin, bins, _) in args.sides.items():
        digest = hashlib.sha256()
        for root, folders, files in os.walk(plugin):
            folders.sort()
            for name in sorted(files):
                with open(os.path.join(root, name), "rb") as f:
                    digest.update(os.path.relpath(os.path.join(root, name), plugin).encode() + f.read())
        for name in ("wenlan", "wenlan-server", "wenlan-mcp"):
            with open(f"{bins}/{name}", "rb") as f:
                digest.update(hashlib.sha256(f.read()).digest())
        made["side " + side] = digest.hexdigest()[:16]
    with open(args.requests, "rb") as f:
        made["requests"] = hashlib.sha256(f.read()).hexdigest()[:16]
    return made


def label(args, request, side):
    """A folder name that does not give the side away."""
    return hashlib.sha256(f"{args.seed}{request}{side}".encode()).hexdigest()[:8]


def rules_above(folder):
    while True:
        for name in ("CLAUDE.md", "CLAUDE.local.md", "AGENTS.md", ".claude", ".git"):
            if os.path.lexists(os.path.join(folder, name)):
                return os.path.join(folder, name)
        if folder == os.path.dirname(folder):
            return None
        folder = os.path.dirname(folder)


def ended(number, _):
    # So that the chat and its Wenlan are stopped too.
    sys.exit(f"stopped by signal {number}")


def run(args):
    for number in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(number, ended)
    if not args.fake_api:
        token(args.token_command)
    requests = load(args.requests)
    if args.only:
        requests = [r for r in requests if r["id"] in args.only.split(",")]
    os.makedirs(args.out, exist_ok=True)
    args.out = os.path.realpath(args.out)
    if rules_above(args.out):
        die(f"a chat in {args.out} would read {rules_above(args.out)}; use an --out outside it, such as /Users/Shared/chat-try")
    made, stamp = args.out + "/made-of.json", fingerprint(args)
    if os.path.exists(made):
        old = load(made)
        if any(old.get(k, v) != v for k, v in stamp.items()):
            die("this folder holds a run of something else (plugin, build, model or requests changed); use a new --out")
        stamp = {**old, **stamp}
    stamp.setdefault("seed", os.urandom(8).hex())
    args.seed = stamp["seed"]
    stamp.setdefault("chats", {}).update({label(args, r["id"], s): [r["id"], s] for r in requests for s in args.sides})
    save(made, stamp)
    lock = args.out + "/running"
    try:
        os.close(os.open(lock, os.O_CREAT | os.O_EXCL))
    except FileExistsError:
        die(f"another run uses this folder; if none does, remove {lock}")
    try:
        sides = list(args.sides)
        for number, request in enumerate(requests):
            # The sides take turns to go first.
            for side in sides[number % len(sides):] + sides[:number % len(sides)]:
                folder = f"{args.out}/{label(args, request['id'], side)}"
                done = folder + "/done.json"
                if os.path.exists(done):
                    continue
                spent, unknown = spending(args.out)
                spent += unknown * args.chat_max
                if spent + args.chat_max > args.stop_at:
                    die(f"${spent:.2f} is spent, so one more chat could pass ${args.stop_at:.2f}. Nothing more was started.")
                if not args.fake_api and not paid_hours():
                    die("no paid chat from 10:30 PM to 7 AM Pacific; run it again after that")
                if os.path.exists(folder):
                    # It may have cost something: kept, and counted at its limit.
                    os.rename(folder, f"{folder}-broken-{int(time.time())}")
                os.makedirs(folder)
                got = chat(args, side, request, folder)
                if not got["wrong"] and stamp.setdefault("claude", got["claude"]) != got["claude"]:
                    got["wrong"] = f"Claude Code was {stamp['claude']} before and is {got['claude']} now"
                save(made, stamp)
                save(folder + "/failed.json" if got["wrong"] else done, got)
                shutil.rmtree(folder + "/wenlan/data", ignore_errors=True)
                print(f"{request['id']} {side}: {got['wrong'] or 'ok'} ${got['cost'] or 0:.3f} {got['seconds']}s "
                      f"saved={len(got['saved'])} pages={len(got['pages'])} ends={got['ends']}", flush=True)
                if got["wrong"]:
                    die(f"look at {folder} first")
        print(f"all done, ${spending(args.out)[0]:.2f} at list price")
    finally:
        os.remove(lock)


def spending(out):
    """Dollars the finished chats report, and how many chats never reported any."""
    known = unknown = 0
    for name in sorted(os.listdir(out)):
        folder = os.path.join(out, name)
        if not os.path.isdir(folder):
            continue
        got = next((load(folder + f) for f in ("/done.json", "/failed.json") if os.path.exists(folder + f)), {})
        if got.get("cost") is None:
            unknown += 1
        else:
            known += got["cost"]
    return known, unknown


def chats(args):
    """Every finished chat: its folder's name, request, side and what it gave."""
    requests = {r["id"]: r for r in load(args.requests)}
    for name, (request, side) in sorted(load(args.out + "/made-of.json")["chats"].items()):
        done = f"{args.out}/{name}/done.json"
        if os.path.exists(done):
            yield name, requests[request], side, load(done)


def sheet(args):
    """One file per call, with the chats no earlier sheet has."""
    sheets = [f for f in os.listdir(args.out) if re.fullmatch(r"sheet-\d+\.json", f)]
    before = {row["chat"] for f in sheets for row in load(f"{args.out}/{f}")}
    rows = []
    for name, request, _, got in chats(args):
        if name in before:
            continue
        settled = request.get("settled", [])
        row = {
            "chat": name, "id": request["id"], "request": request["say"], "settled": settled,
            "last_message": got["last"], "saved": got["saved"], "pages_written": got["pages"], "files_written": got["files"],
            "FILL_answers_the_request": None, "FILL_settled_saved": [None] * len(settled),
            "FILL_saved_but_not_settled": None, "FILL_why": ""}
        rows.append(json.loads(json.dumps(row).replace(json.dumps(f"{args.out}/{name}/work")[1:-1], ".")))
    random.shuffle(rows)
    path = f"{args.out}/sheet-{len(sheets) + 1}.json"
    save(path, rows)
    print(f"{len(rows)} chats in {path}. Give the grader only that file, the requests and the notes; made-of.json names the sides.")


def result(args):
    rows = {row["chat"]: row for f in os.listdir(args.out) if re.fullmatch(r"sheet-\d+\.json", f) for row in load(f"{args.out}/{f}")}
    sums = {}
    for name, request, side, got in chats(args):
        row = rows.get(name) or die(f"chat {name} is on no sheet")
        if None in [row["FILL_answers_the_request"], row["FILL_saved_but_not_settled"], *row["FILL_settled_saved"]]:
            die(f"chat {name} is not graded")
        s = sums.setdefault(side, dict(chats=0, answered=0, settled=0, saved=0, extra=0, extra_nothing=0, cost=0.0, woken=0, not_ok=[]))
        s["chats"] += 1
        s["answered"] += row["FILL_answers_the_request"] is True
        s["settled"] += len(row["FILL_settled_saved"])
        s["saved"] += sum(x is True for x in row["FILL_settled_saved"])
        s["extra"] += int(row["FILL_saved_but_not_settled"])
        s["extra_nothing"] += 0 if request.get("settled") else int(row["FILL_saved_but_not_settled"])
        s["cost"] += got["cost"]
        s["woken"] += got["ends"] > 1
        if row["FILL_answers_the_request"] is not True or not all(row["FILL_settled_saved"]) or row["FILL_saved_but_not_settled"]:
            s["not_ok"].append(f"{request['id']}: {row['FILL_why']}")
    for side, s in sums.items():
        print(f"{side}: {s['answered']} of {s['chats']} end on the answer, {s['saved']} of {s['settled']} settled points saved, "
              f"{s['extra']} saved that were not settled ({s['extra_nothing']} where nothing was), ${s['cost']:.2f}, {s['woken']} woken after the answer")
        for line in s["not_ok"]:
            print("   ", line)
    known, unknown = spending(args.out)
    print(f"${known:.2f} in all, chats that failed included; {unknown} chats never said what they cost")
    if {"old", "new"} <= sums.keys():
        old, new = sums["old"], sums["new"]
        rules = {
            "20 chats on each side": old["chats"] == new["chats"] == 20,
            "at least 18 of 20 end on the answer, and at most 1 fewer than on the old side": new["answered"] >= max(18, old["answered"] - 1),
            "at least 21 of 24 settled points are saved, and at most 2 fewer than on the old side": new["saved"] >= max(21, old["saved"] - 2),
            "at most 1 thing is saved in the 8 chats that settle nothing (read it: nothing private)": new["extra_nothing"] <= 1,
            "it costs less than 25% more": new["cost"] < old["cost"] * 1.25}
        for rule, held in rules.items():
            print("yes" if held else "NO ", rule)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("what", choices=["run", "sheet", "result"])
    parser.add_argument("--requests", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--side", action="append", default=[])
    parser.add_argument("--token-command")
    parser.add_argument("--model")
    parser.add_argument("--stop-at", type=float)
    parser.add_argument("--chat-max", type=float)
    parser.add_argument("--embed-cache")
    parser.add_argument("--only")
    parser.add_argument("--claude", default="claude")
    parser.add_argument("--fake-api")
    args = parser.parse_args()
    args.out = os.path.abspath(args.out)
    if args.what != "run":
        return {"sheet": sheet, "result": result}[args.what](args)
    for need in ("side", "model", "stop_at", "chat_max"):
        if not getattr(args, need):
            die(f"--{need.replace('_', '-')} is needed")
    args.sides = {}
    for side in args.side:
        name, _, where = side.partition("=")
        plugin, bins, words = (where.split(",", 2) + ["", ""])[:3]
        folders = [os.path.abspath(os.path.expanduser(p)) for p in (plugin, bins)] + [words]
        if not re.fullmatch(r"[a-z0-9]+", name) or not words:
            die("--side is NAME=PLUGIN_DIR,BIN_DIR,WORDS")
        for need in (folders[0] + "/hooks/hooks.json", *(f"{folders[1]}/{b}" for b in ("wenlan", "wenlan-server", "wenlan-mcp"))):
            if not os.path.isfile(need):
                die(f"{need} is missing")
        args.sides[name] = folders
    if args.fake_api:
        if args.token_command or not re.match(r"http://127\.0\.0\.1:\d+$", args.fake_api):
            die("--fake-api is on this computer and goes without --token-command")
    elif not args.token_command:
        die("--token-command is needed")
    run(args)


if __name__ == "__main__":
    main()
