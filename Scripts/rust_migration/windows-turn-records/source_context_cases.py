"""Compare per-source project context and reopen its SQLite records across versions."""
import base64
import datetime as dt
import hashlib
import json
import sqlite3
import subprocess


def fixtures():
    def enc(obj):
        return json.dumps(obj, ensure_ascii=False, separators=(",", ":")).encode()

    def event(kind,model="gpt-5",cwd=r"C:\projects\fixture",dt="2026-09-10T10:12:30.1234567-07:00",**extra):
        return enc(dict(type=kind, timestamp=dt, payload=dict(id="fixture", model=model, cwd=cwd, **extra)))

    groups = {}
    utf=['',None,'a','동해/개발','ab\x7f','a\t','m'*256,'n'*257,'q'*512,'z'*513,{'text':1},'./foo[1]','work 😀','x\\y','a\u0085b']
    dates=['2026-01-02T12:01:03.1234567+05:45','2026-09-01','1966-03-02 08:12:43-08:00',None,{'x':1},'fail','Mon, 02 Mar 2026 12:00:00 GMT','\x7f',' '+' '*513+'2001-02-03']
    groups['text']=[[event('session_meta',m,utf[(2*i+d)%len(utf)],dt),event('turn_context',utf[(i+1)%len(utf)],m,dt),event('session_meta',cwd='wrong')] for i,m in enumerate(utf) for d,dt in enumerate(dates)]
    groups['shapes']=[[line] for line in [b'{"type":"turn_context","payload":[1]}',b'{"type":"session_meta","payload":{}}',b'{"type":"turn_context","payload":{"model":"x","model":"y"}}',b'{"type":"session_meta","payload":{"cwd":"\\ud800"}}',b'{"type":"turn_context","payload":{"id":"\\ud800","cwd":""}}',b'{"type":"turn_context","payload":{"model":"a"},"other":'+b'{'*65+b'}'*65+b'}',b'{"type":"turn_context","payload":null}',b'{"type":"turn_context","payload":{"cwd":"\\udcff"}}', b'["turn_context",1]', b'{"type":"turn_context",',event('session_meta',subagent_history_start_ordinal='0003')]]
    groups['cost-short']=[[event('session_meta')]]
    groups['cost-windows-turns']=[[event('session_meta')]+[event('turn_context',cwd='C:\\projects\\fixture',turn_id=str(i),sandbox_policy={'mode':'read'}) for i in range(24)]]
    groups['cost-ascii-turns']=[[event('session_meta',cwd='/repo')]+[event('turn_context',cwd='/repo/'+str(i)) for i in range(24)]]
    groups['cost-unrelated']=[[enc(dict(type='response_item',payload=dict(type='message',role='assistant',content='ignore')))]*24]
    markers = ["input_image", "session_meta", "turn_context", "token_count", "task_started"]
    groups["raw-markers"] = []
    for count in [0, 31, 32, 33, 80]:
        for marker in markers:
            noise = enc(dict(type="response_item", payload=["_" * count, marker]))
            damaged = noise[:-2]
            groups["raw-markers"].append([event("session_meta"), noise, damaged])
    groups["cost-prose"] = [[enc(dict(type="response_item", payload={"text": "A short synthetic paragraph. " * 150}))] * 12]
    groups["cost-dense-underscores"] = [[enc(dict(type="response_item", payload=["a_b"] * 100))] * 12]
    return {name: [[base64.b64encode(row).decode() for row in batch] for batch in group]
            for name, group in groups.items()}


def compare(binaries, directory, env):
    def run(side, *args):
        return json.loads(subprocess.check_output(["dotnet", binaries[side], *args], env=env))

    query = directory / "source-context-cases.json"
    query.write_text(json.dumps(fixtures()), encoding="utf8")
    states = None
    timing = {side: [] for side in binaries}
    for i in range(len(binaries)):
        order = list(binaries)
        for side in order[i:] + order[:i]:
            current = run(side, "--source-context", query)
            assert states is None or current["states"] == states, (side, "source context changed")
            states = current["states"]
            timing[side].append(current["samples"])
    counts = {key: len(items) for key, items in states.items()}
    emitted = sum(len(item.get("Events", [])) for items in states.values() for item in items)
    assert emitted >= 950 and any((item.get("Details", {}).get("ProjectObservedAt") or "").endswith("+05:45") for item in states["text"])
    shape_digest = hashlib.sha256(json.dumps(states, sort_keys=True, separators=(",", ":")).encode()).hexdigest()

    stamp = dt.datetime.now(dt.timezone(dt.timedelta(hours=5, minutes=45))).replace(microsecond=0) - dt.timedelta(minutes=5)
    def header(kind, i):
        return dict(type=kind, timestamp=(stamp+dt.timedelta(seconds=i)).isoformat(),
                    payload=dict(id="context-fixture", model="model-"+str(i), cwd="C:\\work\\"+["base","복원","apple","B"][i]))
    lines = [header("session_meta", 0)]
    plans = [["public", "candidate", "public"], ["candidate", "public", "candidate"]]
    if "previous" in binaries:
        plans.append(["previous", "candidate", "previous"])
    for i in range(1, 4):
        lines += [header("turn_context", i), dict(type="event_msg", ordinal=i, timestamp=(stamp+dt.timedelta(seconds=i)).isoformat(),
            payload=dict(type="token_count", info=dict(
                last_token_usage=dict(input_tokens=15, cached_input_tokens=2, output_tokens=6),
                total_token_usage=dict(input_tokens=15*i, cached_input_tokens=2*i, output_tokens=6*i))))]
    reference = None
    receipts = []
    for index, plan in enumerate(plans):
        root = directory / ("context-journey-" + str(index))
        logs = root / "logs"
        logs.mkdir(parents=True)
        dbpath = root / "history.sqlite"
        steps = []
        for side, linecount in zip(plan, [3, 7, 7]):
            (logs / "rollout-fixture.jsonl").write_text("".join(json.dumps(r, ensure_ascii=False)+"\n" for r in lines[:linecount]), encoding="utf8")
            result = run(side, "--source-context-import", logs, dbpath)
            with sqlite3.connect(dbpath) as db:
                events = db.execute("SELECT id,model,project,projectId FROM events ORDER BY time,id").fetchall()
                session = db.execute("SELECT id,started,project,projectTime FROM session_metadata ORDER BY id").fetchall()
                assert db.execute("PRAGMA integrity_check").fetchone() == ("ok",)
            count = (linecount - 1) // 2
            assert result["rows"] == count == len(events) and len(session) == 1
            assert [r[2] for r in events] == ["복원","apple","B"][:count] and session[0][2] == events[-1][2]
            assert all(len(r[3]) == 64 for r in events)
            digest = hashlib.sha256(json.dumps([events,session],separators=(",",":")).encode()).hexdigest()
            steps.append(dict(events=count,project=session[0][2],sha256=digest))
        assert steps[1] == steps[2] and (reference is None or steps == reference)
        reference = steps
        receipts.append(dict(versions=plan,stored=steps))
    return dict(cases=counts,events=emitted,sha256=shape_digest,timing=timing,storage=receipts)
