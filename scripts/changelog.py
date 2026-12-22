#!/usr/bin/env python3
"""Changelog entries live in changelog.d/, one file per pull request.

  scripts/changelog.py check           validate the entries (CI)
  scripts/changelog.py show            print what the next release will contain
  scripts/changelog.py release X.Y.Z   move everything into CHANGELOG.md
"""

import datetime
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CHANGELOG = ROOT / "CHANGELOG.md"
ENTRIES = ROOT / "changelog.d"
HEADINGS = ["Gewijzigd", "Toegevoegd", "Verouderd", "Verwijderd", "Opgelost", "Beveiliging"]
UNRELEASED = "## [Unreleased]"


def parse(text, name):
    """Split markdown with `### <heading>` sections into {heading: text}."""
    sections, current = {}, None
    for line in text.splitlines():
        if line.startswith("### "):
            current = line[4:].strip()
            if current not in HEADINGS:
                sys.exit(f"{name}: unknown heading '{current}', use one of: {', '.join(HEADINGS)}")
            sections.setdefault(current, [])
        elif current is None:
            if line.strip():
                sys.exit(f"{name}: text before the first '### ' heading: {line}")
        else:
            sections[current].append(line)
    result = {h: "\n".join(lines).strip("\n") for h, lines in sections.items()}
    for heading, body in result.items():
        if not body.startswith("- "):
            sys.exit(f"{name}: '{heading}' must contain a list starting with '- '")
    return result


def entry_files():
    return sorted(p for p in ENTRIES.glob("*.md") if p.name != "README.md")


def collect(unreleased):
    """New entries first, then what was already under [Unreleased]."""
    parts = []
    for path in entry_files():
        sections = parse(path.read_text(encoding="utf-8"), path.name)
        if not sections:
            sys.exit(f"{path.name}: empty entry")
        parts.append(sections)
    parts.append(parse(unreleased, "CHANGELOG.md"))
    blocks = []
    for heading in HEADINGS:
        bodies = [p[heading] for p in parts if heading in p]
        if bodies:
            blocks.append(f"### {heading}\n" + "\n".join(bodies))
    return "\n\n".join(blocks)


def main():
    args = sys.argv[1:]
    text = CHANGELOG.read_text(encoding="utf-8")
    if text.count(UNRELEASED + "\n") != 1:
        sys.exit(f"CHANGELOG.md must contain '{UNRELEASED}' exactly once")
    head, rest = text.split(UNRELEASED + "\n")
    older = re.search(r"^## ", rest, re.M)
    cut = older.start() if older else len(rest)
    body = collect(rest[:cut])

    if args == ["check"]:
        print(f"{len(entry_files())} changelog entries ok")
    elif args == ["show"]:
        print(body)
    elif len(args) == 2 and args[0] == "release":
        version = args[1]
        if not re.fullmatch(r"\d+\.\d+\.\d+", version):
            sys.exit("version must look like 1.2.3")
        if f"## [{version}]" in text:
            sys.exit(f"{version} is already in CHANGELOG.md")
        if not body:
            sys.exit("nothing to release")
        new = f"{head}{UNRELEASED}\n\n## [{version}] - {datetime.date.today()}\n\n{body}\n"
        if older:
            new += "\n" + rest[cut:]
        CHANGELOG.write_text(new, encoding="utf-8")
        for path in entry_files():
            path.unlink()
        print(f"CHANGELOG.md updated for {version}")
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
