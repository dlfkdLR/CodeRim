from pathlib import Path
import subprocess, sys, json, os
root = Path(sys.argv[1])
helper = Path(sys.argv[2]).absolute()
env = dict(PATH=os.environ["PATH"], HOME=str(root/"home"), TMPDIR=str(root/"tmp"),
           CODERIM_PREVIEW_DATA_DIR=str(root))
full = root/"app-v1.json"
legacy = root/"only-two.json"
data = json.loads(full.read_text())
data["providers"] = [row for row in data["providers"] if row["enabled"]]
legacy.write_text(json.dumps(data))
def call(*args, source=full, status=0):
    result = subprocess.run([helper,*args,"--snapshot",source], cwd=root, env=env,
                            capture_output=True, text=True, timeout=5)
    assert result.returncode == status, (args, result.stderr, result.returncode)
    return json.loads(result.stdout) if "--json" in args and status==0 else result.stdout
catalog = call("providers", "--json")
assert len(catalog)==70
assert call("doctor","--json")["enabledProviders"]==2
for view in ["usage","limits","tokens"]:
    enabled = call(view,"--json")["providers"]
    all_rows = call(view,"--provider","all","--json")["providers"]
    assert len(enabled)==2 and len(all_rows)==70
    assert [r["localUsage"]["totals"]["today"]["totalTokens"] for r in enabled]==[1200,200]
    assert all(r["limits"]["state"]=="disabled" for r in all_rows[2:])
    for row in all_rows:
        assert call(view,"--provider",row["id"],"--json")["providers"][0]["id"]==row["id"]
    call(view,"--provider","copilot","--json",source=legacy,status=69)
    call(view,"--provider","copilot","--not-a-flag", status=64)
    print(view, len(enabled), len(all_rows), "single-id x70 ok, missing 69, invalid 64")
print("catalog",len(catalog),"doctor OK")
