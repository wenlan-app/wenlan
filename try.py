"""python3 try.py cases.jsonl : one JSON object per line with before, after,
kind and, if known, answer. Prints ask or go on for each, and the totals.
Build first: rustc -O --edition 2021 run.rs -o run"""
import collections, json, os, subprocess, sys
here = os.path.dirname(os.path.abspath(__file__))
cases = [json.loads(l) for l in open(sys.argv[1], encoding="utf-8") if l.strip()]
flat = lambda s: (s or "").replace("\n", "\\n")
given = "".join(flat(c.get("before")) + "\x1f" + flat(c.get("after")) + "\n" for c in cases)
out = subprocess.run([os.path.join(here, "run")], input=given, capture_output=True, text=True, check=True).stdout.splitlines()
assert len(out) == len(cases)
count = collections.Counter()
for n, (case, why) in enumerate(zip(cases, out), 1):
    said = "go on" if why == "None" else "ask"
    right = case.get("answer")
    count[(right, said)] += 1
    wrong = right and (right == "ask") != (said == "ask")
    print(case.get("id", n), said, "WRONG" if wrong else "", "" if why == "None" else why)
print(dict(count))
