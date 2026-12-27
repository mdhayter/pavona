#!/usr/bin/env python3
# Copyright Mark Hayter.
# Licensed under the Apache License, Version 2.0, see LICENSE for details.
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for lint_hjson_style.

The examples marked "Guide" are copied from
doc/contributing/style_guides/hjson_usage_style.md, each under its heading.
"""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import lint_hjson_style as lint


def found(text, fragment=True):
    return [(f.line, f.rule) for f in lint.check(text, fragment)]


class GuideExamplesTest(unittest.TestCase):

    def assert_clean(self, text, fragment=True):
        self.assertEqual(lint.check(text, fragment), [])

    def test_file_format(self):
        self.assert_clean("""\
  key1: "value1",
  // Now a key with a long value
  key2: '''
        A long descriptive value2 that can
        span over multiple lines
        '''
""")

    def test_file_delimiters_and_header(self):
        self.assert_clean("""\
// Copyright Organization/Name.
// Licensed under the Apache License, Version 2.0, see LICENSE for details.
// SPDX-License-Identifier: Apache-2.0
{
  // details...
}
""",
                          fragment=False)
        # The guide has "..." for the other entries.
        self.assert_clean("""\

{
  "SPDX-License-Identifier": "Apache-2.0",
  "key": 1
}
""",
                          fragment=False)

    def test_simple_entries(self):
        self.assert_clean("""\
      // This is recommended usage and will work as expected
      { name: "fred", tag: "2", desc: "fred has tag 2" }
""")

    def test_simple_entries_bad(self):
        # A number does end at the comma, whatever the guide says, and is
        # deliberately not reported.
        bad = """\
      // This will cause confusion. The value for tag
      // is the rest of the line after the colon
      // so desc is not defined and the close } is lost
      { name: "fred", tag: 2, desc: "fred has tag 2" }
"""
        self.assert_clean(bad)
        # Other text does take the rest of the line.
        self.assertEqual(found(bad.replace("tag: 2,", "tag: two,")),
                         [(4, "syntax"), (4, "unquoted-text")])

    def test_groups(self):
        self.assert_clean("""\
    { name:"odd", value:"1", desc:"odd parity"}
""")
        self.assert_clean("""\
    {
      name:"odd",
      value:"1",
      desc:"odd parity"
    }
""")
        self.assert_clean("""\
    { name:"odd",
      value:"1",
      desc:"odd parity"
    }
""")

    def test_groups_bad(self):
        self.assertEqual(
            found("""\
    { name:"odd",
      value:"1",
      desc:"odd parity"}
"""), [(3, "closing-bracket")])

    def test_lists(self):
        self.assert_clean("""\
  registers: [{name:"reg1", desc:"description 1"},
              {name:"reg2", desc:"description 2"}]
""")
        self.assert_clean("""\
  registers: [
    {
      name:"reg1",
      desc:"description 1"
    },
    {
      name:"reg2",
      desc:"description 2"
    }
  ]
""")

    def test_long_strings(self):
        self.assert_clean("""\
       key: '''
            A long descriptive value that can
            span over multiple lines
            '''
""")
        self.assert_clean("""\
       key: '''A long descriptive value that can
            span over multiple lines
            '''
