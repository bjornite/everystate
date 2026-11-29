#!/usr/bin/env python3
"""Reproduce the twamp-light analysis.

Model checks and ΔQ run under everystate (the release binary if it has been
built, otherwise the WebAssembly build shipped in this repository). The live
section drives the getCUJO/twamp-light binaries. Those are not vendored: build
them yourself and point TWAMP_CLIENT and TWAMP_SERVER at them, or pass --live
when they are at /tmp/twamp-build/. --no-live skips that section.

Exit status is 0 when every expected verdict holds.
"""

from __future__ import annotations

import argparse
import json
import os
import socket
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
ES_RELEASE = REPO / "target" / "release" / "everystate"

# (config, module, expected status, expected invariant name or None)
CHECKS = [
    ("TwampAccount.cfg", "TwampAccount.tla", "ok", None),
    ("TwampAccount_DoubleLoss.cfg", "TwampAccount.tla", "invariant", "NoDoubleCount"),
    ("TwampAccount_DupSteal.cfg", "TwampAccount.tla", "invariant", "NoStolen"),
    ("TwampAccount_Startup.cfg", "TwampAccount.tla", "invariant", "Classified"),
    ("TwampAccount_EarlySend.cfg", "TwampAccount.tla", "invariant", "Classified"),
    ("TwampAccount_MissedSend.cfg", "TwampAccount.tla", "invariant", "HonestLoss"),
    ("TwampPartial.cfg", "TwampPartial.tla", "ok", None),
    ("TwampPartial_Split.cfg", "TwampPartial.tla", "invariant", "NoFwdSampleAndLoss"),
    ("TwampReflect_Copy.cfg", "TwampReflect.tla", "ok", None),
    ("TwampReflect_CopyIndependent.cfg", "TwampReflect.tla", "invariant", "StepsByOne"),
    ("TwampReflect_Counter.cfg", "TwampReflect.tla", "ok", None),
    ("TwampCorrelate_Copy.cfg", "TwampCorrelate.tla", "ok", None),
    ("TwampCorrelate_Counter.cfg", "TwampCorrelate.tla", "invariant", "Matched"),
    ("TwampTime.cfg", "TwampTime.tla", "ok", None),
    ("TwampTime_Step.cfg", "TwampTime.tla", "invariant", "NoWrappedRtt"),
    ("TwampSkew.cfg", "TwampSkew.tla", "ok", None),
    ("TwampSkew_Offset.cfg", "TwampSkew.tla", "invariant", "DigestCountsLoss"),
    ("TwampThreshold.cfg", "TwampThreshold.tla", "ok", None),
    ("TwampThreshold_Long.cfg", "TwampThreshold.tla", "invariant", "NotReclassified"),
    ("TwampSize.cfg", "TwampSize.tla", "ok", None),
    ("TwampSize_Drop.cfg", "TwampSize.tla", "invariant", "Reflected"),
    ("TwampWrap.cfg", "TwampWrap.tla", "ok", None),
    ("TwampWrap_Unbounded.cfg", "TwampWrap.tla", "invariant", "NoAlias"),
    ("TwampMulti.cfg", "TwampMulti.tla", "ok", None),
    ("TwampMulti_Alias.cfg", "TwampMulti.tla", "invariant", "NoAlias"),
    ("TwampMulti_Balance.cfg", "TwampMulti.tla", "invariant", "Balances"),
    ("TwampLegacy.cfg", "TwampLegacy.tla", "ok", None),
    ("TwampLegacy_Contract.cfg", "TwampLegacy.tla", "invariant", "TimeoutRecordsLoss"),
    ("TwampJson.cfg", "TwampJson.tla", "invariant", "DurationSane"),
    ("TwampColumns.cfg", "TwampColumns.tla", "invariant", "SentColumnHonest"),
]

DELTAQ = [
    ("TwampTrigger.cfg", "TwampTrigger.tla"),
    ("TwampTrigger_Wifi.cfg", "TwampTrigger.tla"),
    ("TwampTrigger_Loss.cfg", "TwampTrigger.tla"),
    ("TwampStartup.cfg", "TwampStartup.tla"),
]


def everystate() -> list[str]:
    env = os.environ.get("EVERYSTATE_BIN")
    if env:
        return [env]
    if ES_RELEASE.is_file():
        return [str(ES_RELEASE)]
    return ["node", str(REPO / "bin" / "everystate.mjs")]


