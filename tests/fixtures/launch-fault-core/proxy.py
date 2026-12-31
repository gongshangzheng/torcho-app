#!/usr/bin/env python3
"""A real herdr-core connection with controllable terminal.run faults.

The app spawns this as its `hc connect`. This spawns the real core named by
HC_TEST_CORE, forwards its hello and framed stream, and can withhold, delay,
or rewrite terminal.run replies from a JSON scenario file. It logs run and
kill requests so the test can prove that a launch was not repeated or killed.
"""

import json
import os
import struct
import subprocess
import sys
import threading
import time


def read_exact(stream, count):
    data = b""
    while len(data) < count:
        chunk = stream.read(count - len(data))
        if not chunk:
            return None
        data += chunk
    return data


def read_frame(stream):
    header = read_exact(stream, 9)
    if header is None:
        return None
    channel, kind, length = struct.unpack("<IBI", header)
    payload = read_exact(stream, length) if length else b""
    if payload is None:
        return None
    return channel, kind, payload


def encode_frame(channel, kind, payload):
    return struct.pack("<IBI", channel, kind, len(payload)) + payload


scenario_path = sys.argv[1]
with open(scenario_path, encoding="utf-8") as handle:
    scenario = json.load(handle)
real_core = os.environ["HC_TEST_CORE"]
log_path = scenario.get("log")
log = open(log_path, "a", encoding="utf-8") if log_path else None
plans = list(scenario.get("runs", []))

app_in = sys.stdin.buffer
app_out = sys.stdout.buffer
output = threading.Lock()
core = subprocess.Popen(
    [real_core, "connect"],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    stderr=sys.stderr,
)

hello = app_in.readline()
if not hello:
    sys.exit(1)
core.stdin.write(hello)
core.stdin.flush()
reply = core.stdout.readline()
if not reply:
    sys.exit(1)
with output:
    app_out.write(reply)
    app_out.flush()


def log_request(record):
    if log:
        log.write(json.dumps(record, sort_keys=True) + "\n")
        log.flush()


def pump_core():
    while True:
        frame = read_frame(core.stdout)
        if frame is None:
            break
        with output:
            app_out.write(encode_frame(*frame))
            app_out.flush()


threading.Thread(target=pump_core, daemon=True).start()
run_index = 0
try:
    while True:
        frame = read_frame(app_in)
        if frame is None:
            break
        channel, kind, payload = frame
        if channel == 0 and kind == 0:
            try:
                request = json.loads(payload)
            except json.JSONDecodeError:
                request = None
            method = request.get("method") if request else None
            if method == "terminal.run":
                plan = plans[run_index] if run_index < len(plans) else {}
                run_index += 1
                params = request.get("params") or {}
                log_request({
                    "method": method,
                    "on": params.get("on"),
                    "forward": plan.get("forward", True),
                    "error": "error" in plan,
                    "result": "result" in plan,
                })
                if "error" in plan or "result" in plan:
                    reply = {"jsonrpc": "2.0", "id": request.get("id")}
                    if "error" in plan:
                        reply["error"] = plan["error"]
                    else:
                        reply["result"] = plan["result"]
                    with output:
                        app_out.write(encode_frame(0, 0, (json.dumps(reply) + "\n").encode()))
                        app_out.flush()
                delay = plan.get("delay_ms", 0)
                if delay:
                    time.sleep(delay / 1000)
                if not plan.get("forward", True):
                    continue
            elif method == "terminal.kill":
                log_request({"method": method})
        core.stdin.write(encode_frame(channel, kind, payload))
        core.stdin.flush()
finally:
    try:
        core.stdin.close()
    except (BrokenPipeError, OSError):
        pass
    try:
        core.wait(timeout=5)
    except subprocess.TimeoutExpired:
        core.terminate()
