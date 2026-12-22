#!/usr/bin/env python3
"""Keeps names of suppliers, customers and plants out of this public repository.

  scripts/names.py                check file names and text files (CI)
  scripts/names.py --stdin        check text from standard input (PR title, commit messages)
  scripts/names.py --add "Name"   print the line to add for a new name

The names themselves are not listed here, only the SHA-256 of each name in lower case
without spaces. Text is compared per word and per pair of adjacent words, so `Some Name`,
`some_name`, `someName` and `some-name` are all found. Images are not read.
"""

import hashlib
import re
import subprocess
import sys

HASHES = {
    "34f5279384c84e20543279d4908f947eda7c33432d0f43fe660a336d16b16811",
    "382d91a1e38f85a478fd906aa53f8c8db84ce02554c4ce540c0c850e9724e35a",
    "5d0b5eef59feb85d6692ff293dbaff2c87e4b01743f1ea2665e6df736ff807aa",
    "7be50c758efd571dfd149c6736084e7a286eea788e42886847d8556e1d23409b",
}


def digest(word):
    return hashlib.sha256(word.encode()).hexdigest()


def words(line):
    line = re.sub(r"([a-z0-9])([A-Z])", r"\1 \2", line)
    return re.findall(r"[a-z]+[0-9]*", line.lower())


def hit(line, cache={}):
    found = words(line)
    # Also the line without the camelCase split: `PlantX` counts as one word too.
    found_raw = re.findall(r"[a-z]+[0-9]*", line.lower())
    for word in found + found_raw + [a + b for a, b in zip(found, found[1:])]:
        if word not in cache:
            cache[word] = digest(word) in HASHES
        if cache[word]:
            return True
    return False


def main():
    args = sys.argv[1:]
    if len(args) == 2 and args[0] == "--add":
        print(f'    "{digest("".join(words(args[1])))}",')
        return
    errors = []
    if args == ["--stdin"]:
        errors = [f"line {n}" for n, line in enumerate(sys.stdin, 1) if hit(line)]
    elif args:
        sys.exit(__doc__)
    else:
        files = subprocess.check_output(["git", "ls-files", "-z"], text=True).split("\0")
        for name in filter(None, files):
            if hit(name):
                errors.append(f"{name}: file name")
            with open(name, "rb") as f:
                data = f.read()
            if b"\0" in data:
                continue
            for n, line in enumerate(data.decode("utf-8", "replace").splitlines(), 1):
                if hit(line):
                    errors.append(f"{name}:{n}")
    if errors:
        print("\n".join(errors))
        sys.exit("Name of a supplier, customer or plant found: use a neutral name (see CLAUDE.md).")
    print("no names found")


if __name__ == "__main__":
    main()
