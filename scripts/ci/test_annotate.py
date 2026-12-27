import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import annotate  # noqa: E402

TEST_LOG = """running 2 tests
test a::ok ... ok
test gui_tests::paths_work ... FAILED
test shot::screenshots ... FAILED

failures:

---- gui_tests::paths_work stdout ----

thread 'gui_tests::paths_work' (4242) panicked at crates\\axross-notepad\\src\\gui_tests.rs:77:5:
assertion `left == right` failed
  left: "a"
 right: "b"
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

---- shot::screenshots stdout ----

thread 'shot::screenshots' panicked at crates/axross-notepad/src/shot.rs:393:9:
screenshots not current, render them again: ["dark.png (1.20 % of the pixels)"]
"""

CLIPPY_LOG = """    Checking axross-notepad v0.1.0 (C:\\a\\axross-notepad\\crates\\axross-notepad)
error: this could be rewritten as `let...else`
   --> crates/axross-notepad/src/app.rs:123:9
    |
123 |         match x {
    |

error[E0599]: no method named `foo` found for struct `Bar`
  --> C:/a/axross-notepad/crates/axross-notepad-core/src/doc.rs:9:5
   |
error: could not compile `axross-notepad` (bin "axross-notepad") due to 2 previous errors
"""


class Annotate(unittest.TestCase):
    def test_failing_tests_have_names_places_and_messages(self):
        out = annotate.annotations_for("test", TEST_LOG)
        self.assertEqual(len(out), 2)
        self.assertIn("file=crates/axross-notepad/src/gui_tests.rs,line=77", out[0])
        self.assertIn("title=test failed%3A gui_tests%3A%3Apaths_work", out[0])
        self.assertIn("assertion `left == right` failed%0A  left: ", out[0])
        self.assertIn("dark.png (1.20 %25 of the pixels)", out[1])

    def test_compiler_and_clippy_errors_have_their_place(self):
        out = annotate.annotations_for("clippy", CLIPPY_LOG)
        self.assertEqual(len(out), 2)
        self.assertIn("file=crates/axross-notepad/src/app.rs,line=123", out[0])
        self.assertIn("file=crates/axross-notepad-core/src/doc.rs,line=9", out[1])
        self.assertIn("rustc E0599", out[1])

    def test_a_log_without_a_known_shape_gives_its_tail(self):
        out = annotate.annotations_for("build", "line one\nlinker exploded\n")
        self.assertEqual(len(out), 1)
        self.assertIn("linker exploded", out[0])

    def test_limits(self):
        many = "".join(
            "thread 't%d' panicked at a.rs:1:1:\n%s\n\n" % (i, "x" * 3000) for i in range(80)
        )
        out = annotate.annotations_for("test", many)
        self.assertEqual(len(out), 30)
        self.assertTrue(all(len(a) < 1100 for a in out))

    def test_workflow_command_escaping(self):
        a = annotate.annotation("error", "t,i:tle", "a\nb%", "f.rs", 3)
        self.assertEqual(a, "::error file=f.rs,line=3,title=t%2Ci%3Atle::a%0Ab%25")


if __name__ == "__main__":
    unittest.main()
