"""Runs the built Windows client against small test servers (CI, `client.yml`).

    python smoke.py skipper-client.exe OUTPUT_DIR

Checks what unit tests cannot: that WebView2 really refuses a certificate nobody approved and
accepts the approved one, that every monitor gets its page, that sound needs no click, that
the settings window finds a server on the network, that the client goes to the other server with
the login when one stops or hangs, and that it sees beforehand that a certificate is not approved.
An update is also tried: a good one, one that does not start, and one that waits for the
operator. Makes screenshots in OUTPUT_DIR.
"""

import hashlib
import http.server
import json
import os
import re
import shutil
import socket
import ssl
import struct
import subprocess
import sys
import threading
import time

EXE, OUT = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
LOG = os.path.join(os.environ["LOCALAPPDATA"], "Skipper", "client.log")
PAGE = """<!DOCTYPE html><title>t</title><body style="font:40px sans-serif;background:#cfe3ff">
<h1>Test server %s</h1><pre id=p></pre><iframe src="/inner"></iframe><script>
const info = { client: window.skipperClient, w: innerWidth, h: innerHeight, dpr: devicePixelRatio, audio: new AudioContext().state };
p.textContent = JSON.stringify(info, null, 1);
fetch('/result', { method: 'POST', body: JSON.stringify(info) });
const tell = m => window.ipc.postMessage(JSON.stringify(m));
tell({ cmd: 'show' });
setInterval(async () => { const c = await (await fetch('/command')).text(); if (c) tell(JSON.parse(c)); }, 300);
</script>"""


ALIVE = json.dumps({"cmd": "alive", "role": "active"})


class Server:
    def __init__(self, name, port, host="localhost"):
        self.host, self.hangs, self.login, self.cookies = host, False, None, []
        self.name, self.port, self.requests, self.results, self.command = name, port, [], [], ""
        self.program, self.alive = None, False
        crt, key = (os.path.join(OUT, f"{name}.{e}") for e in ("crt", "key"))
        subprocess.run(
            ["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "30", "-keyout", key,
             "-out", crt, "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost"],
            check=True, capture_output=True)
        with open(crt) as f:
            der = ssl.PEM_cert_to_DER_cert(f.read())
        self.fingerprint = ":".join(f"{b:02X}" for b in hashlib.sha256(der).digest())
        self.tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        self.tls.load_cert_chain(crt, key)
        os.remove(key)
        self.start()

    @property
    def url(self):
        return f"https://{self.host}:{self.port}"

    def start(self):
        me = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def reply(self, body):
                self.send_response(200)
                self.send_header("content-type", "text/html")
                self.send_header("content-length", str(len(body)))
                if me.login:
                    self.send_header("set-cookie", f"skipper_session={me.login}; Path=/; HttpOnly; Secure; "
                                                   "SameSite=Strict; Max-Age=3600")
                self.end_headers()
                self.wfile.write(body)

            def do_GET(self):
                if self.path == "/api/environment":  # the client looks whether the server works
                    return self.reply(b"{}")
                me.requests.append(self.path)
                if self.path.startswith("/station?"):
                    me.cookies.append(self.headers["cookie"])
                if self.path == "/command":
                    c, me.command = me.command or (ALIVE if me.alive else ""), ""
                    return self.reply(c.encode())
                if self.path == "/api/client":
                    p = me.program and {"version": "test", "size": len(me.program), "sha256": hashlib.sha256(me.program).hexdigest()}
                    return self.reply(json.dumps(p).encode())
                if self.path == "/api/client/program":
                    return self.reply(me.program)
                self.reply(b"inner" if self.path == "/inner" else (PAGE % me.name).encode())

            def do_POST(self):
                me.results.append(json.loads(self.rfile.read(int(self.headers["content-length"]))))
                self.reply(b"")

            def log_message(self, *a):
                pass

        class Https(http.server.ThreadingHTTPServer):
            daemon_threads = True

            # The handshake in the thread of the connection: the client also only connects.
            def finish_request(self, request, address):
                while me.hangs:
                    time.sleep(0.2)
                try:
                    request.settimeout(10)
                    with me.tls.wrap_socket(request, server_side=True) as s:
                        super().finish_request(s, address)
                except OSError:
                    pass

        self.http = Https(("127.0.0.1", self.port), Handler)
        threading.Thread(target=self.http.serve_forever, daemon=True).start()

    def stop(self):
        self.http.shutdown()
        self.http.server_close()


