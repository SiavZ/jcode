#!/usr/bin/env python3
"""Regression tests for production safety-budget classification."""
import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest import mock
import contextlib
import io


def load(name):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class ProductionLinesTests(unittest.TestCase):
    def test_cfg_test_qualified_functions_do_not_leak_into_production(self):
        for name in ("check_panic_budget", "check_swallowed_error_budget"):
            module = load(name)
            for signature in ("async fn", "pub(super) async fn", "unsafe fn", "const fn", "fn"):
                with self.subTest(scanner=name, signature=signature), tempfile.TemporaryDirectory() as directory:
                    path = Path(directory) / "source.rs"
                    path.write_text("\n".join([
                        "#[cfg(test)]", "#[allow(dead_code)]",
                        f"{signature} helper() {{",
                        "    nested({ dangerous.unwrap(); ignored.ok(); });", "}",
                        "async fn production() { real.expect(\"required\"); real.ok(); }",
                    ]))
                    lines = "\n".join(module.production_lines(path))
                    self.assertNotIn("dangerous", lines)
                    self.assertIn("real.expect", lines)
                    self.assertIn("real.ok", lines)

    def test_regressions_still_fail_without_writing_baselines(self):
        cases = [
            ("check_panic_budget", {"src/old.rs": 1}, {"src/old.rs": 2}),
            ("check_panic_budget", {"src/old.rs": 2}, {"src/new.rs": 1}),
            ("check_swallowed_error_budget", {"src/old.rs": {"dot_ok": 1}}, {"src/old.rs": {"dot_ok": 2}}),
            ("check_swallowed_error_budget", {"src/old.rs": {"dot_ok": 2}}, {"src/new.rs": {"dot_ok": 1}}),
        ]
        for name, old, current in cases:
            module = load(name)
            baseline = {"version": 1, "tracked_files": old}
            if name == "check_panic_budget":
                baseline["total"] = sum(old.values())
            else:
                baseline["total"] = module.grand_total(old)
                baseline["totals_by_pattern"] = module.total_counts(old)
            with self.subTest(scanner=name, current=current), mock.patch.object(module, "parse_args", return_value=type("Args", (), {"update": False})()), mock.patch.object(module, "load_baseline", return_value=baseline), mock.patch.object(module, "current_counts", return_value=current), mock.patch.object(module, "write_baseline") as write, contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(module.main(), 1)
                write.assert_not_called()

    def test_inline_cfg_and_multiline_signature_do_not_hide_next_production_item(self):
        for name in ("check_panic_budget", "check_swallowed_error_budget"):
            module = load(name)
            with self.subTest(scanner=name), tempfile.TemporaryDirectory() as directory:
                path = Path(directory) / "source.rs"
                path.write_text('#[cfg(test)] fn helper() { fake.unwrap(); fake.ok(); }\n#[cfg(test)]\npub async fn multiline(\n    value: usize,\n) { fake.unwrap(); fake.ok(); }\nfn production() { real.unwrap(); real.ok(); }\n')
                text = "\n".join(module.production_lines(path))
                self.assertNotIn("fake", text)
                self.assertIn("real.unwrap()", text)
                self.assertIn("real.ok()", text)

    def test_literals_and_comments_do_not_count_or_unbalance_test_blocks(self):
        source = '''// fake.unwrap(); fake.ok(); {
/* nested /* fake.expect("bad"); */ fake.ok(); } */
const TEXT: &str = r##"fake.unwrap(); fake.ok(); {"##;
#[cfg(test)]
mod tests {
    const C: char = '}';
    fn helper() { fake.unwrap(); fake.ok(); }
}
fn real<'a>(value: &'a str) { real.unwrap(); real.ok(); }
'''
        for name in ("check_panic_budget", "check_swallowed_error_budget"):
            module = load(name)
            with self.subTest(scanner=name), tempfile.TemporaryDirectory() as directory:
                path = Path(directory) / "source.rs"
                path.write_text(source)
                text = "\n".join(module.production_lines(path))
                self.assertNotIn("fake", text)
                self.assertIn("real.unwrap()", text)
                self.assertIn("real.ok()", text)

    def test_external_test_modules_paths_nested_and_shared_references(self):
        for name in ("check_panic_budget", "check_swallowed_error_budget"):
            module = load(name)
            with self.subTest(scanner=name), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                (root / "src").mkdir()
                sources = {
                    "lib.rs": '#[cfg(test)]\n#[path = "renamed.rs"]\nmod checks;\nmod production;\n// #[cfg(test)] mod production;\nconst TEXT: &str = r#"mod production;"#;',
                    "renamed.rs": 'mod nested;\n#[path = "shared.rs"]\nmod shared;',
                    "renamed/nested.rs": 'fn helper() { fake.unwrap(); fake.ok(); }',
                    "production.rs": '#[path = "shared.rs"]\nmod shared;\nfn real() { real.unwrap(); real.ok(); }',
                    "shared.rs": 'fn real_shared() { real.unwrap(); real.ok(); }',
                }
                for relative, source in sources.items():
                    path = root / "src" / relative
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_text(source)
                with mock.patch.object(module, "REPO_ROOT", root), mock.patch.object(module, "SCAN_ROOTS", (root / "src",)):
                    files = {path.relative_to(root / "src").as_posix() for path in module.production_rust_files()}
                self.assertNotIn("renamed.rs", files)
                self.assertNotIn("renamed/nested.rs", files)
                self.assertIn("production.rs", files)
                self.assertIn("shared.rs", files)

    def test_non_test_cfg_and_unconditional_async_remain_counted(self):
        for name in ("check_panic_budget", "check_swallowed_error_budget"):
            module = load(name)
            with self.subTest(scanner=name), tempfile.TemporaryDirectory() as directory:
                path = Path(directory) / "source.rs"
                path.write_text('#[cfg(unix)]\npub async fn production() { value.unwrap(); value.ok(); }\n')
                self.assertIn("value.unwrap", "\n".join(module.production_lines(path)))


