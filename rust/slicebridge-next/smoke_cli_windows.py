"""Windows acceptance: registry-backed CLI help and backward-compatible aliases."""
from pathlib import Path
import json
import subprocess

root = Path(__file__).resolve().parent
exe = root / "target/debug/slicebridge-next-cli.exe"
def cli(*args):
    return subprocess.run([str(exe), *args], capture_output=True, text=True, timeout=20)

listed = json.loads(cli("commands").stdout)
help_ = cli("help", "project-inspect")
assert help_.returncode == 0
assert json.loads(help_.stdout) == next(t for t in listed if t["name"] == "project_inspect")
assert json.loads(cli("schema", "project_inspect").stdout) == json.loads(help_.stdout)
assert cli("help", "no-such-command").returncode != 0
fixture = root.parent.parent / "tests/fixtures/bambu-one-color.3mf"
args = json.dumps({"source": str(fixture)})
a = cli("call", "project_inspect", args)
b = cli("call", "project-inspect", args)
assert a.returncode == b.returncode == 0 and json.loads(a.stdout) == json.loads(b.stdout)
print("CLI_HELP_AND_ALIASES_PASS")
