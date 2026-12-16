# Purpose: Check classification and header rendering against source language rules.
# Invariants: Generated headers preserve legal notices and source syntax. Unknown suffixes stay unclassified.
# Outbound module/file tree:
# scripts/test_architecture_formats.py
# ├── external: node [test]
# ├── external: pathlib [test]
# ├── external: rustc [test]
# ├── external: shutil [test]
# ├── external: sqlite3 [test]
# ├── external: subprocess [test]
# ├── external: tempfile [test]
# ├── external: unittest [test]
# ├── scripts/architecture/headers.py
# ├── scripts/architecture/physical_lines.py
# ├── scripts/architecture/render_headers.py
# └── scripts/test_architecture.py
import shutil
import sqlite3
import subprocess
import tempfile
import unittest
from pathlib import Path

from scripts.architecture.headers import first_comment, verify
from scripts.architecture.physical_lines import DATA_SUFFIXES, LANGUAGES, language
from scripts.architecture.render_headers import render
from scripts.test_architecture import node, source


class FormatTests(unittest.TestCase):
    def test_upstream_formats_keep_source_and_data_distinct(self):
        self.assertEqual(language('packaging/elastic-sandbox/Dockerfile', b'FROM ubuntu'), 'dockerfile')
        self.assertEqual(language('verification/tla/ReloadRecovery.tla', b'MODULE Model'), 'tla')
        self.assertEqual(first_comment('\\* Purpose: Check recovery.\nMODULE Model', 'tla'),
                         ['Purpose: Check recovery.'])
        self.assertTrue({'.ndjson', '.cfg', '.path'} <= DATA_SUFFIXES)
        self.assertIsNone(language('docs/blob.weird', b'opaque'))
        self.assertNotIn('.weird', DATA_SUFFIXES)

    def test_line_comment_formats_match_inventory(self):
        for suffix, lang in LANGUAGES.items():
            path = 'example' + suffix
            with self.subTest(path=path):
                if lang in ('css', 'html', 'embedded-source'):
                    with self.assertRaises(ValueError):
                        render('', path, node(), [])
                    continue
                text = render('', path, node(), [])
                self.assertEqual(verify(text, lang, path, node(), []), [])
                self.assertEqual(render(text, path, node(), []), text)
        with self.assertRaises(ValueError):
            render('{}', 'data.json', node(), [])
        self.assertEqual(first_comment('# Purpose: data', None), [])

    def test_script_and_sql_headers_replace_only_complete_generated_trees(self):
        for path, prefix, preamble, body in [
                ('cli.mjs', '// ', '#!/usr/bin/env node\r\n', '// Keep this.\r\nexport const x = 1;'),
                ('mod.ts', '// ', '', '/** Keep this. */\nexport const x: number = 1;'),
                ('query.sql', '-- ', '', '-- Keep this.\nSELECT 1;')]:
            with self.subTest(path=path):
                lang = language(path, b'')
                old = preamble + source(path, node()) + body
                self.assertTrue(verify(old, lang, path, node(), []))
                text = render(preamble + body, path, node(), [])
                self.assertEqual(text, preamble + source(path, node(), prefix=prefix) + body)
                self.assertEqual(render(old, path, node(), []), text)
                self.assertEqual(render(text, path, node(), []), text)
                self.assertEqual(verify(text, lang, path, node(), []), [])
                if lang == 'sql':
                    db = sqlite3.connect(':memory:')
                    self.addCleanup(db.close)
                    self.assertEqual(db.execute(text).fetchone(), (1,))
                if lang == 'javascript' and shutil.which('node'):
                    subprocess.run(['node', '--check', '--input-type=module'], input=text,
                                   text=True, check=True)

    def test_wrong_comment_syntax_and_legal_notices(self):
        for lang in ('javascript', 'typescript', 'sql', 'protobuf'):
            self.assertEqual(first_comment('<!-- Purpose: wrong -->', lang), [])
            self.assertEqual(first_comment('# Purpose: wrong', lang), [])
        with self.assertRaises(ValueError):
            render('#!/usr/bin/env node\n/** @license MIT */\n', 'cli.js', node(), [])
        with self.assertRaisesRegex(ValueError, 'ambiguous'):
            render('// Purpose: manual\n// Outbound module/file tree:\n// └── note\n',
                   'cli.js', node(), [])

    def test_rust_include_headers_compile(self):
        text = render('pub fn run() {}\n', 'part.rs', node(), [])
        self.assertEqual(verify(text, 'rust', 'part.rs', node(), []), [])
        self.assertEqual(render(text, 'part.rs', node(), []), text)
        if shutil.which('rustc'):
            with tempfile.TemporaryDirectory() as work:
                Path(work, 'part.rs').write_text(text, encoding='utf-8')
                Path(work, 'lib.rs').write_text('include!("part.rs");\n', encoding='utf-8')
                subprocess.run(['rustc', '--crate-type=lib', '--emit=metadata', 'lib.rs'], cwd=work, check=True)
        self.assertTrue(text.startswith('// Purpose: '))


if __name__ == '__main__':
    unittest.main()