class Announcer:
    """Answers the question of the settings window, as a runtime does (mDNS)."""

    SERVICE = b"\x08_skipper\x04_tcp\x05local\x00"

    def __init__(self, port):
        self.port, self.questions = port, []
        self.socket = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.socket.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.socket.bind(("", 5353))
        for ip in {i[4][0] for i in socket.getaddrinfo(socket.gethostname(), None, socket.AF_INET)}:
            self.socket.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP,
                                   socket.inet_aton("224.0.0.251") + socket.inet_aton(ip))
        threading.Thread(target=self.run, daemon=True).start()

    def run(self):
        me = b"\x08scherm-1" + self.SERVICE
        txt = b"".join(bytes([len(t)]) + t for t in (b"name=scherm-1", b"env=Test plant", b"role=screen", b"tls=1"))
        record = lambda name, kind, data: name + struct.pack(">HHIH", kind, 1, 10, len(data)) + data
        reply = (struct.pack(">6H", 0, 0x8400, 0, 1, 0, 2) + record(self.SERVICE, 12, me)
                 + record(me, 33, struct.pack(">3H", 0, 0, self.port) + b"\x08scherm-1\x05local\x00")
                 + record(me, 16, txt))
        while True:
            question, sender = self.socket.recvfrom(9000)
            if self.SERVICE in question and sender[1] != 5353:
                self.questions.append(sender)
                self.socket.sendto(reply, sender)


def wait(what, test, seconds=40):
    end = time.time() + seconds
    while time.time() < end:
        r = test()
        if r:
            print("ok   ", what, flush=True)
            return r
        time.sleep(0.2)
    raise SystemExit(f"FAIL  {what}\n--- client.log\n{log()}")


def log():
    try:
        with open(LOG, encoding="utf-8") as f:
            return f.read()
    except FileNotFoundError:
        return ""


def picture(name):
    time.sleep(1.5)
    path = os.path.join(OUT, name + ".png")
    subprocess.run(["powershell", "-NoProfile", "-Command",
        "Add-Type -AssemblyName System.Windows.Forms,System.Drawing;"
        "$b=[System.Windows.Forms.SystemInformation]::VirtualScreen;"
        "$i=New-Object System.Drawing.Bitmap $b.Width,$b.Height;"
        "[System.Drawing.Graphics]::FromImage($i).CopyFromScreen($b.Location,[System.Drawing.Point]::Empty,$b.Size);"
        f"$i.Save('{path}')"], check=False)


def updates(a, config):
    """A copy of the program in its own folder updates itself; the first process ends then."""
    exe = os.path.join(OUT, "pc", "skipper-client.exe")
    os.makedirs(os.path.dirname(exe), exist_ok=True)
    shutil.copy(EXE, exe)
    with open(EXE, "rb") as f:
        first = f.read()
    with open(exe, "rb") as f:
        assert f.read() == first
    second, third = first + b"2", first + b"3"  # Windows ignores what comes after a program
    installed = lambda: open(exe, "rb").read()
    count = lambda text: log().count(text)
    opened, servers = count("Skipper client "), count("server " + a.url)

    a.program = second
    a.results.clear()
    p = client(config, program=exe)
    wait("updates by itself just after the start", lambda: p.poll() is not None, 60)
    assert p.returncode == 0 and installed() == second, p.returncode
    assert count("Skipper client ") == opened + 2
    a.alive = True
    wait("the new program shows the page", lambda: count("server " + a.url) == servers + 2 and a.results)

    # Somebody is logged in: only when the operator says so.
    time.sleep(32)
    a.program = third
    wait("sees the next version", lambda: count("version test of the client is ready") == 2, 90)
    time.sleep(6)
    assert installed() == second, "took the screens away"
    print("ok    waits for the operator")
    n = len(a.results)
    a.command = json.dumps({"cmd": "update"})
    wait("updates when the operator says so", lambda: installed() == third and len(a.results) > n, 60)

    # A program that stops at once: the old one comes back and does not try it again.
    with open(os.path.join(os.environ["SYSTEMROOT"], "System32", "where.exe"), "rb") as f:
        a.program = f.read()
    wait("sees that version", lambda: count("version test of the client is ready") == 3, 90)
    n = len(a.results)
    a.command = json.dumps({"cmd": "update"})
    wait("goes back when the new program does not work", lambda: "the update failed" in log(), 90)
    wait("the old program shows the page again", lambda: installed() == third and len(a.results) > n, 60)
    wait("does not try that program again", lambda: "did not start on this PC" in log(), 90)
    a.command = json.dumps({"cmd": "quit"})
    a.alive = False
    running = lambda: "skipper-client.exe" in subprocess.run(["tasklist"], capture_output=True, text=True).stdout
    wait("closes after the updates", lambda: not running())
    a.program = None


