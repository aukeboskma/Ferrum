"""Read-only accounts for other software: a data warehouse, a query tool, Power BI. Part of
`skipper-fleet`, which keeps the list, and of `skipper-node`, which makes the accounts.

An account sees only the views in the schema `export` of the historian and `rpt` of the data
warehouse, comes in only from its own address, and is limited, so that a heavy query does not
get in the way of storing values.
"""

import re
import secrets
import time

# Database -> the schema with views for others.
SCHEMAS = {"skipper_history": "export", "skipper_dwh": "rpt"}
ROLES = ("db", "hist", "dwh")
GROUP = "skipper_readers"
PREFIX = "read_"
# Local times in the answers, as on the screens.
TIMEZONE = "Europe/Amsterdam"
CONNECTIONS = 5
LIMITS = {
    "default_transaction_read_only": "on",
    "statement_timeout": "10min",
    "idle_in_transaction_session_timeout": "10min",
    # One query uses one core, and not the whole disk.
    "max_parallel_workers_per_gather": "0",
    "temp_file_limit": "10GB",
    "timezone": TIMEZONE,
}


def account(name):
    return PREFIX + name.replace("-", "_")


# --- on the database server --------------------------------------------------------


def here(databases):
    return [db for db in databases if db in SCHEMAS]


def hba(s, databases, host):
    """Lines for pg_hba.conf: only these databases, only from the address of the reader."""
    names = ",".join(here(databases))
    return [f"{host} {names} {account(r['name'])} {r['address']}/32 scram-sha-256" for r in s.get("readers", [])] if names else []


def apply(node, s, databases):
    """Make the accounts of the list, and remove the others. The views come from Skipper itself;
    whatever it makes in these schemas later can be read too."""
    databases, readers = here(databases), s.get("readers", [])
    there = node.psql("SELECT 1 FROM pg_roles WHERE rolname = '%s'" % GROUP)
    if not databases or not (readers or there):
        return
    if not there:
        node.psql(f"CREATE ROLE {GROUP} NOLOGIN")
    for db in databases:
        schema = SCHEMAS[db]
        # Without rights on the database a reader could still fill it with temporary tables.
        node.psql(f"""REVOKE TEMPORARY ON DATABASE {db} FROM PUBLIC;
            CREATE SCHEMA IF NOT EXISTS {schema} AUTHORIZATION skipper;
            GRANT USAGE ON SCHEMA {schema} TO {GROUP};
            GRANT SELECT ON ALL TABLES IN SCHEMA {schema} TO {GROUP};
            ALTER DEFAULT PRIVILEGES FOR ROLE skipper IN SCHEMA {schema} GRANT SELECT ON TABLES TO {GROUP};""", db)
    old = node.psql(f"SELECT r.rolname FROM pg_auth_members m JOIN pg_roles r ON r.oid = m.member"
                    f" JOIN pg_roles g ON g.oid = m.roleid WHERE g.rolname = '{GROUP}'").split()  # fmt: skip
    for role in set(old) - {account(r["name"]) for r in readers}:
        node.psql(f"ALTER ROLE {role} NOLOGIN; SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE usename = '{role}'")
        # It can own nothing but a large object.
        for db in databases:
            node.psql(f"DROP OWNED BY {role}", db)
        node.psql(f"DROP ROLE {role}")
    for r in readers:
        role = account(r["name"])
        if not re.fullmatch(r"[a-z0-9_]+", role) or not re.fullmatch(r"[A-Za-z0-9]+", r["password"]):
            raise node.Failed("unexpected characters in the name or password of a reader")
        verb = "ALTER" if role in old else "CREATE"
        limits = "".join(f"ALTER ROLE {role} SET {k} = '{v}';" for k, v in LIMITS.items())
        node.psql(f"{verb} ROLE {role} LOGIN PASSWORD '{r['password']}' CONNECTION LIMIT {CONNECTIONS}; GRANT {GROUP} TO {role}; {limits}")


# --- on the management VM ------------------------------------------------------------


def for_node(fleet, role):
    return {"readers": fleet.get("readers", [])} if role in ROLES else {}


def push(tool, fleet):
    """Only the databases, and only the accounts: nothing restarts."""
    names = tool.order(fleet, tool.by_role(fleet, *ROLES))
    if not names:
        raise tool.Failed("er is nog geen historian; voeg een VM toe met de rol hist")
    newest = tool.package_version()
    if old := [n for n in names if tool.status(fleet["vms"][n]).get("version") != newest]:
        raise tool.Failed(f"nog niet bijgewerkt of niet bereikbaar: {', '.join(old)}. Geef eerst: sudo skipper-fleet update")
    data = {n: tool.json.dumps(tool.node_settings(fleet, n)).encode() for n in names}
    for n in names:
        tool.remote(tool.address_of(fleet, n), "skipper-node apply", data=data[n])


