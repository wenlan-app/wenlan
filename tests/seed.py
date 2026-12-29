"""Fills a scratch Wenlan with a made-up library and lets that Wenlan write its own synced folder.
usage: seed.py <http://127.0.0.1:port> <folder>"""
import json, sys, urllib.request, urllib.error, hashlib, pathlib, time
host, folder = sys.argv[1:3]
def send(method, path, body=None, agent="claude-code"):
    r = urllib.request.Request(host + path, json.dumps(body).encode() if body is not None else None, {"content-type": "application/json", "x-agent-name": agent}, method=method)
    try:
        return json.load(urllib.request.urlopen(r))
    except urllib.error.HTTPError as e:
        sys.exit(f"{method} {path}: {e.code} {e.read()[:500]}")
def memory(text, space, kind="fact", **more):
    return send("POST", "/api/memory/store", {"content": text, "space": space, "memory_type": kind, "source_agent": "claude-code", **more})["source_id"]
for name in ("Harbor Bakery", "Trip to Porto", "Home"):
    send("POST", "/api/spaces", {"name": name})
flour = memory("Harbor Bakery switched its flour supplier to Millstone Farm on November 3, because the old supplier raised prices by 18 percent.", "Harbor Bakery", "decision")
price = memory("From December 1 the sourdough loaf costs 7.50 dollars. The earlier plan of 6.90 dollars was dropped.", "Harbor Bakery", "decision")
memory("Rosa Lindqvist runs the morning shift at Harbor Bakery and holds the oven keys.", "Harbor Bakery")
memory("The oven repair contact is Tomas at Hearthline, phone extension 214.", "Harbor Bakery")
memory("Harbor Bakery's website goes live only after the allergen list is checked by Rosa.", "Harbor Bakery", "decision")
hotel = memory("The Porto hotel is Casa do Cedro, booked for March 14 to March 19, with free cancellation until March 7.", "Trip to Porto")
memory("In Porto, dinner on March 16 is at Taberna Lua at 20:00 for four people.", "Trip to Porto")
memory("The spare house key is with the neighbour Ines, in the blue tin.", "Home")
memory("家裡的備份硬碟放在書房第二層抽屜，每個月第一個星期日備份一次。", "Home")
memory("The boiler was last serviced on October 9. The next service is due in April.", "Home")
send("POST", "/api/pages", {"title": "Bakery opening plan", "space": "Harbor Bakery", "source_memory_ids": [flour, price], "content":
 "# Bakery opening plan\n\n## Flour\n\nHarbor Bakery buys its flour from Millstone Farm since November 3. [1]\n\n## Prices\n\nThe sourdough loaf costs 7.50 dollars from December 1. [2]\n\n## Hours\n\nThe shop opens at 7:00 on weekdays and 8:00 on Saturdays. It stays closed on Sundays."})
send("POST", "/api/pages", {"title": "Porto trip", "space": "Trip to Porto", "source_memory_ids": [hotel], "content":
 "# Porto trip\n\n## Hotel\n\nThe hotel is Casa do Cedro from March 14 to March 19. [1]\n\n## Packing\n\nBring the rain jackets and the paper maps. The tram pass is bought at São Bento station."})
root = pathlib.Path(folder); root.mkdir(parents=True, exist_ok=True)
print(send("POST", "/api/library/shared/sync", {"folder": str(root), "member_name": "Alex"}))
members = [m for m in root.glob("*/members/*") if m.is_dir()]
assert len(members) == 1, members
# Rules and skills need the person's own yes in the app, so these two are written in the same shape by hand.
def written(kind, part, text):
    raw = json.dumps({"parents": [], "text": text, "at": "2026-12-20T09:00:00Z", "from": "scratch"}, ensure_ascii=False).encode()
    d = members[0] / kind / part; d.mkdir(parents=True, exist_ok=True); (d / f"{hashlib.sha256(raw).hexdigest()}.wlv").write_bytes(raw)
written("rules", "shared", "# My working rules\n- Write prices in dollars with two decimals.\n- End every answer about the bakery with the name of the page or memory it came from.\n")
written("skills", "weekly-order", json.dumps({"SKILL.md": "---\nname: weekly-order\ndescription: Prepare the bakery's weekly flour order\n---\n1. Count the sacks left on Thursday.\n2. Order from Millstone Farm before Friday noon.\n3. Ask Rosa to confirm.\n"}))
