#!/usr/bin/env python3
"""One Codex chat, driven the way its terminal drives it, with every question box
answered by a script and everything written down.

  codex_chat.py <out folder> <chat.json> [--codex PATH] [-c key=value]...

chat.json: {"turns": [{"say": "...", "boxes": ["No", "Yes"], "before_answer": {"0": "shell"}, "after": "shell"}],
            "cwd": "...", "snapshot": ["file or folder", ...]}
boxes: the answers to the boxes of that turn, in order. "Enter" takes what the box
starts on, "Esc" closes it. A box nobody planned for is closed, and noted.
before_answer runs while box N is open, after runs when the turn ended.
Run it through scripts/scratch-run.py. It always starts Codex with --disable apps.
"""
import json, os, pathlib, queue, shutil, subprocess, sys, threading, time

out = pathlib.Path(sys.argv[1]).resolve(); chat = json.load(open(sys.argv[2])); rest = sys.argv[3:]
codex = "codex"
if "--codex" in rest: at = rest.index("--codex"); codex = rest[at + 1]; del rest[at : at + 2]
out.mkdir(parents=True, exist_ok=False)
events = open(out / "events.jsonl", "w"); seen = open(out / "what-the-person-saw.md", "w")
def tell(text): seen.write(text + "\n"); seen.flush(); print(text, flush=True)
def snap(name):
    for path in chat.get("snapshot", []):
        source = pathlib.Path(os.path.expandvars(path)); to = out / "disk" / name / f"{source.parent.name}-{source.name}"
        if source.is_dir(): shutil.copytree(source, to, dirs_exist_ok=True, symlinks=True)
        elif source.is_file(): to.parent.mkdir(parents=True, exist_ok=True); shutil.copy(source, to)
        else: to.parent.mkdir(parents=True, exist_ok=True); (to.parent / (to.name + ".MISSING")).touch()
def shell(command):
    done = subprocess.run(command, shell=True, capture_output=True, text=True, timeout=200)
    tell(f"\n[from outside the chat] {command}\n{(done.stdout + done.stderr).strip()[:1500]}")

codex_process = subprocess.Popen([codex, "app-server", "--disable", "apps", *rest], stdin=subprocess.PIPE,
    stdout=subprocess.PIPE, stderr=open(out / "codex.log", "w"), text=True, cwd=chat.get("cwd") or None)
lines = queue.Queue()
threading.Thread(target=lambda: [lines.put(l) for l in codex_process.stdout] and None or lines.put(None), daemon=True).start()
number = 0
def send(message): events.write(json.dumps({"to_codex": message}) + "\n"); events.flush(); codex_process.stdin.write(json.dumps(message) + "\n"); codex_process.stdin.flush()
def receive(wait=420):
    line = lines.get(timeout=wait)
    if line is None: raise SystemExit("Codex stopped, see codex.log")
    message = json.loads(line); events.write(json.dumps({"from_codex": message}) + "\n"); events.flush(); return message
boxes, box_number, before = [], 0, {}
def answer(message):
    global box_number
    method, params = message["method"], message["params"]
    if method != "mcpServer/elicitation/request":
        tell(f"\n[Codex asks {method}: declined]\n{json.dumps(params)[:600]}")
        send({"id": message["id"], "result": {"decision": "decline"} if "pproval" in method else {"answers": {}}}); return
    fields = (params.get("requestedSchema") or {}).get("properties", {}); meta = params.get("_meta") or {}
    tell(f"\n[BOX {box_number}]{' (Codex asks before a tool)' if meta.get('codex_approval_kind') else ''}\n{params['message']}\n  choices: {json.dumps(fields)}")
    if meta.get("codex_approval_kind"):
        tell("  answered: Allow"); send({"id": message["id"], "result": {"action": "accept", "content": {}}}); return
    if str(box_number) in before: shell(before[str(box_number)])
    pick = boxes.pop(0) if boxes else None
    box_number += 1
    tell(f"  answered: {pick or 'Esc, this box was not planned'}")
    if pick in (None, "Esc"): reply = {"action": "cancel", "content": None}
    else: reply = {"action": "accept", "content": {name: field.get("default", "") if pick == "Enter" else pick for name, field in fields.items()}}
    send({"id": message["id"], "result": reply})
def request(method, params):
    global number
    number += 1; mine = number; send({"id": mine, "method": method, "params": params})
    while True:
        message = receive()
        if message.get("id") == mine and "method" not in message:
            if "error" in message: raise SystemExit(json.dumps(message["error"]))
            return message["result"]
        if "id" in message and "method" in message: answer(message)
try:
    request("initialize", {"clientInfo": {"name": "codex-tui", "version": "0.180.0"}, "capabilities": {"experimentalApi": True}})
    send({"method": "initialized"})
    thread = request("thread/start", {"cwd": chat.get("cwd"), "approvalPolicy": "on-request", "sandbox": "read-only"})["thread"]["id"]
    snap("0-start")
    for at, turn in enumerate(chat["turns"], 1):
        boxes, box_number, before = list(turn.get("boxes", [])), 0, turn.get("before_answer", {})
        tell(f"\n## Person\n{turn['say']}")
        request("turn/start", {"threadId": thread, "input": [{"type": "text", "text": turn["say"]}]})
        while True:
            message = receive(); method = message.get("method", "")
            if "id" in message and method: answer(message)
            elif method == "item/completed":
                item = message["params"]["item"]
                if item["type"] == "agentMessage": tell(f"\n## Codex\n{item['text']}")
                elif item["type"] == "mcpToolCall": tell(f"\n[tool {item['server']}.{item['tool']} {json.dumps(item['arguments'])[:400]}]\n{json.dumps(item.get('result') or item.get('error'))[:3000]}")
                elif item["type"] == "commandExecution": tell(f"\n[command {item['command']}] exit {item.get('exitCode')}\n{(item.get('aggregatedOutput') or '')[:1500]}")
                elif item["type"] not in ("reasoning", "userMessage"): tell(f"\n[{item['type']}] {json.dumps(item)[:500]}")
            elif method == "error": tell(f"\n[error] {json.dumps(message['params'])[:600]}")
            elif method == "turn/completed": break
        if boxes: tell(f"\n[planned answers not used: {boxes}]")
        if turn.get("after"): shell(turn["after"])
        time.sleep(1); snap(f"{at}-after")
finally:
    codex_process.terminate(); codex_process.wait(20)
