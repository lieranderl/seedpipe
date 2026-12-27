#!/usr/bin/env python3
"""Install and start an app on a Samsung TV in Developer Mode, without Tizen Studio.

    packaging/tizen/tv.py ADDRESS info
    packaging/tizen/tv.py ADDRESS install FILE.tpk
    packaging/tizen/tv.py ADDRESS launch APP_ID
    packaging/tizen/tv.py ADDRESS uninstall PACKAGE_ID

The TV answers only the computer that its Developer Mode names as Host PC, on
port 26101 and one connection at a time. It speaks Android's old adb protocol
with commands of its own; a retail TV has no shell, log or file access.
"""
import os
import re
import socket
import struct
import sys
import time
import zipfile

PORT = 26101
MAX_PAYLOAD = 0x3FF00
CHUNK = 0x10000


class Refused(Exception):
    """The TV did not do what it was asked."""


class Tv:
    def __init__(self, address):
        for wait in (0.25, 0.5, 1, 2, None):
            try:
                self.socket = socket.create_connection((address, PORT), 10)
                self.socket.settimeout(20)
                self.send(b"CNXN", 0x00100000, 0x40000, b"host::\0")
                command, _, _, banner = self.receive()
                break
            except (ConnectionError, socket.timeout) as problem:
                # It keeps the last connection for a moment.
                if wait is None:
                    raise Refused(f"{address}:{PORT}: {problem}. Is this computer the Host PC in the TV's "
                                  "Developer Mode, and was the TV restarted since?") from None
                time.sleep(wait)
        if command != b"CNXN":
            raise Refused(f"unexpected answer {command!r}")
        self.banner = banner.rstrip(b"\0").decode(errors="replace")
        self.last_id = 0

    def send(self, command, first, second, payload=b""):
        magic = struct.unpack("<I", command)[0] ^ 0xFFFFFFFF
        self.socket.sendall(struct.pack("<4sIIIII", command, first, second, len(payload), sum(payload) & 0xFFFFFFFF, magic) + payload)

    def exactly(self, length):
        data = bytearray()
        while len(data) < length:
            part = self.socket.recv(length - len(data))
            if not part:
                raise ConnectionError("the TV closed the connection")
            data += part
        return bytes(data)

    def receive(self):
        command, first, second, length, _, _ = struct.unpack("<4sIIIII", self.exactly(24))
        return command, first, second, self.exactly(length)

    def open(self, service):
        self.last_id += 1
        self.send(b"OPEN", self.last_id, 0, service.encode() + b"\0")
        return Stream(self, self.last_id, service)

    def ask(self, service, timeout=20, show=False):
        """Everything the service says until it is done."""
        self.socket.settimeout(timeout)
        stream = self.open(service)
        said = bytearray()
        while (part := stream.read()) is not None:
            said += part
            if show:
                print(part.decode(errors="replace").replace("\r", ""), end="", flush=True)
        return bytes(said)

    def capabilities(self):
        text = self.ask("capability:")[2:].decode(errors="replace")
        return dict(line.split(":", 1) for line in text.splitlines() if ":" in line)

    def push(self, data, target):
        self.socket.settimeout(60)
        stream = self.open("sync:")
        name = f"{target},{0o100755}".encode()
        packets = bytearray(b"SEND" + struct.pack("<I", len(name)) + name)
        for at in range(0, len(data), CHUNK):
            part = data[at:at + CHUNK]
            packets += b"DATA" + struct.pack("<I", len(part)) + part
        packets += b"DONE" + struct.pack("<I", int(time.time()))
        for at in range(0, len(packets), MAX_PAYLOAD):
            stream.write(bytes(packets[at:at + MAX_PAYLOAD]))
        answer = bytearray(stream.pending)
        while len(answer) < 8:
            part = stream.read()
            if part is None:
                raise Refused("the TV ended the copy")
            answer += part
        if answer[:4] != b"OKAY":
            raise Refused(f"copy: {bytes(answer[8:]).decode(errors='replace')}")
        stream.write(b"QUIT" + struct.pack("<I", 0))


class Stream:
    def __init__(self, tv, local, service):
        self.tv, self.local, self.remote = tv, local, 0
        self.pending = bytearray()
        self.closed = False
        while not self.remote and not self.closed:
            self.step()
        if self.closed and not self.remote:
            raise Refused(f"the TV refuses {service!r}")
        self.acknowledged = True

    def step(self):
        command, first, second, payload = self.tv.receive()
        # The TV closes a stream without naming its own side of it.
        if second != self.local:
            return
        if command == b"OKAY":
            self.remote = first
            self.acknowledged = True
        elif command == b"WRTE":
            self.pending += payload
            self.tv.send(b"OKAY", self.local, first)
        elif command == b"CLSE":
            self.closed = True

    def read(self):
        while not self.pending and not self.closed:
            self.step()
        if not self.pending:
            return None
        part, self.pending = bytes(self.pending), bytearray()
        return part

    def write(self, payload):
        while not self.acknowledged and not self.closed:
            self.step()
        if self.closed:
            raise Refused("the TV closed the stream")
        self.acknowledged = False
        self.tv.send(b"WRTE", self.local, self.remote, payload)


def safe(name):
    if not re.fullmatch(r"[A-Za-z0-9_.]+", name):
        raise Refused(f"not an app's name: {name}")
    return name


def install(tv, file):
    with zipfile.ZipFile(file) as package:
        manifest = package.read("tizen-manifest.xml").decode("utf-8-sig")
    name = safe(re.search(r'<manifest[^>]*\spackage="([^"]+)"', manifest).group(1))
    folder = tv.capabilities().get("sdk_toolpath", "/home/owner/share/tmp/sdk_tools") + "/tmp"
    target = f"{folder}/{re.sub(r'[^A-Za-z0-9._-]', '_', os.path.basename(file))}"
    with open(file, "rb") as source:
        tv.push(source.read(), target)
    print(f"copied to {target}")
    said = tv.ask(f"shell:0 vd_appinstall {name} {target}", 180, True).decode(errors="replace")
    if "install completed" not in said:
        raise Refused("not installed")


def main():
    if len(sys.argv) < 3 or (sys.argv[2] != "info") != (len(sys.argv) == 4):
        sys.exit(__doc__)
    address, command = sys.argv[1:3]
    tv = Tv(address)
    if command == "info":
        print(tv.banner)
        for key, value in tv.capabilities().items():
            print(f"{key}: {value}")
    elif command == "install":
        install(tv, sys.argv[3])
    elif command == "launch":
        said = tv.ask(f"shell:0 execute {safe(sys.argv[3])}", 40, True).decode(errors="replace")
        if "successfully launched" not in said:
            raise Refused("not started")
    elif command == "uninstall":
        said = tv.ask(f"shell:0 appuninstall {safe(sys.argv[3])}", 90, True).decode(errors="replace")
        if "uninstall completed" not in said:
            raise Refused("not removed")
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    try:
        main()
    except (Refused, OSError) as problem:
        sys.exit(f"tv.py: {problem}")