def client(config, *args, program=EXE):
    path = os.path.join(OUT, "client.json")
    if config is not None:
        with open(path, "w") as f:
            json.dump(config, f)
    return subprocess.Popen([program, "--config", path, *args])


def main():
    os.makedirs(OUT, exist_ok=True)
    if os.path.exists(LOG):
        os.remove(LOG)
    # Two hosts: a cookie of one does not go to the other by itself.
    a, b = Server("a", 8443), Server("b", 8444, "127.0.0.1")
    base = {"servers": [a.url, b.url], "station": "TEST-1", "locked": False}

    near = Announcer(a.port)
    p = client(base, "--setup")
    wait("settings window", lambda: "settings opened" in log())
    wait("finds a server on the network", lambda: re.search(rf"found https://[0-9.]+:{a.port} \(scherm-1\)", log()))
    assert 1 <= len(near.questions) <= 2 * len({q[0] for q in near.questions}), near.questions
    picture("1-settings")
    p.kill(); p.wait()

    p = client({**base, "trusted": {a.url: a.fingerprint}})
    wait("the page loads with one certificate approved", lambda: a.results)
    wait("sees beforehand that the other is not", lambda: f"certificate of {b.url} is not approved yet: {b.fingerprint}" in log())
    assert not b.requests, b.requests
    p.kill(); p.wait()
    a.requests.clear(); a.results.clear()

    p = client(base)
    wait("unknown certificate is refused", lambda: f"certificate of {a.url} not approved: {a.fingerprint}" in log())
    picture("2-certificate")
    p.kill(); p.wait()
    assert not a.requests, a.requests

    p = client({**base, "trusted": {a.url: b.fingerprint}})
    wait("another certificate than the approved one is refused", lambda: "not approved (it has changed)" in log())
    p.kill(); p.wait()
    assert not a.requests, a.requests

    a.login = "made-up-login"
    p = client({**base, "trusted": {a.url: a.fingerprint, b.url: b.fingerprint}})
    r = wait("approved certificate: the page loads", lambda: a.results)[0]
    print(json.dumps(r))
    assert "/station?station=TEST-1&screen=1" in a.requests, a.requests
    assert r["audio"] == "running", "sound needs a click"
    m = r["client"]["monitors"][0]
    assert abs(r["w"] * r["dpr"] - m["width"]) <= 2 and abs(r["h"] * r["dpr"] - m["height"]) <= 2, "not full screen"
    picture("3-monitor")

    b.command = a.command = ""
    a.stop()
    wait("the other server takes over", lambda: b.results)
    assert b.cookies == ["skipper_session=made-up-login"] * len(b.cookies), b.cookies
    print("ok    still logged in there")
    a.start(); n = len(a.requests)
    time.sleep(6)
    assert len(a.requests) == n, "went back by itself"
    print("ok    stays with the other server")
    n = len(a.results); b.hangs = True
    wait("leaves a server that accepts connections but does not answer", lambda: len(a.results) > n)
    assert "accepts a connection but does not answer" in log()
    b.hangs = False; n = len(b.results)
    time.sleep(6); a.stop()
    wait("goes back to that server when it answers again", lambda: len(b.results) > n)
    b.stop()
    wait("says that there is no connection", lambda: "no server answers" in log())
    picture("4-no-connection")
    n = len(b.results); b.start()
    wait("comes back by itself", lambda: len(b.results) > n)
    b.command = json.dumps({"cmd": "quit"})
    wait("closes from the menu", lambda: p.poll() is not None)
    assert p.returncode == 0, p.returncode
    a.start()
    updates(a, {**base, "servers": [a.url], "trusted": {a.url: a.fingerprint}})
    print("--- client.log\n" + log())


main()
