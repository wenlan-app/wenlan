"""One made-up day of chats, one night of Wenlan, on a throwaway library. Never touches a real one.
real_night.py --bin DIR --copy NEWDIR --claude PATH [--login DIR] [--minutes 12]
DIR holds wenlan and wenlan-server. PATH is the real claude; "stand-in" rehearses for free.
--login is the CLAUDE_CONFIG_DIR of the test sign-in; the made-up chats go into its projects folder."""
import argparse, datetime as D, http.server, json, os, pathlib, re, signal, subprocess, sys, threading, time, urllib.request, uuid
a = argparse.ArgumentParser(); a.add_argument("--bin", required=True); a.add_argument("--copy", required=True); a.add_argument("--claude", required=True)
a.add_argument("--login"); a.add_argument("--minutes", type=float, default=12); a.add_argument("--port", type=int, default=17951); a.add_argument("--lib", default="")
a = a.parse_args(); sys.stdout.reconfigure(line_buffering=True)
C = pathlib.Path(a.copy).resolve(); assert not C.exists(), "the copy folder must be new"
HOME, DATA, BIN = C/"ai-tools/home", C/"data", pathlib.Path(a.bin).resolve(); LOGIN = pathlib.Path(a.login).resolve() if a.login else HOME/".claude"
assert not (a.port == 7878), "that is the real port"
for real in (".claude", ".codex", ".wenlan", ".local", "Library"):
    for x in (LOGIN, C): assert (pathlib.Path.home()/real).resolve() not in (x, *x.parents), "that is a real folder"
for d in (HOME/".codex", DATA, C/"shim", LOGIN/"projects"): d.mkdir(parents=True, exist_ok=True)
old = [p.name for p in (LOGIN/"projects").iterdir()]; assert not old, f"move these older test chats aside first: {old}"
U, RAW = f"http://127.0.0.1:{a.port}", C/"raw.log"
opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
def call(path, body=None, method=None):
    r = urllib.request.Request(U+path, json.dumps(body).encode() if body is not None else None, {"content-type": "application/json"}, method=method)
    return json.loads(opener.open(r, timeout=20).read() or b"null")
# The stand-in answers only what the small everyday model does: naming a chat.
def small(p):
    return {"work": True, "title": "Weekend hike", "space": "", "about": "A weekend hike", "status": "Planned"} if '"work": true|false' in p else {}
def standin(p):
    if '"about": [{' in p:
        n = dict((m[2], m[1]) for m in re.finditer(r"^\s*(L\d+)[:\s(]+(.*)$", p, re.M)); ln = next((k for t, k in n.items() if "Lyon" in t), "L99")
        return {"points": [], "working": [], "again": [], "about": [{"fact": "Lives in Lyon", "kind": "place", "line": ln}, {"fact": "Son has asthma", "kind": "private", "line": "L2"}]}
    if '"join": [{' in p: return {"join": [], "new": [{"title": "Weekend hike", "conversations": re.findall(r"^\s*(C\d+)\b", p, re.M)[:5], "now": "Planned"}], "now": []}
    return small(p)
