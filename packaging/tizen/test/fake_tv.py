#!/usr/bin/env python3
"""Checks ../tv.py against a stand-in for a TV that answers as retail TVs do."""
import os
import pathlib
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import zipfile

got = {}


def serve(listener):
    while True:
        try:
            tv, _ = listener.accept()
        except OSError:
            return
        with tv:
            try:
                talk(tv)
            except EOFError:
                pass


def exactly(tv, length):
    data = b""
    while len(data) < length:
        part = tv.recv(length - len(data))
        if not part:
            raise EOFError
        data += part
    return data


def talk(tv):
    def send(command, first, second, payload=b""):
        magic = struct.unpack("<I", command)[0] ^ 0xFFFFFFFF
        tv.sendall(struct.pack("<4sIIIII", command, first, second, len(payload), sum(payload), magic) + payload)

    copied = bytearray()
    while True:
        command, first, second, length, checksum, _ = struct.unpack("<4sIIIII", exactly(tv, 24))
        payload = exactly(tv, length)
        assert checksum == sum(payload) & 0xFFFFFFFF
        if command == b"CNXN":
            send(b"CNXN", 0x02000000, 0x3FF9C, b"device::QE65S95B::0\0")
        elif command == b"OPEN":
            service = payload.rstrip(b"\0").decode()
            if service == "sync:":
                copied.clear()
                send(b"OKAY", 9, first)
                continue
            answers = {
                "capability:": b"\x29\x00platform_version:6.5\nsdk_toolpath:/tools\n",
                "shell:0 vd_appinstall a.b /tools/tmp/x.tpk": b"app_id[a.b] install completed\r\n",
                "shell:0 execute a.b": b"... successfully launched pid = 7 with debug 0\r\n",
            }
            if service not in answers:
                send(b"CLSE", 0, first)
                continue
            send(b"OKAY", 9, first)
            half = len(answers[service]) // 2
            send(b"WRTE", 9, first, answers[service][:half])
            send(b"WRTE", 9, first, answers[service][half:])
            send(b"CLSE", 0, first)
        elif command == b"WRTE":
            copied += payload
            send(b"OKAY", 9, first)
            if copied[-8:-4] == b"DONE":
                got["push"] = bytes(copied)
                send(b"WRTE", 9, first, b"OKAY\0\0\0\0")


def unpack(stream):
    length = struct.unpack("<I", stream[4:8])[0]
    name, at, data = stream[8:8 + length], 8 + length, b""
    while stream[at:at + 4] == b"DATA":
        length = struct.unpack("<I", stream[at + 4:at + 8])[0]
        data += stream[at + 8:at + 8 + length]
        at += 8 + length
    assert stream[at:at + 4] == b"DONE"
    return name.decode(), data


listener = socket.create_server(("127.0.0.1", 26101))
threading.Thread(target=serve, args=(listener,), daemon=True).start()
tool = str(pathlib.Path(__file__).resolve().parent.parent / "tv.py")


def run(*arguments):
    done = subprocess.run([sys.executable, tool, "127.0.0.1", *arguments], capture_output=True, text=True, timeout=30)
    return done.returncode, done.stdout + done.stderr


with tempfile.TemporaryDirectory() as folder:
    file = os.path.join(folder, "x.tpk")
    with zipfile.ZipFile(file, "w") as package:
        package.writestr("tizen-manifest.xml", '\ufeff<?xml version="1.0"?>\n<manifest xmlns="x" package="a.b" version="1.0.0">')
        package.writestr("big", os.urandom(1_000_000))
    code, said = run("info")
    assert code == 0 and "platform_version: 6.5" in said, said
    code, said = run("install", file)
    assert code == 0 and "install completed" in said, said
    name, data = unpack(got["push"])
    assert name == "/tools/tmp/x.tpk,33261" and data == pathlib.Path(file).read_bytes(), name
    code, said = run("launch", "a.b")
    assert code == 0, said
    code, said = run("launch", "not.there")
    assert code == 1 and "refuses" in said, said
    code, said = run("launch", "a; b")
    assert code == 1 and "not an app" in said, said
print("all good")