def run_es(args: list[str]) -> tuple[int, dict]:
    proc = subprocess.run(
        everystate() + args, cwd=HERE, capture_output=True, text=True
    )
    lines = [ln for ln in proc.stdout.splitlines() if ln.startswith("{")]
    if not lines:
        sys.stderr.write(proc.stdout)
        sys.stderr.write(proc.stderr)
        raise SystemExit(f"everystate produced no JSON for: {' '.join(args)}")
    return proc.returncode, json.loads(lines[-1])


def check_models() -> None:
    print("model checks")
    for cfg, tla, status, name in CHECKS:
        code, result = run_es(["-config", cfg, "-json", tla])
        got = result.get("status")
        got_name = result.get("name")
        ok = got == status and (name is None or got_name == name)
        if status == "ok":
            ok = ok and code == 0
        else:
            ok = ok and code == 12
        mark = "ok" if ok else "FAIL"
        extra = f" {got_name}" if got_name else ""
        distinct = result.get("distinct")
        print(f"  {mark:4} {cfg:40} {got}{extra}  states={distinct}")
        if not ok:
            raise SystemExit(f"{cfg}: expected {status} {name}, got {got} {got_name} exit {code}")


def p_later(pmf: list[float], dt: float, gap: float) -> float:
    """P(D2 > D1 + gap) for two independent draws of a delivered sample.

    pmf is the on-grid mass; it is renormalised so this is conditional on
    the outcome landing on the grid. everystate has no operator for this
    comparison. -traces checks the pmf; this function is the comparison.
    """
    total = sum(pmf)
    if total <= 0:
        return 0.0
    prob = [x / total for x in pmf]
    cdf = []
    acc = 0.0
    for x in prob:
        acc += x
        cdf.append(acc)
    gap_bins = int(round(gap / dt))
    later = 0.0
    for i, pi in enumerate(prob):
        j = i + gap_bins
        # P(D > (i + gap_bins) * dt) = 1 - CDF at that bin.
        if j >= len(cdf):
            tail = 0.0
        else:
            tail = 1.0 - cdf[j]
        later += pi * tail
    return later


def check_deltaq(traces: int) -> None:
    print(f"\nΔQ  (-traces {traces}, seed 1)")
    for cfg, tla in DELTAQ:
        extra = ["-traces", str(traces), "-seed", "1"] if traces else []
        _, result = run_es(["deltaq", "-config", cfg, *extra, "-json", tla])
        sim = result.get("simulation") or {}
        err = sim.get("maxAbsCdfError")
        err_s = f"{err:.4f}" if isinstance(err, (int, float)) else "n/a"
        print(f"  {cfg}")
        print(
            f"    P(reach)={result['success']:.4f}  P(never)={result['failure']:.4f}"
            f"  Monte Carlo |CDF error|={err_s}"
        )
        for dl in result["deadlines"]:
            delivered_after = result["success"] - dl["within"]
            print(
                f"    T={dl['t']:<6}  CDF={dl['within']:.4f}"
                f"  P(not by T)={dl['timeout']:.4f}"
                f"  P(delivered and later than T)={delivered_after:.4f}"
            )
        qs = ", ".join(
            f"{int(q['p']*100)}%={q['t'] if q['t'] is not None else 'tail'}"
            for q in result["quantiles"]
        )
        print(f"    quantiles {qs}")
        later = p_later(result["pmf"], result["dt"], 1.0)
        print(f"    P(second copy arrives > 1 ms after the first | both on the grid)={later:.4f}")
        if traces >= 4000 and (err is None or err >= 0.04):
            raise SystemExit(f"{cfg}: Monte Carlo is not close to the analytic CDF ({err})")
        if result["code"] != 0:
            raise SystemExit(f"{cfg}: deltaq exit {result['code']}")


# ---- live checks against the C++ client ------------------------------------

def binaries() -> tuple[str, str] | None:
    client = os.environ.get("TWAMP_CLIENT", "/tmp/twamp-build/twamp-light-client")
    server = os.environ.get("TWAMP_SERVER", "/tmp/twamp-build/twamp-light-server")
    if Path(client).is_file() and Path(server).is_file():
        return client, server
    return None


def free_port() -> int:
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
    sock.close()
    return port


class Proc:
    def __init__(self, argv: list[str]):
        self.proc = subprocess.Popen(
            argv, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
        )

    def stop(self) -> tuple[str, str]:
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                out, err = self.proc.communicate(timeout=2)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                out, err = self.proc.communicate()
        else:
            out, err = self.proc.communicate()
        return out, err