""")


class RulesTest(unittest.TestCase):
    """What the guide has no example for."""

    def test_closing_bracket(self):
        self.assertEqual(found('{\n  a: {\n    b: "1"\n    }\n}\n'),
                         [(4, "closing-bracket")])
        self.assertEqual(found('{\n  a: [\n    "1",\n    "2"]\n}\n'),
                         [(4, "closing-bracket")])

    def test_indent(self):
        self.assertEqual(found('{\n   a: "1"\n}\n'), [(2, "indent")])
        self.assertEqual(found('{\n  a: [\n      "1"\n  ]\n}\n'),
                         [(3, "indent")])

    def test_indent_from_line_key_or_bracket(self):
        # The line starts at column 0, the key at 2 and the bracket at 5.
        for col in range(9):
            text = f"{{ w: {{\n{' ' * col}a: \"1\"\n  }}\n}}\n"
            good = col in (2, 4, 7)
            self.assertEqual(found(text), [] if good else [(2, "indent")], col)

    def test_long_string(self):
        self.assertEqual(found("{\n  a: '''\n     text'''\n}\n"),
                         [(3, "long-string")])
        self.assertEqual(found("{\n  a: '''\n     text\n       '''\n}\n"),
                         [(4, "long-string")])
        # In line with the opening quotes, but after text
        self.assertEqual(found("{\n  a: '''\n  abc'''\n}\n"),
                         [(3, "long-string")])

    def test_long_string_in_line(self):
        # The key is at column 2, the opening quotes at 5 and the text at 8.
        for col in range(10):
            text = f"{{\n  a: '''\n        b\n{' ' * col}'''\n}}\n"
            good = col in (2, 5, 8)
            self.assertEqual(found(text), [] if good else [(4, "long-string")],
                             col)

    def test_delimiters(self):
        text = 'a: "1"\n'
        self.assertEqual(found(text), [])
        self.assertEqual(found(text, fragment=False), [(1, "delimiters")] * 2)
        self.assertEqual(found('{ a: "1"\n}\n', fragment=False),
                         [(1, "delimiters")])
        self.assertIn((2, "delimiters"),
                      found('{\n  a: "1" }\n', fragment=False))

    def test_entry_layout(self):
        self.assertEqual(found('{\n  a: "1", b: "2"\n}\n'),
                         [(2, "entry-layout")])
        self.assertEqual(found('{a: "1",\n  b: "2"\n}\n'),
                         [(1, "entry-layout")])

    def test_quoted_key(self):
        # With a comment it isn't JSON, so the exception for that doesn't hold.
        self.assertEqual(found('{\n  "a": "1", // x\n}\n'),
                         [(2, "quoted-key")])
        self.assertEqual(found("{\n  \"top.a\": '',\n}\n"), [])

    def test_unquoted_text(self):
        for value in ("uart", "1.0.0", "2 bits", "truely"):
            self.assertEqual(found(f"{{\n  a: {value}\n}}\n"),
                             [(2, "unquoted-text")], value)
        for value in ("true", "false", "null", "2", "-1.5e3"):
            self.assertEqual(found(f"{{\n  a: {value}, b: [{value}]}}\n"),
                             [(2, "closing-bracket"),
                              (2, "entry-layout")], value)

    def test_syntax(self):
        for text, line in (("{\n  a: '''\n  x\n}\n", 2), ('{\n  a: "1"\n', 1),
                           ('{\n  a: ["1"}\n}\n', 2), ("{\n  a\n}\n", 2)):
            self.assertEqual(found(text), [(line, "syntax")], text)

    def test_brackets_in_strings_and_comments(self):
        self.assertEqual(
            found("{\n  // }\n  # ]\n  /* {\n  */\n  a: \"}\",\n"
                  "  b: '''\n     { [\n     '''\n}\n"), [])

    def test_mako(self):
        self.assertEqual(
            found('<%\n  x = {\n%>\n{\n  ## {\n% if y["{"]:\n'
                  '  a: ${y["}"]},\n% endif\n<%include file="b"/>\n}\n'), [])


class ChangedLinesTest(unittest.TestCase):

    def test_parse(self):
        diff = """\