class UnsafeBudgetLexingTests(unittest.TestCase):
    """The unsafe ratchet must count code, not prose.

    crates/jcode-base/src/browser/assets.rs had zero unsafe blocks and was still
    reported at (2): one invariant comment and two error messages describing
    input the code rejects.
    """

    def count(self, source):
        module = load("check_unsafe_budget")
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "source.rs"
            path.write_text(source)
            return sum(len(module.PATTERN.findall(line)) for line in module.code_lines(path))

    def test_unsafe_in_prose_is_not_counted(self):
        for label, source in (
            ("whole-line comment", "// Invariants: reject unsafe archive paths.\nfn f() {}\n"),
            ("trailing comment", "fn f() {} // refusing an unsafe compatibility patch\n"),
            ("string literal", 'const E: &str = "unsafe path in zip: {}";\n'),
            ("raw string", 'const E: &str = r"refusing an unsafe patch";\n'),
            ("hashed raw string", 'const E: &str = r#"unsafe path in zip"#;\n'),
            ("byte string", 'const E: &[u8] = b"unsafe";\n'),
            ("escaped quote in string", 'const E: &str = "a \\" unsafe b";\n'),
            ("block comment", "/* unsafe\n   still unsafe */\nfn f() {}\n"),
        ):
            with self.subTest(label):
                self.assertEqual(self.count(source), 0)

    def test_real_unsafe_is_counted(self):
        for label, source in (
            ("block", "fn f() { unsafe { g(); } }\n"),
            ("fn", "pub unsafe fn f() {}\n"),
            ("impl", "unsafe impl Send for T {}\n"),
            ("after a block comment on the same line", "/* why */ unsafe { g(); }\n"),
            ("after a string on the same line", 'let m = "unsafe input"; unsafe { g(); }\n'),
            ("after a closed block comment spanning lines", "/* a\nb */ unsafe { g(); }\n"),
        ):
            with self.subTest(label):
                self.assertEqual(self.count(source), 1)

    def test_url_in_a_string_does_not_truncate_the_rest_of_the_line(self):
        module = load("check_unsafe_budget")
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "source.rs"
            path.write_text('let url = "https://example.com/x"; unsafe { g(); }\n')
            self.assertIn("unsafe { g(); }", "\n".join(module.code_lines(path)))
        self.assertEqual(self.count('let url = "https://example.com/x"; unsafe { g(); }\n'), 1)

    def test_unsafe_code_identifiers_are_not_the_keyword(self):
        self.assertEqual(self.count("#![allow(unsafe_code, unsafe_op_in_unsafe_fn)]\n"), 0)


class LetUnderscoreTests(unittest.TestCase):
    """`let _ = name;` silences an unused binding; it swallows no error."""

    def test_only_discarded_work_counts(self):
        pattern = load("check_swallowed_error_budget").PATTERNS["let_underscore"]
        for source, counted in (
            ("let _ = args;", False),
            ("let _ = self.field;", False),
            ("let _ = &guard;", False),
            ("let _ = Self::CONST;", False),
            ("let _ = manager.await;", True),
            ("let _ = tx.send(value);", True),
            ("let _ = fs::remove_file(&path);", True),
            ('let _ = write!(f, "x");', True),
            ("let _ = foo()?;", True),
            ("        let _ = tx", True),
            ("let _ = unused; let _ = send();", True),
        ):
            with self.subTest(source):
                self.assertEqual(bool(pattern.search(source)), counted)


if __name__ == "__main__":
    unittest.main()