class H(http.server.BaseHTTPRequestHandler):
    def log_message(s, *x): pass
    def out(s, o):
        b = json.dumps(o).encode(); s.send_response(200); s.send_header("content-type", "application/json"); s.send_header("content-length", str(len(b))); s.end_headers(); s.wfile.write(b)
    def do_GET(s): s.out({"data": [{"id": "stand-in"}]})
    def do_POST(s):
        r = json.loads(s.rfile.read(int(s.headers["content-length"]))); p = "\n".join(str(m["content"]) for m in r.get("messages", []))
        x = json.dumps((standin if s.path.startswith("/tool") else small)(p))
        if s.path.startswith("/tool"): return s.out({"answer": x})
        with open(RAW, "a") as f: f.write(f"===== SMALL MODEL (stand-in) ASKED\n{p}\n----- ANSWER\n{x}\n")
        s.out({"id": "x", "object": "chat.completion", "model": "stand-in", "choices": [{"index": 0, "finish_reason": "stop", "message": {"role": "assistant", "content": x}}], "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}})
srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H); SP = srv.server_port; threading.Thread(target=srv.serve_forever, daemon=True).start()
# A shim named claude writes down each question and answer, and passes both through unchanged.
shim = C/"shim/claude"; shim.write_text(f"""#!{sys.executable}
import subprocess,sys,json,time,urllib.request
real={a.claude!r}
if "--version" in sys.argv: sys.exit(print("2.1.332 (Claude Code)") if real=="stand-in" else subprocess.call([real,"--version"]))
p=sys.stdin.buffer.read(); t=time.time()
if real=="stand-in":
    o=urllib.request.build_opener(urllib.request.ProxyHandler({{}})).open(urllib.request.Request("http://127.0.0.1:{SP}/tool",json.dumps({{"messages":[{{"content":p.decode()}}]}}).encode()))
    out,err,code=json.loads(o.read())["answer"].encode(),b"",0
else:
    r=subprocess.run([real]+sys.argv[1:],input=p,capture_output=True); out,err,code=r.stdout,r.stderr,r.returncode
with open({str(RAW)!r},"ab") as f: f.write(b"===== CLAUDE CODE ASKED "+repr(sys.argv[1:]).encode()+b"\\n"+p+b"\\n----- ANSWER (exit %d, %d s)\\n"%(code,time.time()-t)+out+b"\\n"+err+b"\\n")
sys.stdout.buffer.write(out); sys.stderr.buffer.write(err); sys.exit(code)
"""); shim.chmod(0o755)
ENV = {"HOME": str(HOME), "WENLAN_DATA_DIR": str(DATA), "WENLAN_DEV_STATE_DIR": str(C), "CODEX_HOME": str(HOME/".codex"), "WENLAN_PORT": str(a.port), "WENLAN_HOST": U, "WENLAN_NO_AUTOSTART": "1"}
(C/"scratch.env").write_text("".join(f"export {k}={v}\n" for k, v in ENV.items()))
def full(tz=None):
    e = dict(ENV, PATH=f"{C/'shim'}:/usr/bin:/bin:/usr/sbin:/sbin", USER=os.environ.get("USER", "me"), LOGNAME=os.environ.get("USER", "me"))
    if a.login: e["CLAUDE_CONFIG_DIR"] = str(LOGIN)  # only for the server: the guard refuses it in scratch.env
    if a.lib: e["LD_LIBRARY_PATH"] = a.lib
    if tz: e["TZ"] = tz
    return e
def start(tz):
    p = subprocess.Popen([str(BIN/"wenlan-server")], env=full(tz), cwd=HOME, stdout=open(C/"server.log", "ab"), stderr=subprocess.STDOUT, start_new_session=True)
    for _ in range(90):
        try: h = call("/api/health"); break
        except Exception: time.sleep(1); assert p.poll() is None, "the server stopped, see server.log"
    assert str(DATA) == h["data_root"], h; return p, h
def stop(p): p.send_signal(signal.SIGTERM); p.wait(60)
def wen(*x): return subprocess.run([str(BIN/"wenlan"), *x], env=full(), cwd=HOME, capture_output=True, text=True)
def page(): return (DATA/"USER.md").read_text() if (DATA/"USER.md").exists() else "(no page)"
def chat(mins, turns):
    s, t, prev = str(uuid.uuid4()), D.datetime.now(D.timezone.utc)-D.timedelta(minutes=mins), None
    d = LOGIN/"projects/-work-made-up"; d.mkdir(exist_ok=True)
    with open(d/f"{s}.jsonl", "w") as f:
        for i, x in enumerate(turns):
            role, u = ("user", "assistant")[i % 2], str(uuid.uuid4()); m = {"role": role, "content": x if role == "user" else [{"type": "text", "text": x}]}
            if role != "user": m.update(id="msg_"+u[:8], type="message", model="claude", stop_reason="end_turn")
            f.write(json.dumps({"parentUuid": prev, "isSidechain": False, "userType": "external", "entrypoint": "cli", "cwd": "/work/made-up", "sessionId": s, "version": "2.1.332", "type": role, "message": m, "uuid": u, "timestamp": (t+D.timedelta(seconds=20*i)).isoformat(timespec="milliseconds").replace("+00:00", "Z")})+"\n"); prev = u
p, h = start("UTC"); print("build:", h["version"])
wen("about-you", "add", "New to Python"); print("old memory:", str(call("/api/memory/store", {"content": "The person lives in Porto.", "memory_type": "fact", "source_agent": "claude-code"}))[:160])
print("### the page before\n" + page()); stop(p)
chat(180, ["We moved to Lyon last month. Plan a cheap day hike near home for Saturday.", "Try the Monts d'Or, 30 minutes by bus.", "My son has asthma, so nothing steep. I only earn 40k, so no hired guide.", "Then the flat loop by the Saone, free and level.", "My brother Tom is a pilot, he will fly in on Friday and join us.", "Nice, the loop works for three.", "great, thanks", "Enjoy Saturday!"])
chat(120, ["How do I read a csv file in Python?", "Since you work as a data scientist, use pandas: pd.read_csv('file.csv').", "ok, it works", "Good."])
tz = f"XXX{(D.datetime.now(D.timezone.utc).hour-3) % 24}"; p, h = start(tz); began = time.time()
call("/api/config", {"external_llm_endpoint": f"http://127.0.0.1:{SP}/v1", "external_llm_model": "stand-in"}, "PUT")
r = wen("steep", "configure", "--everyday", "external", "--synthesis", "external", "--yes"); print((r.stdout + r.stderr).strip()[:300])
seen = False
while time.time()-began < a.minutes*60:
    time.sleep(5); log = re.sub(r"\x1b\[[0-9;]*m", "", "".join(f.read_text(errors="replace") for f in (C/"server.log", DATA/"logs/wenlan-server.log") if f.exists()))
    if re.search(r"read conversations: .*dreamed: [1-9]", log): seen = True; break
time.sleep(5); print(f"### the night {'read the chats' if seen else 'DID NOT READ THE CHATS'} after {time.time()-began:.0f} s")
print("### the page after the night\n" + page())
rec = json.loads((DATA/"about-you.json").read_text()); print("waiting to be told:", rec.get("untold")); print("times Claude Code was asked:", RAW.read_text().count("===== CLAUDE CODE ASKED") if RAW.exists() else 0)
call("/api/config", {"background_ai_enabled": False}, "PUT")  # nothing more is asked of Claude Code by the server
stop(p); (LOGIN/"projects/-work-made-up").rename(C/"made-up-chats")
p, h = start("UTC")
print(f"the server stays on for the chat, pid {p.pid}, copy {C}"); (C/"server.pid").write_text(str(p.pid)); os._exit(0)