def ntp_shift(ts: bytes, seconds: int) -> bytes:
    sec = (int.from_bytes(ts[:4], "big") + seconds) & 0xFFFFFFFF
    return sec.to_bytes(4, "big") + ts[4:8]


def forge_reply(request: bytes, shift_seconds: int) -> bytes:
    """Reflector packet. shift_seconds is added to the client stamp to make
    the server clock. Negative shift is a server that is behind."""
    if len(request) < 14:
        raise RuntimeError("request shorter than a TWAMP sender header")
    seq = request[0:4]
    client_ts = request[4:12]
    err = request[12:14]
    server_ts = ntp_shift(client_ts, shift_seconds)
    # 42-byte header, then pad out to the request length.
    header = b"".join(
        [
            seq,             # sequence = sender sequence (stateless copy)
            server_ts,       # reflector send timestamp
            b"\x80\x01",     # error estimate, S = 1
            b"\x00\x00",
            server_ts,       # receive timestamp
            seq,             # sender sequence
            client_ts,       # sender timestamp
            err,
            b"\x00\x00",
            b"\xff",         # ttl
            b"\x00",         # tos
        ]
    )
    if len(header) != 42:
        raise RuntimeError(f"header is {len(header)} bytes, expected 42")
    pad = max(0, len(request) - len(header))
    return header + bytes(pad)


def run_client(client: str, port: int, extra: list[str], timeout: float) -> tuple[str, str]:
    argv = [
        client, "-l", "64", "-a", "127.0.0.1",
        *extra, f"127.0.0.1:{port}",
    ]
    proc = subprocess.run(argv, capture_output=True, text=True, timeout=timeout)
    return proc.stdout, proc.stderr


def digest_numbers(text: str) -> tuple[int | None, int | None]:
    sent = lost = None
    for line in text.splitlines():
        if line.startswith("Packets sent:"):
            sent = int(line.split(":")[1].strip())
        elif line.startswith("Packets lost:"):
            lost = int(line.split(":")[1].strip())
    return sent, lost


def raw_rows(text: str) -> list[list[str]]:
    rows = []
    for line in text.splitlines():
        parts = line.split(",")
        if len(parts) >= 6 and parts[0].isdigit():
            rows.append(parts)
    return rows


def serve_forever(port: int, handler) -> Proc:
    """A UDP responder in a short Python process. handler(request) -> list of
    (delay_seconds, response) or None to drop."""
    code = r"""
import socket, sys, time
port = int(sys.argv[1])
mode = sys.argv[2]
shift = int(sys.argv[3])
sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
sock.bind(("127.0.0.1", port))
sock.settimeout(0.2)
deadline = time.monotonic() + 30
seen = {}
def ntp_shift(ts, seconds):
    sec = (int.from_bytes(ts[:4], "big") + seconds) & 0xFFFFFFFF
    return sec.to_bytes(4, "big") + ts[4:8]
def forge(request, shift):
    seq, client_ts, err = request[0:4], request[4:12], request[12:14]
    server_ts = ntp_shift(client_ts, shift)
    header = b"".join([seq, server_ts, b"\x80\x01", b"\x00\x00", server_ts,
                       seq, client_ts, err, b"\x00\x00", b"\xff", b"\x00"])
    return header + bytes(max(0, len(request) - 42))
while time.monotonic() < deadline:
    try:
        data, addr = sock.recvfrom(2048)
    except socket.timeout:
        continue
    seq = int.from_bytes(data[0:4], "big")
    seen[seq] = seen.get(seq, 0) + 1
    if mode == "drop":
        print(f"drop {seq}", flush=True)
        continue
    reply = forge(data, shift)
    if mode == "dup" and seq == 0:
        sock.sendto(reply, addr)
        sock.sendto(reply, addr)
        print(f"dup {seq}", flush=True)
    elif mode == "delay" and seq == 1:
        time.sleep(1.5)
        sock.sendto(reply, addr)
        print(f"delayed {seq}", flush=True)
    elif mode == "late":
        time.sleep(1.5)
        sock.sendto(reply, addr)
        print(f"late {seq}", flush=True)
    else:
        sock.sendto(reply, addr)
        print(f"reflect {seq}", flush=True)
"""
    # The combined dup+delay case is two behaviours; the caller picks mode.
    return Proc([sys.executable, "-c", code, str(port), handler, "0"])


