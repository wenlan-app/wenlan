#!/usr/bin/env python3
"""Asks the on-device model last night's questions again, with the shipped
prompt (old) and the proposed one (new). Reads two JSON files, writes one.

replay.py cases.json out.json http://127.0.0.1:PORT [old|new|both]
THINKING_MODEL=1 for a model whose entry in on_device_models.rs has a thinking mode
(Qwen3.5), unset for Qwen3-4B-Instruct-2507.
cases.json: [{"name":..., "points":[{"text":..., "replaced":null}],
              "sentences":["...", ...], "wrong":["exact sentence that IS contradicted", ...]}]
"""
import json, os, re, sys, time, urllib.request

SYS = "You check whether new points contradict sentences of a note. Answer with JSON only."
HEAD = ("The new points below were just settled. Here is a note written before them. "
 "List only the sentences of the note that a new point clearly contradicts: the "
 "point says the opposite, or a different value for the same thing. Do not list a "
 "sentence a point merely adds to, rewords, or does not mention. A point that only "
 "considers, asks or suggests something contradicts nothing, and a sentence that "
 "tells what was so at an earlier date stays true. When unsure, list nothing.\n\n")
OLD = ("For each, give the sentence number, the point number, and the sentence "
 "as it should now read: one sentence, in the language of the original, with no "
 "[1]-style markers. Use an empty string when the sentence is simply no longer true "
 "and should go.\n\nAnswer with JSON only: "
 "{\"contradicted\": [{\"sentence\": 0, \"point\": 0, \"text\": \"...\"}]}. "
 "Answer {\"contradicted\": []} when nothing is contradicted.\n\nNew points:\n")
NEW = ("For each, give the sentence number, the point number, `was`: the words of the "
 "sentence that are now wrong, copied exactly from the sentence, `now`: the words of "
 "the point that say otherwise, copied exactly from the point, and `text`: the whole "
 "sentence as it should now read, one sentence, in the language of the original, with "
 "no [1]-style markers. Leave out a sentence for which the point does not say what is "
 "true instead.\n\nAnswer with JSON only: "
 "{\"contradicted\": [{\"sentence\": 0, \"point\": 0, \"was\": \"...\", \"now\": \"...\", \"text\": \"...\"}]}. "
 "Answer {\"contradicted\": []} when nothing is contradicted.\n\nNew points:\n")
ROOM = 3000

def parts(sentences):
    out, used = [], 0
    for i, s in enumerate(sentences):
        if s.startswith('#') or len(s) > ROOM: continue
        if out and len(out[-1]) < 120 and used + len(s) <= ROOM: out[-1].append((i, s)); used += len(s)
        else: out.append([(i, s)]); used = len(s)
    return out

def prompt(kind, part, points):
    p = HEAD + (OLD if kind == 'old' else NEW)
    for i, q in enumerate(points):
        p += f"P{i}: {q['text']}\n" + (f"    (it replaces: {q['replaced']})\n" if q.get('replaced') else '')
    return p + "\nSentences of the note:\n" + ''.join(f"S{i}: {s}\n" for i, s in part)

def ask(url, text):
    chat = f"<|im_start|>system\n{SYS}\n<|im_end|>\n<|im_start|>user\n{text}\n<|im_end|>\n<|im_start|>assistant\n" + ("<think>\n\n</think>\n\n" if os.environ.get("THINKING_MODEL") == "1" else "")
    body = json.dumps({"prompt": chat, "temperature": 0, "n_predict": 2000, "stop": ["<|im_end|>"]}).encode()
    req = urllib.request.Request(url + "/completion", body, {"Content-Type": "application/json"})
    return json.load(urllib.request.urlopen(req, timeout=300))["content"]

def main():
    cases, url = json.load(open(sys.argv[1])), sys.argv[3]
    kinds = ['old', 'new'] if len(sys.argv) < 5 or sys.argv[4] == 'both' else [sys.argv[4]]
    norm = lambda s: re.sub(r'\W+', '', s).lower()
    out = []
    for c in cases:
        for kind in kinds:
            for part in parts(c['sentences']):
                t = time.time(); raw = ask(url, prompt(kind, part, c['points'])); took = round(time.time() - t, 1)
                m = re.search(r'\{.*\}', raw, re.S); items = None
                try: items = json.loads(m[0])['contradicted']
                except Exception: pass
                row = dict(case=c['name'], prompt=kind, part=[part[0][0], part[-1][0]], seconds=took, raw=raw, items=[])
                for it in items or []:
                    try: s = c['sentences'][int(str(it['sentence']).lstrip('S'))]; q = c['points'][int(str(it['point']).lstrip('P'))]
                    except Exception: row['items'].append({'unreadable': it}); continue
                    text = it.get('text') or ''
                    grounded = bool(norm(it.get('was') or '')) and norm(it['was']) in norm(s) and bool(norm(it.get('now') or '')) and norm(it['now']) in norm(q['text'])
                    row['items'].append(dict(sentence=s, point=q['text'][:200], was=it.get('was'), now=it.get('now'), text=text,
                        text_key_present='text' in it, would='delete' if not text.strip() else ('nothing' if norm(text) == norm(s) else 'replace'),
                        grounded=grounded, really_contradicted=s in c.get('wrong', [])))
                out.append(row); json.dump(out, open(sys.argv[2], 'w'), ensure_ascii=False, indent=1)
    for kind in kinds:
        rows = [i for r in out if r['prompt'] == kind for i in r['items'] if 'would' in i]
        acts = [i for i in rows if i['would'] != 'nothing' and (kind == 'old' or (i['grounded'] and i['would'] == 'replace'))]
        want = sum(len(c.get('wrong', [])) for c in cases)
        hit = len({i['sentence'] for i in acts if i['really_contradicted']})
        print(kind, 'named', len(rows), 'delete', sum(i['would'] == 'delete' for i in rows), 'would act', len(acts),
              'of them wrongly', sum(not i['really_contradicted'] for i in acts), 'right', hit, 'of', want)

main()
