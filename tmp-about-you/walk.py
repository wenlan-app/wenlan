import json, os, pathlib, subprocess, sys, tempfile, time, urllib.request
sys.stdout.reconfigure(encoding="utf-8")
root = pathlib.Path(tempfile.mkdtemp())
exe = {p.name: p for p in pathlib.Path("bin").resolve().rglob("wenlan*.exe")}
print(sorted(exe))
state, data = root / "state", root / "data"
home = state / "ai-tools" / "home"
home.mkdir(parents=True); data.mkdir()
env = dict(os.environ, WENLAN_DATA_DIR=str(data), WENLAN_DEV_STATE_DIR=str(state), HOME=str(home), USERPROFILE=str(home),
           CODEX_HOME=str(home / ".codex"), WENLAN_NO_AUTOSTART="1", WENLAN_PORT="17941", WENLAN_HOST="http://127.0.0.1:17941")
srv = subprocess.Popen([exe["wenlan-server.exe"]], env=env, stdout=open(root / "s.log", "w"), stderr=subprocess.STDOUT)
for _ in range(60):
    try:
        h = json.load(urllib.request.urlopen(env["WENLAN_HOST"] + "/api/health")); break
    except Exception: time.sleep(1)
print("daemon", h); assert pathlib.Path(h["data_root"]).resolve() == data.resolve() or "data" in h["data_root"]
bad = []
def check(name, ok, got):
    print(("PASS " if ok else "FAIL ") + name + " :: " + str(got)[:300]); ok or bad.append(name)
def cli(*a):
    r = subprocess.run([exe["wenlan.exe"], "about-you", *a], env=env, capture_output=True, text=True, encoding="utf-8"); return r.stdout + r.stderr
class M:
    def __init__(s, name):
        s.p = subprocess.Popen([exe["wenlan-mcp.exe"], "--origin-url", env["WENLAN_HOST"]], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, encoding="utf-8"); s.i = 0
        s.rq("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": name, "version": "1"}})
        s.p.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n'); s.p.stdin.flush()
    def rq(s, m, p):
        s.i += 1; s.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": s.i, "method": m, "params": p}) + "\n"); s.p.stdin.flush()
        while True:
            d = json.loads(s.p.stdout.readline())
            if d.get("id") == s.i and "method" not in d: return d.get("result", d.get("error"))
    def call(s, t, **a): return s.rq("tools/call", {"name": t, "arguments": a})["content"][0]["text"]
    def start(s): return json.loads(s.call("read_personal_rules", layer="shared"))["about_the_person"]
disk = lambda: (data / "USER.md").read_text("utf-8")
try:
    c, x = M("claude-code"), M("codex")
    check("empty start read", "facts" not in c.start(), c.start())
    r = c.call("about_you", add=[{"fact": "Lives in Porto", "said": "I live in Porto"}, {"fact": "會說中文", "said": "我會說中文"}])
    check("one tool saves", "- Lives in Porto" in disk() and "會說中文" in disk(), r)
    check("the other tool knows", "Lives in Porto" in str(x.start()), x.start())
    r = x.call("about_you", add=[{"fact": "Lives in Lisbon", "said": "I moved to Lisbon", "replaces": "Lives in Porto"}])
    check("new replaces old", "Porto" not in disk() and "Lisbon" in disk(), json.loads(r)["told"])
    r = c.call("about_you", undo="last"); check("undo", "Porto" in disk() and "Lisbon" not in disk(), json.loads(r)["told"])
    check("terminal adds", "New to code" in cli("add", "New to code") and "New to code" in disk(), cli("--format", "table"))
    cli("remove", "New to code"); check("terminal removes", "New to code" not in disk(), disk())
    with open(data / "USER.md", "w", encoding="utf-8", newline="\r\n") as f: f.write("# About you\n\n## You\n\n- Edited in Notepad\n")
    check("a Notepad edit stands", "Edited in Notepad" in str(c.start()) and "\\r" not in repr(c.start()), c.start())
    r = c.call("about_you", add=[{"fact": "Runs a studio", "said": "I run a studio"}]); check("adding after a Notepad edit", "Edited in Notepad" in disk() and "Runs a studio" in disk(), json.loads(r)["told"])
finally:
    srv.terminate()
print("FAILED:", bad); sys.exit(bool(bad))