--- a/x.hjson
+++ b/x.hjson
@@ -2 +2 @@ {
-  a: "1"
+  a: "2"
@@ -5,0 +6,3 @@ {
+  b
@@ -9,2 +12,0 @@ {
-  c
"""
        self.assertEqual(lint.parse_changed_lines(diff), {2, 6, 7, 8})
        self.assertEqual(lint.parse_changed_lines(""), set())


class CommandTest(unittest.TestCase):

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)

    def write(self, name, text):
        (self.dir / name).write_text(text)

    def git(self, *args):
        config = [
            "user.name=a", "user.email=a@example.com", "commit.gpgsign=false"
        ]
        options = [option for c in config for option in ("-c", c)]
        subprocess.run(["git", "-C", self.dir, *options, *args],
                       check=True,
                       capture_output=True)

    def run_lint(self, *args):
        result = subprocess.run([sys.executable, lint.__file__, *args],
                                cwd=self.dir,
                                capture_output=True,
                                text=True)
        return result.returncode, result.stdout, result.stderr

    def test_rules(self):
        self.write("a.hjson", '{\n   a: uart\n}\n')
        self.assertEqual(
            self.run_lint("a.hjson")[:2],
            (1, "a.hjson:2: not indented by 2 from its group [indent]\n"))
        status, out, _ = self.run_lint("--rules", "all", "a.hjson")
        self.assertEqual((status, out.count("\n")), (1, 2))
        self.assertEqual(
            self.run_lint("--rules", "closing-bracket,quoted-key",
                          "a.hjson")[:2], (0, ""))

    def test_exit_zero(self):
        self.write("a.hjson", '{\n   a: "1"\n}\n')
        status, out, _ = self.run_lint("--exit-zero", "a.hjson")
        self.assertEqual((status, out.count("\n")), (0, 1))
        self.assertEqual(self.run_lint("--exit-zero", "no.hjson")[0], 2)

    def test_failures(self):
        self.assertEqual(self.run_lint()[0], 2)
        self.assertEqual(self.run_lint("--rules", "indnt", "a.hjson")[0], 2)
        status, _, err = self.run_lint("missing.hjson")
        self.assertEqual(status, 2)
        self.assertIn("missing.hjson: can't read it", err)
        self.write("a.hjson", "{\n}\n")
        self.git("init", "-b", "main")
        self.assertEqual(
            self.run_lint("--changed-since", "nowhere", "a.hjson")[0], 2)

    def test_syntax_is_always_reported(self):
        self.write("a.hjson", "{\n  a: [\n}\n")
        status, out, _ = self.run_lint("--rules", "indent", "a.hjson")
        self.assertEqual(status, 1)
        self.assertIn("a.hjson:3: } closes nothing, the rest", out)

    def test_changed_since(self):
        self.git("init", "-b", "main")
        self.write("a.hjson", '{\n   a: "1",\n   b: "1",\n   c: "1",\n}\n')
        self.git("add", ".")
        self.git("commit", "-m", "base")
        self.git("checkout", "-b", "work")
        since_main = ("--changed-since", "main", "a.hjson")
        self.assertEqual(self.run_lint(*since_main), (0, "", ""))

        self.write("a.hjson", '{\n   a: "1",\n   b: "2",\n   c: "1",\n}\n')
        self.git("commit", "-a", "-m", "change b")
        # Changes on main after the branch left it don't count.
        self.git("checkout", "main")
        self.write("a.hjson", '{\n   a: "3",\n   b: "1",\n   c: "1",\n}\n')
        self.git("commit", "-a", "-m", "change a")
        self.git("checkout", "work")
        status, out, _ = self.run_lint(*since_main)
        self.assertEqual((status, out.count("\n")), (1, 1))
        self.assertIn("a.hjson:3:", out)

        # Uncommitted changes do, and so does a file that git doesn't have.
        self.write("a.hjson", '{\n   a: "1",\n   b: "2",\n   c: "2",\n}\n')
        self.assertEqual(self.run_lint(*since_main)[1].count("\n"), 2)
        self.write("new.hjson", '{\n   a: "1",\n   b: "2",\n}\n')
        self.assertEqual(
            self.run_lint("--changed-since", "main",
                          "new.hjson")[1].count("\n"), 2)


if __name__ == "__main__":
    unittest.main()
