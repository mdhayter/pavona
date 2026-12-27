#!/usr/bin/env python3
# Copyright Mark Hayter.
# Licensed under the Apache License, Version 2.0, see LICENSE for details.
# SPDX-License-Identifier: Apache-2.0
"""Check Hjson files against doc/contributing/style_guides/hjson_usage_style.md.

Reports only, it changes no file. Files that don't end in .hjson are taken as
Mako templates or as parts of a file. Files that are plain JSON are not checked.

Not reported, although the guide asks for quotes there: true, false, null and
numbers. Most files leave the quotes out, and these values end at a comma.

A comment can justify an exception to the guide. This tool doesn't know, so a
finding is a question for the reader.

Exit code: 0 if there are no findings, 1 if there are, 2 if something failed.
"""

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path
from typing import NamedTuple

RULES = {
    "closing-bracket": "} and ] on their own line, in line with the opening",
    "indent": "items indented by 2 from their group or list",
    "long-string": "closing ''' on its own line, in line with the text",
    "delimiters": "{ and } around the file, on their own lines",
    "entry-layout": "one entry per line in a group of several lines, and a "
    "single space before an entry next to the {",
    "quoted-key": "no quotes around keys",
    "unquoted-text": "quotes around text values",
}
DEFAULT_RULES = ["closing-bracket", "indent", "long-string"]

# Always reported: the rest of the file isn't checked.
SYNTAX = "syntax"

OPENING = {"}": "{", "]": "["}

# Stands for a template's ${...}. It isn't in any Hjson file.
TEMPLATE_VALUE = "\x01"

KEY_RE = re.compile(r'"((?:\\.|[^"\\\n])*)"\s*:|[^:\n{}\[\],"]+:')
# Values without quotes: these end at a comma or bracket, others with the line.
BARE_VALUE_RE = re.compile(
    r"(true|false|null|-?\d+(?:\.\d+)?(?:[eE][+\-]?\d+)?)"
    r"(?=\s*(?:,|\}|\]|#|//|\n|$))|[^\n]*")


class Finding(NamedTuple):
    line: int
    rule: str
    message: str


class Bracket:
    """A group or list that isn't closed yet."""

    def __init__(self, kind, line, col, line_indent, key_col):
        self.kind = kind
        self.line = line
        # Items and the closing bracket can be in line with any of these: the
        # line's first character, the bracket, or its key.
        self.anchors = {line_indent, col, key_col}
        self.col = col
        self.first_item = None  # Its line and column
        self.key_lines = []
        self.last_key_col = None
        self.wants_key = kind == "{"


