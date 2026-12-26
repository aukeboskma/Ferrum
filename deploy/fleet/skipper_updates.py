"""Lets a VM get everything from the update server instead of the internet: Ubuntu, TimescaleDB,
and on the management VM also Rust, its libraries and Skipper itself. See docs/updateserver.md.

Used by `skipper-fleet` and `skipper-node`. It stands on its own, because a new VM needs it
before anything can be installed there:

  skipper_updates.py use <address> <ca.pem>   as root
  skipper_updates.py apply < settings.json    the same, or back to the internet for `null`
  skipper_updates.py address                  the address in use, or nothing
  skipper_updates.py check                    whether this VM can reach it, as json
"""

import hashlib
import json
import os
import re
import ssl
import subprocess
import sys
import urllib.request
from pathlib import Path

ETC = Path("/etc/skipper-updates")
APT = Path("/etc/apt")
CLOUD = Path("/etc/cloud/cloud.cfg.d")
TRUST = Path("/usr/local/share/ca-certificates/skipper-updates.crt")
MARK = "Written by skipper-fleet"
UBUNTU = "http://archive.ubuntu.com/ubuntu"
SECURITY = "http://security.ubuntu.com/ubuntu"
TIMESCALE = "https://packagecloud.io/timescale/timescaledb"
GITHUB = "https://github.com/aukeboskma/Skipper.git"

# What is where on the update server. In this order: `ubuntu` is the start of another one.
PLACES = {"ubuntu-security": SECURITY, "ubuntu": UBUNTU, "timescale": TIMESCALE}
OURS = r"https://[0-9.]+/(ubuntu-security|ubuntu|timescale)(?![\w-])"


class Failed(Exception):
    pass


def current():
    """{address, ca, ...} of the update server that this VM uses, or None."""
    try:
        return json.loads((ETC / "settings.json").read_text())
    except (OSError, ValueError):
        return None


def for_node():
    """What another VM needs to use the same one."""
    s = current()
    return {"address": s["address"], "ca": s["ca"]} if s else None


def fetch(address, path, ca=None, timeout=15):
    """(what it is, headers). Without `ca` nothing is checked: only for the certificate itself."""
    context = ssl.create_default_context(cadata=ca) if ca else ssl._create_unverified_context()
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), urllib.request.HTTPSHandler(context=context))
    with opener.open(f"https://{address}/{path}", timeout=timeout) as r:
        return r.read(1_000_000), r.headers


def get(address, path, ca=None, timeout=15):
    return fetch(address, path, ca, timeout)[0]


def code(ca):
    """What a person compares: that this is the certificate that the update server showed."""
    digest = hashlib.sha256(ssl.PEM_cert_to_DER_cert(ca.strip())).hexdigest()
    return "-".join(digest[i : i + 8] for i in range(0, 64, 8))


def write(path, text):
    path.parent.mkdir(mode=0o755, parents=True, exist_ok=True)
    tmp = path.with_name(path.name + ".new")
    tmp.write_text(text)
    tmp.chmod(0o644)
    tmp.replace(path)


def to_server(text, address):
    """The text of a list of apt, from the internet or from another update server."""
    text = to_internet(text)
    text = re.sub(r"https?://security\.ubuntu\.com/ubuntu(?![\w-])", f"https://{address}/ubuntu-security", text)
    # Also a mirror in a country, such as nl.archive.ubuntu.com.
    text = re.sub(r"https?://([a-z0-9-]+\.)*archive\.ubuntu\.com/ubuntu(?![\w-])", f"https://{address}/ubuntu", text)
    # With /ubuntu behind it in the list; the path stays the same.
    return text.replace(TIMESCALE, f"https://{address}/timescale")


def to_internet(text):
    return re.sub(OURS, lambda m: PLACES[m[1]], text)


def lists():
    return [p for p in (APT / "sources.list", *sorted((APT / "sources.list.d").glob("*"))) if p.suffix in (".list", ".sources") and p.is_file()]


def change_lists(change):
    for path in lists():
        text = path.read_text()
        if (new := change(text)) != text:
            write(path, new)


