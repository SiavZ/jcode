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
        self.assertTrue({'.ndjson', '.cfg', '.path', '.cron', '.conf'} <= DATA_SUFFIXES)
        self.assertEqual(language('test_needrestart.t', b'use strict;'), 'perl')
        self.assertEqual(language('Policy.lean.in', b'import FormLang.Refine'), 'lean')
        self.assertIsNone(language('unknown.in', b'opaque'))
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

    def test_large_inbound_tree_is_bounded_lossless_and_replaceable(self):
        consumers = [f'crates/sample/src/group_{i // 5}/consumer_{i:04}.rs' for i in range(1100)]
        body = '#![deny(unsafe_code)]\npub fn run() {}\n'
        path = 'lib.rs'
        original = render(body, path, node(), consumers[:100])
        self.assertIn('// └── ' + max(consumers[:100]) + '\n', original)
        text = render(original, path, node(), consumers[::-1])
        self.assertTrue(text.startswith('// Purpose: '))
        self.assertTrue(text.endswith(body))
        self.assertLess(text.count('\n'), 500)
        self.assertEqual(render(text, path, node(), consumers), text)
        self.assertEqual(render(text, path, node(), consumers[:100]), original)
        self.assertEqual(verify(text, 'rust', path, node(), consumers), [])

        recovered = []
        branches = text.split('// Inbound consuming file tree:\n// lib.rs\n')[1].split(body)[0]
        for line in branches.splitlines():
            self.assertLessEqual(len(line), 128)
            for group in line.removeprefix('// ├── ').removeprefix('// └── ').split('} '):
                directory, names = group.removeprefix('./').split('{')
                recovered.extend(directory + name for name in names.removesuffix('}').split(', '))
        self.assertCountEqual(recovered, consumers)
        for stale in (branches + text, text.replace('consumer_0000.rs', 'consumer_0001.rs'),
                      text.replace('}', '', 1), text.replace(body, '// └── ./extra/{bad.rs}\n' + body)):
            self.assertTrue(verify(stale, 'rust', path, node(), consumers))
        self.assertTrue(verify(text, 'rust', path, node(), consumers[:-1]))
        with self.assertRaisesRegex(ValueError, 'ambiguous'):
            render(text.replace('└── ./', '├── ./'), path, node(), consumers)

    def test_grouped_paths_escape_delimiters_and_preserve_script_syntax(self):
        consumers = [f'src/{i}.py' for i in range(100)] + ['a b/{x,y}%.py', 'café.py', 'a\nraise SystemExit']
        preamble = '#!/usr/bin/env python3\n# coding: utf-8\n'
        body = 'pass\n'
        text = render(preamble + body, 'a.py', node(), consumers)
        self.assertTrue(text.startswith(preamble))
        self.assertIn('./a%20b/{%7Bx%2Cy%7D%25.py}', text)
        self.assertIn('./{a%0Araise%20SystemExit, caf%C3%A9.py}', text)
        self.assertEqual(verify(text, 'python', 'a.py', node(), consumers), [])
        self.assertEqual(compile(text, 'a.py', 'exec').co_names, ())
        for bad in (consumers[0], '../source.py', 'bad\0name.py', None, 'x' * 121):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                render(text, 'a.py', node(), consumers + [bad])
        with self.assertRaisesRegex(ValueError, 'multiline'):
            render('', 'a.py', node(), ['a\nraise SystemExit'])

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
