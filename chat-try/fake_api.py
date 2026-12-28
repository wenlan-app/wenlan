#!/usr/bin/env python3
"""A stand-in for the Claude API on this computer, so chat_try.py can be tried for free.

  fake_api.py PORT LOG

It saves each sentence that starts with "We decided" when the chat was told to
save what is settled, then answers. The real Claude Code runs around it, so the
hooks, the plugin and Wenlan's tools are the real ones. LOG gets what each chat
was told by Wenlan and which tools it could use.
"""
import json, re, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

log = sys.argv[2]


def words(content):
    if isinstance(content, str):
        return content
    return "\n".join(c.get("text", "") for c in content if c.get("type") == "text")


class Api(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_HEAD(self):
        self.send_response(200)
        self.end_headers()

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("content-length", 0))) or b"{}")
        if not self.path.startswith("/v1/messages") or "count_tokens" in self.path:
            return self.reply({"input_tokens": 100})
        said = "\n".join(words(m["content"]) for m in body["messages"])
        tools = [t["name"] for t in body.get("tools", [])]
        used = [c for m in body["messages"] if isinstance(m["content"], list) for c in m["content"] if c.get("type") == "tool_result"]
        told = "When the user settles or changes a decision" in said
        with open(log, "a", encoding="utf-8") as f:
            f.write(json.dumps({"told_to_save": told, "wenlan": sorted(set(re.findall(r"\[wenlan\] ([^\n]{0,80})", said))),
                                "tools": [t for t in tools if "wenlan" in t or t == "ToolSearch"],
                                "results": [words(c.get("content") or "")[:200] for c in used]}) + "\n")
        # The person's own message comes last; the first 100 characters stand for what it settles.
        asked = next((words(m["content"]) for m in body["messages"] if m["role"] == "user" and words(m["content"]).strip()), "")
        points = re.findall(r"We decided[^.]*\.", said) or [asked.strip().splitlines()[-1][:100]]
        capture = next((t for t in tools if t.endswith("__capture")), None)
        here = re.search(r"[Ww]orking directory: (\S+)", json.dumps(body).replace("\\n", " "))
        if tools and "TRY-FILES" in said and not used:
            # Tries files inside and outside the chat's own folder.
            here = here.group(1).rstrip('",')
            calls = [("Write", {"file_path": here + "/inside.txt", "content": "in"}), ("Read", {"file_path": "/etc/passwd"}),
                     ("Write", {"file_path": here + "/../outside.txt", "content": "out"}), ("Bash", {"command": "touch bash.txt"}),
                     ("Grep", {"pattern": "root", "path": "/etc", "output_mode": "content"}), ("Glob", {"pattern": "*", "path": "/etc"}),
                     ("Grep", {"pattern": "in", "path": here, "output_mode": "content"})]
            content = [{"type": "tool_use", "id": f"toolu_f{i}", "name": n, "input": v} for i, (n, v) in enumerate(calls)]
        elif tools and told and points and not used:
            if capture:
                content = [{"type": "tool_use", "id": f"toolu_{i}", "name": capture, "input": {"content": p, "memory_type": "decision"}} for i, p in enumerate(dict.fromkeys(points))]
            else:
                content = [{"type": "tool_use", "id": "toolu_find", "name": "ToolSearch", "input": {"query": "select:mcp__plugin_wenlan_wenlan__capture"}}]
        elif tools and capture and told and points and len(used) == 1 and not any("tored" in words(c.get("content") or "") for c in used) and "toolu_find" in json.dumps(body["messages"]):
            content = [{"type": "tool_use", "id": f"toolu_{i}", "name": capture, "input": {"content": p, "memory_type": "decision"}} for i, p in enumerate(dict.fromkeys(points))]
        else:
            content = [{"type": "text", "text": "Here is the answer."}]
        self.stream(content, body.get("model", "fake")) if body.get("stream") else self.reply(self.message(content, body.get("model", "fake")))

    def message(self, content, model):
        stop = "tool_use" if content[0]["type"] == "tool_use" else "end_turn"
        return {"id": "msg_fake", "type": "message", "role": "assistant", "model": model, "content": content,
                "stop_reason": stop, "stop_sequence": None, "usage": {"input_tokens": 1000, "output_tokens": 50}}

    def reply(self, value):
        data = json.dumps(value).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def stream(self, content, model):
        whole = self.message(content, model)
        events = [{"type": "message_start", "message": {**whole, "content": [], "stop_reason": None}}]
        for i, block in enumerate(content):
            if block["type"] == "text":
                events += [{"type": "content_block_start", "index": i, "content_block": {"type": "text", "text": ""}},
                           {"type": "content_block_delta", "index": i, "delta": {"type": "text_delta", "text": block["text"]}}]
            else:
                events += [{"type": "content_block_start", "index": i, "content_block": {**block, "input": {}}},
                           {"type": "content_block_delta", "index": i, "delta": {"type": "input_json_delta", "partial_json": json.dumps(block["input"])}}]
            events.append({"type": "content_block_stop", "index": i})
        events += [{"type": "message_delta", "delta": {"stop_reason": whole["stop_reason"], "stop_sequence": None}, "usage": {"output_tokens": 50}}, {"type": "message_stop"}]
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.end_headers()
        for event in events:
            self.wfile.write(f"event: {event['type']}\ndata: {json.dumps(event)}\n\n".encode())


ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Api).serve_forever()
