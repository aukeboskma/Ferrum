"""Certificates for the traffic between the VMs. Part of `skipper-fleet`, which makes them on
the management VM, and of `skipper-node`, which puts them in place.

The management VM has an authority of its own. Every VM gets one certificate, for its own name
and address, and trusts only that authority. Nobody has to make or renew anything: `apply`
renews a certificate long before it ends.

A running system changes over in three stages, each of them for all VMs, so that nothing stops:

  offer   databases and votes accept encrypted connections, and the old ones as well
  use     everything connects encrypted
  only    databases and votes refuse what is not encrypted
"""

import datetime
import os
import pwd
import subprocess
import tempfile
import time
from pathlib import Path

STAGES = ["offer", "use", "only"]
# On every VM.
DIR = Path("/etc/skipper-tls")
CA, CERT = DIR / "ca.crt", DIR / "node.crt"

CA_YEARS = 30
CERT_YEARS = 15
RENEW_YEARS = 5


# --- on the management VM --------------------------------------------------------


def openssl(*args, data=None):
    r = subprocess.run(["openssl", *map(str, args)], input=data, text=True, capture_output=True)
    if r.returncode:
        raise RuntimeError(f"openssl {args[0]}: {r.stderr.strip()[-500:]}")
    return r.stdout


def new_key(path):
    path.touch(mode=0o600)
    path.write_text(openssl("genpkey", "-algorithm", "EC", "-pkeyopt", "ec_paramgen_curve:P-256"))


def sign(directory, request, out, years, extensions, *how):
    """`openssl ca`, because it can set when a certificate starts: a VM whose clock is behind
    must accept it too."""
    now = datetime.datetime.now(datetime.timezone.utc)
    day = lambda d: d.strftime("%Y%m%d%H%M%SZ")  # noqa: E731
    with tempfile.TemporaryDirectory(dir=directory) as d:
        d = Path(d)
        (d / "index").touch()
        (d / "ca.cnf").write_text(
            f"[ca]\ndefault_ca=c\n[c]\ndatabase={d}/index\nnew_certs_dir={d}\nrand_serial=yes\n"
            f"default_md=sha256\npolicy=p\nunique_subject=no\n[p]\ncommonName=supplied\n[x]\n{extensions}\n"
        )
        openssl("ca", "-batch", "-notext", "-config", d / "ca.cnf", "-extensions", "x", "-in", request, "-out", d / "crt",
                "-startdate", day(now - datetime.timedelta(days=7)), "-enddate", day(now + datetime.timedelta(days=365 * years)),
                *how)  # fmt: skip
        (d / "crt").replace(out)
    request.unlink()


def request(directory, key, name):
    path = directory / "request"
    path.write_text(openssl("req", "-new", "-key", key, "-subj", f"/CN={name}"))
    return path


def authority(directory):
    """Made once. Whoever has the key can pass for any VM, so it stays on the management VM."""
    key, crt = directory / "ca.key", directory / "ca.crt"
    if not crt.exists():
        directory.mkdir(mode=0o700, parents=True, exist_ok=True)
        new_key(key)
        extensions = "basicConstraints=critical,CA:true,pathlen:0\nkeyUsage=critical,keyCertSign\nsubjectKeyIdentifier=hash"
        sign(directory, request(directory, key, "Skipper"), crt, CA_YEARS, extensions, "-selfsign", "-keyfile", key)
    return key, crt


def good(crt, address):
    """For this address, and not about to end."""
    if not crt.exists():
        return False
    left = subprocess.run(["openssl", "x509", "-in", str(crt), "-noout", "-checkend", str(RENEW_YEARS * 365 * 86400)],
                          capture_output=True)  # fmt: skip
    text = openssl("x509", "-in", crt, "-noout", "-ext", "subjectAltName")
    return left.returncode == 0 and f"IP Address:{address}" in text.replace("\n", ",").replace(" IP", "IP").split(",")


def for_node(directory, name, address):
    """Certificate and key of one VM, as text."""
    ca_key, ca = authority(directory)
    key, crt = directory / f"{name}.key", directory / f"{name}.crt"
    if not key.exists():
        new_key(key)
    if not good(crt, address):
        # Servers and clients in one: the votes ask who connects.
        extensions = (
            "basicConstraints=critical,CA:false\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth,clientAuth\n"
            f"subjectAltName=DNS:{name},DNS:localhost,IP:{address},IP:127.0.0.1"
        )
        sign(directory, request(directory, key, name), crt, CERT_YEARS, extensions, "-cert", ca, "-keyfile", ca_key)
    return {"ca": ca.read_text(), "cert": crt.read_text(), "key": key.read_text()}


def forget(directory, name):
    for end in ("key", "crt"):
        (directory / f"{name}.{end}").unlink(missing_ok=True)


# --- on every VM -------------------------------------------------------------------


def stage(s):
    return s.get("tls", {}).get("stage")


def offers(s):
    """This VM has its certificate, and uses it as a server."""
    return stage(s) is not None


def uses(s):
    """This VM connects encrypted to the others."""
    return stage(s) in ("use", "only")


def only(s):
    return stage(s) == "only"


def key_of(user):
    return DIR / f"{user}.key"


def put(path, text, mode, uid=0, gid=0):
    if path.exists() and path.read_text() == text:
        return False
    tmp = path.with_name(path.name + ".new")
    tmp.unlink(missing_ok=True)
    tmp.touch(mode=0o600)
    tmp.write_text(text)
    os.chown(tmp, uid, gid)
    tmp.chmod(mode)
    tmp.replace(path)
    return True


def install(s, user=None):
    """The certificates, and the key for the service that runs as `user`; whether they changed."""
    if not offers(s):
        return False
    DIR.mkdir(mode=0o755, exist_ok=True)
    changed = put(CA, s["tls"]["ca"], 0o644)
    if user:
        # The key first: a service that reads both in between tries again.
        u = pwd.getpwnam(user)
        changed |= put(key_of(user), s["tls"]["key"], 0o600, u.pw_uid, u.pw_gid)
    return put(CERT, s["tls"]["cert"], 0o644) or changed


def conn_words(s):
    """For a connection string, also of psql."""
    return f" sslmode=verify-full sslrootcert={CA}" if uses(s) else ""


def postgres_settings():
    return {"ssl": "on", "ssl_cert_file": str(CERT), "ssl_key_file": str(key_of("postgres"))}


def check_database(node, s, wait=15):
    """PostgreSQL keeps its old settings, without an error, when it cannot use the new ones."""
    conn = f"host=127.0.0.1 user=skipper password={s['db_password']} dbname=postgres sslmode=verify-full sslrootcert={CA}"
    end = time.monotonic() + wait
    while True:
        r = subprocess.run(["psql", conn, "-qAt", "-c", "SELECT 1"], text=True, capture_output=True,
                           env={**os.environ, "PGCONNECT_TIMEOUT": "4"})  # fmt: skip
        if r.returncode == 0:
            return
        if time.monotonic() > end:
            if node.no_room(r.stderr):
                raise node.Failed("the database has no free connections; see who holds them in pg_stat_activity")
            raise node.Failed(f"the database does not take encrypted connections: {r.stderr.strip()}")
        time.sleep(1)
