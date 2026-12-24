# Values from other software (REST and SQL)

Skipper reads values from other software, such as a laboratory, maintenance or ERP system:
from a web service that answers with JSON (REST), or straight from a database (Microsoft SQL
Server or PostgreSQL). The values are ordinary tags: logging, alarms, trends, displays and
scripts work the same as for a tag in a PLC.

This page is about reading. Running a stored procedure or statement on command, also one that
changes data, is in [Stored procedures](stored-procedures.md).

## Add a source

In the engineering screen, on the tab **PLCs**, choose **New** and set **Kind of device** to
*REST (web service)* or *SQL (database)*.

![A database as a source](images/sql-source.png)

| Setting | Meaning |
|---|---|
| Address (REST) | The part that all requests share, such as `https://lab.example/api` |
| Login (REST) | None, a user with a password, a token (`Authorization: Bearer`), or a key in a header such as `X-Api-Key` |
| Address (SQL) | Name or IP address, with `:port` when it is not 1433 (SQL Server) or 5432 (PostgreSQL), or `server\INSTANCE` |
| User (SQL) | A user of the database itself; Windows accounts do not work. Give it no more rights than Skipper needs |
| Security | See below |
| Longest wait | After this a request has failed |

**Requests** are the questions that Skipper asks, each with a name:

- REST: the path after the address, such as `/samples?site=1`. Skipper sends a `GET`.
- SQL: one query, or a stored procedure in SQL Server (`EXEC ...`); its first result counts.
  Select only what is needed: more than 1000 rows is an error.

## Values in a request

`{...}` in the text is a value that Skipper fills in each time it asks:

| Written as | Value |
|---|---|
| `{TA100100.Level}` | That tag |
| `{me.BatchId}` | Attribute `BatchId` of the object for which it is asked |
| `{me}` | The name of that object |
| `{me.BatchId?}` | The same, but it may be missing: then it is NULL (SQL) or empty (REST) |

```sql
SELECT product, amount FROM orders WHERE line = {me} AND batch = {me.BatchId}
```

- Write no quotes around it. In SQL the value goes to the database beside the text, as a
  parameter, so whatever is in it cannot change the query. In a REST path it is encoded.
- With `me` in it the address says for which object: `sql:order@PL100100#product`, in a
  template `sql:order@{name}#product`. The request is then asked once for each object.
- Without a good value the request is not asked, and its tags get bad quality; `?` allows it.

## Try a request and pick values

**Try…** asks the request with the settings on the screen and shows the answer. Tick the
values you need; they go to the [I/O list](io-list.md), where you link them to objects.

![Picking values from an answer](images/rest-pick.png)

With **Find a row by** you choose the field that tells the rows apart. Without it a tag gets
the first, second or third row, whatever is in it.

## Addresses

An address goes in the same field as a STEP 7 address. It has the name of the request, a `#`,
and where in the answer the value is.

| Address | Value |
|---|---|
| `rest:samples#site` | Field `site` of the answer |
| `rest:samples#last.fat` | Field `fat` in the group `last` |
| `rest:samples#list[0].fat` | `fat` of the first one in a list |
| `rest:samples#list[tank=TA100100].fat` | `fat` of the first one whose `tank` is TA100100 |
| `rest:samples#list.count()` | How many there are in the list |
| `sql:orders#product` | Column `product` of the first row |
| `sql:orders#[line=PL100100].product` | Column `product` of the row whose `line` is PL100100 |
| `sql:orders#count()` | Number of rows |
| `sql:order@PL100100#product` | The same for a request with `{me}` in it, asked for PL100100 |

A name with a `.` or `[` in it goes between quotes: `rest:samples#"fat.pct"`. Names in JSON
are case sensitive, columns are not.

In a template `{name}` is the name of the object, so one template serves all lines:
`sql:orders#[line={name}].product`.

**Data types.** A value must fit the data type of the attribute, or the tag gets bad quality:
12.5 is not an INT, and a text of 50 characters does not fit `STRING[40]`. A number in a text
(`"12.5"`) is fine. A time with a time zone becomes the local time of the server.

## How often

The scan group of the attribute decides, as for a PLC. A new source starts at 60 seconds;
faster than once per second is not possible. Every request is asked once per scan group,
however many tags use it, and one after the other. Think of the other system: a heavy query
every second is felt there.

## Security

- **Encrypted, certificate checked** is the default. When your company has its own
  certificate authority, paste its certificate (PEM) under *Trusted certificates*.
- **Certificate not checked** is for a server with a certificate it made itself, as SQL Server
  does by default. Somebody between the two servers can then pretend to be that server and
  read the password.
- **Not encrypted** (SQL), or an address with `http://` (REST): everybody on the network
  between the two can read along.

Passwords and keys are stored encrypted when the server has a key
([Mail](mail.md) explains the key), and only for this address, user and security. After
changing one of those you type the password again. A key inside a path (`?key=...`) is *not*
encrypted; use a header.

For a request that goes with the scan Skipper opens PostgreSQL read only, and undoes in SQL
Server whatever a query changed. That
stops mistakes, not intent: the rights of the database user are the real protection.

## When something does not work

- **Not connected:** nothing answers, the certificate is not trusted, the login is refused, or
  none of the requests works. The reason is on the diagnostics page. Skipper tries again after
  2 seconds, and waits longer each time, up to a minute. After a refused login it waits 1 to 10
  minutes, so that it does not lock the account.
- **One request fails:** its tags get bad quality and keep their last value, the others go on.
  The reason is in the log.
- **A single tag is bad:** the row or the field is not in the answer, it is empty, or it does
  not fit the data type. The log names an example. *Try…* shows what the answer looks like.

In a [simulation environment](omgevingen.md) these sources are simulated, as a PLC is; the
real system is never asked.

## Not supported

Writing back over REST, web services that answer with XML or need a `POST` or OAuth, Windows logins for
SQL Server, and other databases such as Oracle and MySQL.
