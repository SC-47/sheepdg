"""A synthetic hc connect peer for PTY integration tests and screenshot tapes."""

import json
import struct
import sys

reader = sys.stdin.buffer
writer = sys.stdout.buffer
header = struct.Struct("<IBI")


def receive():
    channel, kind, size = header.unpack(reader.read(header.size))
    return channel, kind, reader.read(size)


def send(channel, kind, payload):
    writer.write(header.pack(channel, kind, len(payload)) + payload)
    writer.flush()


def reply(request, result):
    return json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": result}).encode()


hello = json.loads(reader.readline())
assert hello["method"] == "hello" and hello["params"]["framed"]
writer.write(reply(hello, {}) + b"\n")
writer.flush()
channel, kind, payload = receive()
request = json.loads(payload)
assert (channel, kind, request["method"]) == (0, 0, "terminal.attach")
params = request["params"]
observe = params["observe"]
send(0, 0, reply(request, {"channel": 7, "resize_notifications": True}))
if observe:
    send(7, 3, struct.pack("<HH", 100, 30))
send(7, 0, b"\x1b[2J\x1b[H\x1b[?2004h\x1b[?1000h\x1b[?1006h")
if len(sys.argv) > 1 and sys.argv[1] == "screenshot":
    send(7, 0, "❯ 把這週的步道記錄整理成一份簡報。\r\n\r\n".encode())
    send(7, 0, "● 我把觀察分成路況、指標和補水點。\r\n  雨後的碎石路段另外標了提醒。".encode())
else:
    role = "VIEW" if observe else "EDIT"
    send(7, 0, f"{role} {params['terminal']} {params['cols']}x{params['rows']}".encode())

while True:
    channel, kind, payload = receive()
    assert channel == 7
    if kind == 1:
        continue
    if kind == 2:
        break
    assert not observe, "observer wrote to terminal"
    if kind == 3:
        cols, rows = struct.unpack("<HH", payload)
        send(7, 0, f"\r\nSIZE {cols}x{rows}".encode())
    elif payload == b"exit-fixture":
        send(7, 2, b'{"reason":"exited"}')
        break
    else:
        send(7, 0, f"\r\nKEY {payload.hex()}".encode())