def command(tool, args):
    fleet = tool.load()
    readers = fleet.setdefault("readers", [])
    found = next((r for r in readers if r["name"] == args.name), None)
    if args.action == "list":
        for r in readers:
            print(f"{r['name']}  {r['address']}  account {account(r['name'])}")
        if not readers:
            print("Er zijn nog geen leesaccounts. Toevoegen: sudo skipper-fleet reader add <naam> <adres>")
        return
    if not args.name:
        raise tool.Failed(f"geef een naam: sudo skipper-fleet reader {args.action} <naam>")
    if args.action == "add":
        if not re.fullmatch(r"[a-z][a-z0-9-]{0,30}", args.name):
            raise tool.Failed("gebruik in een naam alleen kleine letters, cijfers en streepjes")
        if found:
            raise tool.Failed(f"{args.name} bestaat al; haal hem eerst weg met: sudo skipper-fleet reader remove {args.name}")
        if not args.address:
            raise tool.Failed("geef ook het IP-adres van de pc of server die mag lezen")
        found = {"name": args.name, "address": tool.valid_address(args.address), "password": secrets.token_hex(16)}
        readers.append(found)
    elif not found:
        raise tool.Failed(f"{args.name} staat niet in de lijst; kijk met: sudo skipper-fleet reader list")
    if args.action == "remove":
        readers.remove(found)
    if args.action == "password":
        found["password"] = secrets.token_hex(16)
    if args.action != "show":
        # Saved only when the databases took it, so that a mistake can simply be tried again.
        push(tool, fleet)
        tool.save(fleet)
        print("klaar\n")
    if args.action != "remove":
        show(tool, fleet, found, args.sqlserver)


def sources(tool, fleet):
    """Name for SQL Server, database, addresses, example."""
    out = [("SKIPPER", "skipper_history", tool.host_of(fleet, "db", "hist"), "SELECT * FROM export.tag LIMIT 10")]
    if dwh := tool.host_of(fleet, "dwh"):
        out.append(("SKIPPER_DWH", "skipper_dwh", dwh, "SELECT * FROM rpt.tag_hour LIMIT 10"))
    return [x for x in out if x[2]]


def show(tool, fleet, reader, sqlserver):
    encrypted = fleet.get("tls") == "only"
    ca = (tool.TLS / "ca.crt").read_text().strip() if encrypted else None
    found = sources(tool, fleet)
    if sqlserver:
        return print(for_sqlserver(found, reader, ca))
    print(f"Leesaccount voor {reader['name']}, alleen vanaf {reader['address']}:\n")
    for _, db, host, _ in found:
        print(f"  Server      {host.replace(',', ' of ')}\n  Poort       5432\n  Database    {db}   (schema {SCHEMAS[db]})\n"
              f"  Gebruiker   {account(reader['name'])}\n  Wachtwoord  {reader['password']}\n"
              + ("  SSL         require\n" if encrypted else ""))  # fmt: skip
    print(f"Voor Microsoft SQL Server, klaar om te plakken: sudo skipper-fleet reader show {reader['name']} --sqlserver")


def for_sqlserver(found, reader, ca):
    """What to paste on the SQL Server: PowerShell for the data source, SQL for the linked server."""
    ca_file = "C:/ProgramData/Skipper/ca.crt"
    out = ["# === 1. PowerShell als administrator, op de SQL Server zelf ===",
           "# Installeer eerst de 64-bits ODBC-driver voor PostgreSQL (psqlODBC)."]  # fmt: skip
    if ca:
        out += ["New-Item -ItemType Directory -Force C:\\ProgramData\\Skipper | Out-Null", "@'", ca, f"'@ | Set-Content -Encoding ascii {ca_file}"]
    for name, db, host, _ in found:
        settings = {
            "Servername": host, "Port": "5432", "Database": db, "ReadOnly": "1",
            # Without this the whole answer goes through memory at once.
            "UseDeclareFetch": "1", "Fetch": "10000",
            "MaxVarcharSize": "4000", "TextAsLongVarchar": "0", "UnknownSizes": "0", "BoolsAsChar": "0",
            **({"SSLmode": "verify-full", "Pqopt": f"sslrootcert={ca_file}"} if ca else {}),
        }  # fmt: skip
        out += [f"Add-OdbcDsn -Name {name} -DriverName 'PostgreSQL Unicode(x64)' -DsnType System -Platform 64-bit",
                f"$dsn = 'HKLM:\\SOFTWARE\\ODBC\\ODBC.INI\\{name}'",
                *[f"Set-ItemProperty $dsn '{k}' '{v}'" for k, v in settings.items()]]  # fmt: skip
    out += ["", "-- === 2. SQL, in SSMS op dezelfde server ==="]
    for name, _, _, example in found:
        out += [f"EXEC sp_addlinkedserver @server = N'{name}', @srvproduct = N'', @provider = N'MSDASQL', @datasrc = N'{name}';",
                "-- NULL: elke login op deze SQL Server mag lezen. Vul een login in om dat te beperken.",
                f"EXEC sp_addlinkedsrvlogin @rmtsrvname = N'{name}', @useself = N'False', @locallogin = NULL,",
                f"     @rmtuser = N'{account(reader['name'])}', @rmtpassword = N'{reader['password']}';",
                "GO", f"SELECT * FROM OPENQUERY({name}, '{example}');", "GO"]  # fmt: skip
    return "\n".join(out)