class Checker:
    """Reads one Hjson text and collects the findings of all rules."""

    def __init__(self, text, fragment):
        self.text = text
        self.fragment = fragment
        self.lines = text.split("\n")
        self.findings = set()
        self.open = []
        self.pos = 0
        self.line = 1
        self.line_start = 0

    @property
    def col(self):
        return self.pos - self.line_start

    def add(self, rule, message, line=None):
        self.findings.add(Finding(line or self.line, rule, message))

    def advance(self, end):
        """Move to `end`, over any number of lines."""
        newlines = self.text.count("\n", self.pos, end)
        if newlines:
            self.line += newlines
            self.line_start = self.text.rfind("\n", 0, end) + 1
        self.pos = end

    def indent_of(self, line):
        text = self.lines[line - 1]
        return len(text) - len(text.lstrip())

    def before(self):
        """The current line up to here."""
        return self.lines[self.line - 1][:self.col].strip()

    def run(self):
        if not self.fragment:
            self.check_delimiters()
        while self.pos < len(self.text):
            if not self.step():
                break
        else:
            if self.open:
                top = self.open[-1]
                self.add(SYNTAX, f"{top.kind} is never closed", top.line)
        return sorted(self.findings)

    def step(self):
        """Read one token. False if the rest of the text makes no sense."""
        c = self.text[self.pos]
        if c in " \t\r\n,":
            self.advance(self.pos + 1)
        elif c == "#" or self.text.startswith("//", self.pos):
            self.skip_to("\n")
        elif self.text.startswith("/*", self.pos):
            self.skip_to("*/")
        elif c in "{[":
            self.open_bracket(c)
        elif c in "}]":
            return self.close_bracket(c)
        elif self.at_key():
            return self.key()
        else:
            return self.value(c)
        return True

    def skip_to(self, end):
        at = self.text.find(end, self.pos)
        self.advance(len(self.text) if at < 0 else at + len(end))

    def check_delimiters(self):
        code = [(n, text.rstrip()) for n, text in enumerate(self.lines, 1)
                if text.strip() and not re.match(r"\s*(//|#)", text)]
        if code and code[0][1] != "{":
            self.add("delimiters",
                     "the file doesn't start with { on its own line",
                     code[0][0])
        if code and code[-1][1] != "}":
            self.add("delimiters",
                     "the file doesn't end with } on its own line",
                     code[-1][0])

    def item(self):
        """An entry, group or value starts here."""
        if not self.open:
            return
        top = self.open[-1]
        if not top.first_item:
            top.first_item = (self.line, self.col)
        if self.line == top.line or self.before():
            return
        good = {anchor + 2 for anchor in top.anchors}
        if top.kind == "[" and top.first_item[0] == top.line:
            good.add(top.first_item[1])  # The guide's short list of groups
        if self.col not in good:
            what = "group" if top.kind == "{" else "list"
            self.add("indent", f"not indented by 2 from its {what}")

    def open_bracket(self, c):
        self.item()
        indent = self.indent_of(self.line)
        key_col = indent
        if self.open:
            parent = self.open[-1]
            if parent.key_lines and parent.key_lines[-1] == self.line:
                key_col = parent.last_key_col
        self.end_value()
        self.open.append(Bracket(c, self.line, self.col, indent, key_col))
        self.advance(self.pos + 1)

    def close_bracket(self, c):
        if not self.open or self.open[-1].kind != OPENING[c]:
            self.add(SYNTAX, f"{c} closes nothing")
            return False
        top = self.open.pop()
        if self.line != top.line:
            before = self.before()
            if not before:
                if self.col not in top.anchors:
                    self.add("closing-bracket",
                             f"{c} not in line with its opening")
            elif before.strip("}], ") and not (c == "]" and before[-1] == "}"):
                self.add("closing-bracket",
                         f"{c} on the line of the last item")
            self.check_entry_layout(top)
        self.advance(self.pos + 1)
        return True

    def check_entry_layout(self, group):
        for a, b in zip(group.key_lines, group.key_lines[1:]):
            if a == b:
                self.add("entry-layout",
                         "two entries on a line, in a group of several lines",
                         a)
        if group.kind == "{" and group.first_item:
            line, col = group.first_item
            if line == group.line and col != group.col + 2:
                self.add("entry-layout",
                         "not a single space between { and the first entry",
                         line)

    def at_key(self):
        if self.open:
            return self.open[-1].wants_key
        # A file without {}, or a part of one
        return re.match(r'"?[\w.\-]+"?\s*:', self.text[self.pos:])

    def key(self):
        self.item()
        m = KEY_RE.match(self.text, self.pos)
        if not m:
            self.add(SYNTAX, "no key where one should be")
            return False
        if m[1] is not None and re.fullmatch(r"\w+", m[1]):
            self.add("quoted-key", f'quotes around the key "{m[1]}"')
        if self.open:
            top = self.open[-1]
            top.key_lines.append(self.line)
            top.last_key_col = self.col
            top.wants_key = False
        self.advance(m.end())
        return True

    def value(self, c):
        if self.open and self.open[-1].kind == "[":
            self.item()
        if self.text.startswith("'''", self.pos):
            if not self.long_string():
                return False
        elif c in "\"'":
            m = re.compile(rf"{c}(?:\\.|[^{c}\\\n])*{c}?").match(
                self.text, self.pos)
            self.advance(m.end())
        elif c == TEMPLATE_VALUE:
            m = re.compile(r"[^\s,}\]]*").match(self.text, self.pos)
            self.advance(m.end())
        else:
            m = BARE_VALUE_RE.match(self.text, self.pos)
            if not m[1]:
                self.add("unquoted-text",
                         f"no quotes around the value {m[0].strip()[:30]}")
            self.advance(m.end())
        self.end_value()
        return True

    def long_string(self):
        end = self.text.find("'''", self.pos + 3)
        if end < 0:
            self.add(SYNTAX, "''' is never closed")
            return False
        opened, opened_col = self.line, self.col
        self.advance(end)
        if self.line != opened:
            if self.before():
                self.add("long-string", "closing ''' not on its own line")
            elif self.col not in (opened_col, self.indent_of(opened),
                                  self.indent_of(self.line - 1)):
                self.add(
                    "long-string",
                    "closing ''' not in line with the text or its opening")
        self.advance(end + 3)
        return True

    def end_value(self):
        if self.open:
            self.open[-1].wants_key = self.open[-1].kind == "{"