def live_late(client: str) -> None:
    port = free_port()
    responder = serve_forever(port, "late")
    try:
        out, err = run_client(
            client, port,
            ["-n", "4", "-t", "1", "-i", "400", "--constant-inter-packet-delay",
             "--print-format", "raw", "--print-digest"],
            timeout=20,
        )
    finally:
        resp_out, _ = responder.stop()
    rows = raw_rows(out)
    by_id: dict[str, list[list[str]]] = {}
    for row in rows:
        by_id.setdefault(row[0], []).append(row)
    doubled = [
        i for i, group in by_id.items()
        if len(group) >= 2
        and any(g[5] == "0" for g in group)  # a row with no client receive
        and any(g[2] == "0" for g in group)  # a later row with no client send
    ]
    sent, lost = digest_numbers(out)
    print(f"  late-reply: sent={sent} lost={lost} doubled_ids={doubled}")
    print(f"    responder: {resp_out.strip().replace(chr(10), ' ')}")
    if not doubled or lost is None or sent is None or lost <= sent:
        sys.stderr.write(out + "\n" + err + "\n")
        raise SystemExit("late-reply repro did not double-count a probe")


def live_steal(client: str) -> None:
    """Both probes are sent before any reply. Then probe 0's reply is
    delivered twice, and probe 1's reply a second and a half later, still
    inside the 3 s timeout. The duplicate fills received_packets after
    sending has finished, so the receiver leaves its loop and never reads
    probe 1. A receiver that ignored duplicates would still be waiting."""
    port = free_port()
    code = r"""
import socket, sys, time
port = int(sys.argv[1])
sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
sock.bind(("127.0.0.1", port))
sock.settimeout(0.2)
def forge(request):
    seq, client_ts, err = request[0:4], request[4:12], request[12:14]
    header = b"".join([seq, client_ts, b"\x80\x01", b"\x00\x00", client_ts,
                       seq, client_ts, err, b"\x00\x00", b"\xff", b"\x00"])
    return header + bytes(max(0, len(request) - 42))
got = {}
deadline = time.monotonic() + 5
while len(got) < 2 and time.monotonic() < deadline:
    try:
        data, addr = sock.recvfrom(2048)
    except socket.timeout:
        continue
    seq = int.from_bytes(data[0:4], "big")
    got[seq] = (data, addr)
# Sending has finished (the client waits only 50 ms between the two sends).
time.sleep(0.3)
reply0 = forge(got[0][0])
sock.sendto(reply0, got[0][1])
sock.sendto(reply0, got[0][1])
print("dup 0", flush=True)
time.sleep(1.5)
sock.sendto(forge(got[1][0]), got[1][1])
print("delayed 1", flush=True)
time.sleep(3)
"""
    responder = Proc([sys.executable, "-c", code, str(port)])
    try:
        out, err = run_client(
            client, port,
            ["-n", "2", "-t", "3", "-i", "50", "--constant-inter-packet-delay",
             "--print-format", "raw", "--print-digest"],
            timeout=20,
        )
    finally:
        resp_out, _ = responder.stop()
    sent, lost = digest_numbers(out)
    recv_of = {row[0]: row[5] for row in raw_rows(out)}
    print(f"  duplicate-steal: sent={sent} lost={lost} client_recv_by_id={recv_of}")
    print(f"    responder: {resp_out.strip().replace(chr(10), ' ')}")
    # Probe 1 was reflected after the duplicate, inside the timeout, and the
    # client recorded no receive timestamp for it.
    stolen = recv_of.get("1") == "0" and lost is not None and lost >= 1
    if not stolen or "delayed 1" not in resp_out:
        sys.stderr.write(out + "\n" + err + "\n" + resp_out + "\n")
        raise SystemExit("duplicate-steal repro did not drop the second probe")


def live_skew(client: str) -> None:
    port = free_port()
    responder = Proc([sys.executable, "-c", SKEW_RESPONDER, str(port)])
    try:
        out, _err = run_client(
            client, port,
            ["-n", "1", "-t", "2", "-i", "100", "--constant-inter-packet-delay",
             "--print-format", "raw", "--print-digest"],
            timeout=15,
        )
    finally:
        responder.stop()
    rows = raw_rows(out)
    sent, lost = digest_numbers(out)
    answered = bool(rows) and all(cell != "0" for cell in rows[0][2:6])
    print(f"  clock-offset: sent={sent} lost={lost} raw_all_stamps_nonzero={answered}")
    if not answered or lost != 1:
        sys.stderr.write(out + "\n")
        raise SystemExit("clock-offset repro did not record a received probe as a loss")


