#!/usr/bin/env python3
"""`NATIVE_FIX=.. TOKIO_FIX=.. [SHAPE=a2a] [ASKED="100000"] with_fix.py` with the arguments of `../overload/run.py`: that
runner with each arrangement measured twice, on the servers as built and on servers built with repoll.py applied."""
import pathlib

source = pathlib.Path(__file__).resolve().parent.parent / "overload" / "run.py"
text = source.read_text()
start = text.index("ARMS = {")
end = text.index("}\n", start) + 2
text = text[:start] + """FIX_NATIVE, FIX_TOKIO = os.environ["NATIVE_FIX"], os.environ["TOKIO_FIX"]
ARMS = {}
for name, native, tokio in (("", NATIVE, TOKIO), ("-fix", FIX_NATIVE, FIX_TOKIO)):
    ARMS[f"native-default{name}"] = f"{native}:default"
    ARMS[f"native-mixed-compute{name}"] = f"{native}:default,SUMMON=any"
    ARMS[f"native-mixed-compute-2{name}"] = f"{native}:default,CANDIDATE=worker-local-slots,TURN=adaptive:50"
    ARMS[f"tokio-default{name}"] = tokio
    ARMS[f"tokio-inplace{name}"] = f"{tokio},EVENT_INTERVAL=7,TURUL_RPC_BLOCK_IN_PLACE=1"
""" + text[end:]
for old, new in (('loads = {**AGENT[f"mcp-long-{rate // 1000}k"], "probe": PROBE}',
                  'loads = {**AGENT[f"{os.environ.get(\'SHAPE\', \'mcp-long\')}-{rate // 1000}k"], "probe": PROBE}'),
                 ('for rate in ((60_000, 100_000) if STUDY == "steady" else (50_000,)):',
                  'for rate in map(int, os.environ.get("ASKED", "60000 100000").split()):'),
                 ('"case": f"mcp-long-{rate // 1000}k"',
                  '"case": f"{os.environ.get(\'SHAPE\', \'mcp-long\')}-{rate // 1000}k"')):
    assert text.count(old) == 1, old
    text = text.replace(old, new)
exec(compile(text, str(source), "exec"))