def strangers(address):
    """Lists that point somewhere else; those keep needing the internet."""
    out = []
    for path in lists():
        lines = [x for x in path.read_text().splitlines() if not x.lstrip().startswith("#")]
        urls = re.findall(r"https?://[^\s]+", "\n".join(lines))
        if any(not u.startswith(f"https://{address}/") for u in urls) and not re.search(r"(?im)^enabled:\s*no", "\n".join(lines)):
            out.append(path.name)
    return out


def use(address, ca, **more):
    """Safe to repeat. Changes nothing when the update server cannot be reached."""
    was = current() or {}
    if (was.get("address"), was.get("ca")) != (address, ca):
        try:
            get(address, "ok", ca)
        except OSError as e:
            raise Failed(f"kan updateserver {address} niet bereiken op poort 443 ({getattr(e, 'reason', e)})") from None
        write(TRUST, ca.strip() + "\n")
        subprocess.run(["update-ca-certificates"], check=True, capture_output=True)
    change_lists(lambda text: to_server(text, address))
    # Installing is a decision of a person here, in `skipper-fleet os-update`.
    write(APT / "apt.conf.d" / "90skipper-updates", f'// {MARK}\nAPT::Periodic::Unattended-Upgrade "0";\n')
    if CLOUD.parent.is_dir():
        write(CLOUD / "99-skipper-updates.cfg", f"# {MARK}\napt:\n  preserve_sources_list: true\n")
    ETC.mkdir(exist_ok=True)
    ETC.chmod(0o755)  # the one who builds is a normal user, also when the umask says otherwise
    write(ETC / "cargo.toml", f'# {MARK}\n[source.crates-io]\nreplace-with = "skipper"\n\n'
          f'[source.skipper]\nregistry = "sparse+https://{address}/crates/index/"\n')  # fmt: skip
    write(ETC / "settings.json", json.dumps({**was, **more, "address": address, "ca": ca}, indent=2) + "\n")
    if other := strangers(address):
        print(f"LET OP: deze pakketbronnen staan niet op de updateserver: {', '.join(other)}", file=sys.stderr)


def stop():
    """Back to the internet."""
    if not ETC.exists():
        return
    change_lists(to_internet)
    for path in (APT / "apt.conf.d" / "90skipper-updates", CLOUD / "99-skipper-updates.cfg", TRUST):
        path.unlink(missing_ok=True)
    subprocess.run(["update-ca-certificates"], check=True, capture_output=True)
    for name in ("cargo.toml", "settings.json"):
        (ETC / name).unlink(missing_ok=True)
    ETC.rmdir()


def apply(settings):
    use(settings["address"], settings["ca"]) if settings else stop()


def timescale():
    s = current()
    return f"https://{s['address']}/timescale" if s else TIMESCALE


def mirror():
    """How the copy of Skipper on the update server is doing: {ok, at}, `at` being the last time
    that GitHub answered it. None without an update server."""
    s = current()
    if not s:
        return None
    try:
        return json.loads(get(s["address"], "status.json", s["ca"]))
    except (OSError, ValueError):
        return None


def check():
    s, error = current(), None
    if s:
        try:
            get(s["address"], "ok", s["ca"])
        except (OSError, ValueError) as e:
            error = str(getattr(e, "reason", e))
    return {"address": s and s["address"], "error": error, "strangers": strangers(s["address"]) if s else []}


if __name__ == "__main__":
    what = sys.argv[1] if len(sys.argv) > 1 else ""
    if what == "address":
        print((current() or {}).get("address", ""))
        sys.exit()
    if what == "check":
        print(json.dumps(check()))
        sys.exit()
    if os.geteuid():
        sys.exit("draai dit met sudo")
    try:
        if what == "use" and len(sys.argv) == 4:
            use(sys.argv[2], Path(sys.argv[3]).read_text())
        elif what == "apply":
            apply(json.load(sys.stdin))
        else:
            sys.exit(__doc__)
    except Failed as e:
        sys.exit(f"FOUT: {e}")
