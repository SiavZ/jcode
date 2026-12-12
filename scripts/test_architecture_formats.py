# Purpose: Keep upstream source and data formats classified without accepting unknown suffixes.
import unittest

from scripts.architecture.headers import first_comment
from scripts.architecture.physical_lines import DATA_SUFFIXES, language


class FormatTests(unittest.TestCase):
    def test_upstream_formats_keep_source_and_data_distinct(self):
        self.assertEqual(language('packaging/elastic-sandbox/Dockerfile', b'FROM ubuntu'), 'dockerfile')
        self.assertEqual(language('verification/tla/ReloadRecovery.tla', b'MODULE Model'), 'tla')
        self.assertEqual(first_comment('\\* Purpose: Check recovery.\nMODULE Model', 'tla'),
                         ['Purpose: Check recovery.'])
        self.assertTrue({'.ndjson', '.cfg', '.path'} <= DATA_SUFFIXES)
        self.assertIsNone(language('docs/blob.weird', b'opaque'))
        self.assertNotIn('.weird', DATA_SUFFIXES)


if __name__ == '__main__':
    unittest.main()
