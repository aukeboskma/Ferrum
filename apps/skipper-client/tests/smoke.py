"""Runs the built Windows client against small test servers (CI, `client.yml`).

    python smoke.py skipper-client.exe OUTPUT_DIR

Checks what unit tests cannot: that WebView2 really refuses a certificate nobody approved and
accepts the approved one, that every monitor gets its page, that sound needs no click, and that
the client goes to the other server. Makes screenshots in OUTPUT_DIR.
"""

import hashlib
import http.server
import json
import os
import ssl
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


class Server:
    def __init__(self, name, port):
        self.name, self.port, self.requests, self.results, self.command = name, port, [], [], ""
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
        return f"https://localhost:{self.port}"

    def start(self):
        me = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def reply(self, body):
                self.send_response(200)
                self.send_header("content-type", "text/html")
                self.send_header("content-length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_GET(self):
                me.requests.append(self.path)
                if self.path == "/command":
                    c, me.command = me.command, ""
                    return self.reply(c.encode())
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


def client(config, *args):
    path = os.path.join(OUT, "client.json")
    if config is not None:
        with open(path, "w") as f:
            json.dump(config, f)
    return subprocess.Popen([EXE, "--config", path, *args])


def main():
    os.makedirs(OUT, exist_ok=True)
    if os.path.exists(LOG):
        os.remove(LOG)
    a, b = Server("a", 8443), Server("b", 8444)
    base = {"servers": [a.url, b.url], "station": "TEST-1", "locked": False}

    p = client(base, "--setup")
    wait("settings window", lambda: "settings opened" in log())
    picture("1-settings")
    p.kill(); p.wait()

    p = client(base)
    wait("unknown certificate is refused", lambda: f"certificate of {a.url} not approved: {a.fingerprint}" in log())
    picture("2-certificate")
    p.kill(); p.wait()
    assert not a.requests, a.requests

    p = client({**base, "trusted": {a.url: b.fingerprint}})
    wait("another certificate than the approved one is refused", lambda: "not approved (it has changed)" in log())
    p.kill(); p.wait()
    assert not a.requests, a.requests

    p = client({**base, "trusted": {a.url: a.fingerprint, b.url: b.fingerprint}})
    r = wait("approved certificate: the page loads", lambda: a.results)[0]
    print(json.dumps(r))
    assert "/station?station=TEST-1&screen=1" in a.requests, a.requests
    assert r["audio"] == "running", "sound needs a click"
    m = r["client"]["monitors"][0]
    assert abs(r["w"] * r["dpr"] - m["width"]) <= 2 and abs(r["h"] * r["dpr"] - m["height"]) <= 2, "not full screen"
    picture("3-monitor")

    a.stop()
    wait("the other server takes over", lambda: b.results)
    a.start(); n = len(a.requests)
    time.sleep(6)
    assert len(a.requests) == n, "went back by itself"
    print("ok    stays with the other server")
    a.stop(); b.stop()
    wait("says that there is no connection", lambda: "no server answers" in log())
    picture("4-no-connection")
    n = len(b.results); b.start()
    wait("comes back by itself", lambda: len(b.results) > n)
    b.command = json.dumps({"cmd": "quit"})
    wait("closes from the menu", lambda: p.poll() is not None)
    assert p.returncode == 0, p.returncode
    print("--- client.log\n" + log())


main()
