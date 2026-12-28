#!/usr/bin/env python3
"""scripts/product-lines.py on a small tree."""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TREE = {
    "crates/one/Cargo.toml": '[package]\nname = "one"\n',
    # Ten lines ship.
    "crates/one/src/lib.rs": '''\
//! Not this.
mod plain;
pub mod deep;
#[cfg(test)]
mod tests;
#[cfg(any(debug_assertions, feature = "tooling"))]
#[allow(dead_code)]
pub mod stills;
#[cfg(any(target_os = "macos", all(test, unix)))]
mod mac;
#[cfg(not(test))]
const REAL: &str = "// { not a comment";

/* Not
   this. */
pub fn spec() -> Spec {
    Spec {
        #[cfg(any(debug_assertions, feature = "tooling"))]
        scenes: stills::ALL,
    }
}
#[cfg(test)]
fn only<A, B>(a: A, b: B) -> char
where
    A: Copy,
{
    '}'
}
''',
    "crates/one/src/plain.rs": 'pub const SQL: &str = r#"\nselect "a" // counts\n"#;\n',
    "crates/one/src/deep/mod.rs": "mod inner {\n    mod low;\n}\n",
    "crates/one/src/deep/inner/low.rs": "fn low<'a>(_: &'a str) {}\n",
    "crates/one/src/mac.rs": "fn mac() {}\n",
    "crates/one/src/stills.rs": "pub const ALL: u8 = 1;\n",
    # A test may bring files with any name.
    "crates/one/src/tests.rs": '#[path = "review.rs"]\nmod review;\n',
    "crates/one/src/review.rs": "fn review() {}\n",
    "crates/one/tests/flows.rs": "fn flows() {}\n",
    "crates/two/Cargo.toml": '[package]\nname = "two"\n[[bin]]\nname = "two"\npath = "src/go.rs"\n',
    "crates/two/src/go.rs": '#[path = "elsewhere.rs"]\nmod other;\nfn main() {}\n',
    "crates/two/src/elsewhere.rs": "\n// Nothing.\nfn other() {}\n",
}
# lib.rs 10, plain 3, deep 3, low 1, mac 1; go.rs 3, elsewhere 1.
ONE, TWO = 18, 4


class ProductLines(unittest.TestCase):
    def run_on(self, limit, *args):
        with tempfile.TemporaryDirectory() as folder:
            for name, text in {**TREE, "scripts/product-lines.txt": f"{limit}\n"}.items():
                file = Path(folder, name)
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text(text)
            script = Path(__file__).with_name("product-lines.py")
            return subprocess.run([sys.executable, script, *args, folder], capture_output=True, text=True)

    def test_counts_only_what_ships(self):
        done = self.run_on(0)
        self.assertEqual(done.stdout.split(), ["one", str(ONE), "two", str(TWO), "sum", str(ONE + TWO)], done.stderr)

    def test_the_limit_itself_is_allowed(self):
        self.assertEqual(self.run_on(ONE + TWO, "--check").returncode, 0)

    def test_one_line_over_says_what_to_do(self):
        done = self.run_on(ONE + TWO - 1, "--check")
        self.assertEqual(done.returncode, 1)
        self.assertIn(f"write {ONE + TWO} into scripts/product-lines.txt", done.stderr)


if __name__ == "__main__":
    unittest.main()