def without_mako(text):
    """Blank a template's own syntax. Lines and columns stay as they are."""

    def blank(m, by=" "):
        return re.sub(r"[^\n]", by, m[0])

    text = re.sub(r"<%.*?%>\\?", blank, text, flags=re.S)
    # Tags, such as <%include file="..."/>
    text = re.sub(r"</?%\w[^>]*>", blank, text)
    text = re.sub(r"^[ \t]*(%(?!%)|##).*$", blank, text, flags=re.M)
    value = r"\$\{(?:\"[^\"\n]*\"|'[^'\n]*'|\{[^{}]*\}|[^{}\"'])*\}"
    return re.sub(value, lambda m: blank(m, TEMPLATE_VALUE), text)


def check(text, fragment=False):
    """The findings of all rules, in line order.

    A fragment is a template or a part of a file: it needs no {} around it.
    """
    try:
        json.loads(text)
        return []  # The guide wants JSON's own syntax for these
    except ValueError:
        pass
    if fragment:
        text = without_mako(text)
    return Checker(text, fragment).run()


def parse_changed_lines(diff):
    """The new line numbers in a `git diff -U0` of one file."""
    changed = set()
    for m in re.finditer(r"^@@ -\S+ \+(\d+)(?:,(\d+))? @@", diff, flags=re.M):
        first, count = int(m[1]), int(m[2] or 1)
        changed.update(range(first, first + count))
    return changed


def changed_lines(path, commit):
    """Lines that differ from where the current branch left `commit`."""

    def git(*args):
        return subprocess.run(["git", "-C", path.parent, *args],
                              check=True,
                              capture_output=True,
                              text=True).stdout

    base = git("merge-base", commit, "HEAD").strip()
    if not git("ls-files", "--", path.name):
        return None  # Not in git yet, so all of it is new
    return parse_changed_lines(
        git("diff", "-U0", "--no-color", "--no-ext-diff", base, "--",
            path.name))


def parse_rules(text):
    if text == "all":
        return list(RULES)
    rules = text.split(",")
    for rule in rules:
        if rule not in RULES:
            raise argparse.ArgumentTypeError(f"no rule named '{rule}'")
    return rules


def main():
    rule_help = "\n".join(
        f"  {name:16} {'*' if name in DEFAULT_RULES else ' '} {what}"
        for name, what in RULES.items())
    parser = argparse.ArgumentParser(
        description=__doc__,
        epilog=f"rules (* is on by default):\n{rule_help}",
        formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--rules",
                        type=parse_rules,
                        default=DEFAULT_RULES,
                        metavar="RULE,...",
                        help="check only these rules, or 'all'")
    parser.add_argument("--changed-since",
                        metavar="COMMIT",
                        help="report only lines changed since the branch left "
                        "COMMIT, uncommitted changes included")
    parser.add_argument("--exit-zero",
                        action="store_true",
                        help="exit with 0 even if there are findings")
    parser.add_argument("file", nargs="+", type=Path)
    args = parser.parse_args()

    found = failed = False
    for path in args.file:
        try:
            findings = check(path.read_text(encoding="utf-8"),
                             fragment=path.suffix != ".hjson")
            changed = (changed_lines(path, args.changed_since)
                       if args.changed_since else None)
        except (OSError, UnicodeDecodeError) as e:
            print(f"{path}: can't read it: {e}", file=sys.stderr)
            failed = True
            continue
        except subprocess.CalledProcessError as e:
            print(f"{path}: git failed: {e.stderr.strip()}", file=sys.stderr)
            failed = True
            continue
        for line, rule, message in findings:
            if rule == SYNTAX:
                message += ", the rest of the file is not checked"
            elif rule not in args.rules:
                continue
            elif changed is not None and line not in changed:
                continue
            print(f"{path}:{line}: {message} [{rule}]")
            found = True
    if failed:
        return 2
    return int(found and not args.exit_zero)


if __name__ == "__main__":
    sys.exit(main())