SKEW_RESPONDER = r"""
import socket, sys
port = int(sys.argv[1])
sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
sock.bind(("127.0.0.1", port))
sock.settimeout(5)
data, addr = sock.recvfrom(2048)
ts = data[4:12]
sec = (int.from_bytes(ts[:4], "big") - 1) & 0xFFFFFFFF
server_ts = sec.to_bytes(4, "big") + ts[4:8]
header = b"".join([
    data[0:4], server_ts, b"\x80\x01", b"\x00\x00", server_ts,
    data[0:4], ts, data[12:14], b"\x00\x00", b"\xff", b"\x00"])
sock.sendto(header + bytes(max(0, len(data) - 42)), addr)
"""


def live_payload(client: str, server: str) -> None:
    for length, expect_trunc in ((1472, False), (1473, True)):
        port = free_port()
        srv = Proc([server, "-a", "127.0.0.1", "-P", str(port), "-t", "2"])
        time.sleep(0.2)
        try:
            out, _ = run_client(
                client, port,
                ["-n", "1", "-t", "1", "-i", "100", "--constant-inter-packet-delay",
                 "-l", str(length), "--print-format", "raw", "--print-digest"],
                timeout=10,
            )
        finally:
            srv_out, _ = srv.stop()
        _sent, lost = digest_numbers(out)
        trunc = "truncated" in srv_out
        print(f"  payload {length}: lost={lost} server_truncated={trunc}")
        if trunc != expect_trunc or lost is None or (lost == 0) == expect_trunc:
            sys.stderr.write(out + "\n" + srv_out + "\n")
            raise SystemExit(f"payload {length} did not behave as the buffer size predicts")


def live_json(client: str) -> None:
    port = free_port()
    # Bind and never answer.
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.bind(("127.0.0.1", port))
    path = f"/tmp/twamp-duration-{port}.json"
    try:
        out, err = run_client(
            client, port,
            ["-n", "1", "-t", "1", "-i", "50", "--constant-inter-packet-delay",
             "--print-format", "raw", "-j", path],
            timeout=10,
        )
        data = json.loads(Path(path).read_text())
    finally:
        sock.close()
    duration = data["qualityattenuationaggregate"]["duration"]
    print(f"  json-no-reply: duration_seconds={duration:.3e}")
    # 2^64 nanoseconds is about 1.8e10 seconds. A wrapped subtraction lands there.
    if duration < 1e9:
        sys.stderr.write(out + err)
        raise SystemExit("JSON duration did not wrap when no reply was received")


def live_multi(client: str, server: str) -> None:
    p1, p2 = free_port(), free_port()
    s1 = Proc([server, "-a", "127.0.0.1", "-P", str(p1), "-t", "2"])
    s2 = Proc([server, "-a", "127.0.0.1", "-P", str(p2), "-t", "2"])
    time.sleep(0.2)
    try:
        proc = subprocess.run(
            [client, "-l", "64", "-n", "1", "-t", "2", "-i", "100",
             "--constant-inter-packet-delay", "--print-format", "raw", "--print-digest",
             f"127.0.0.1:{p1}", f"127.0.0.1:{p2}"],
            capture_output=True, text=True, timeout=15,
        )
    finally:
        s1.stop()
        s2.stop()
    rows = raw_rows(proc.stdout)
    sent, lost = digest_numbers(proc.stdout)
    print(f"  two-targets: sent={sent} lost={lost} raw_rows={len(rows)} ids={[r[0] for r in rows]}")
    # Two transmissions, one sequence number, so one collator row.
    if sent != 2 or len(rows) != 1:
        sys.stderr.write(proc.stdout)
        raise SystemExit("two-target session did not collapse both replies into one row")


def live(client: str, server: str) -> None:
    print("\nlive checks against the C++ client")
    live_late(client)
    live_steal(client)
    live_skew(client)
    live_payload(client, server)
    live_json(client)
    live_multi(client, server)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--no-live", action="store_true")
    parser.add_argument("--live", action="store_true", help="require the C++ binaries")
    parser.add_argument("--traces", type=int, default=8000)
    args = parser.parse_args()
    check_models()
    check_deltaq(args.traces)
    bins = binaries()
    if args.no_live:
        print("\nlive checks skipped (--no-live)")
    elif bins is None:
        if args.live:
            raise SystemExit("TWAMP_CLIENT / TWAMP_SERVER not found")
        print("\nlive checks skipped (twamp-light binaries not found)")
    else:
        live(*bins)
    print("\nall expected verdicts hold")


if __name__ == "__main__":
    main()
