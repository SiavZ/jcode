#!/usr/bin/env python3
"""Offline tests for the update rehearsal's release server."""

import argparse
import http.server
from pathlib import Path
import tempfile
import threading
import unittest
import urllib.error
import urllib.request

from update_rehearsal import Scenario, make_handler


class RehearsalServer(unittest.TestCase):
    def test_range_at_or_past_the_end_is_416(self):
        with tempfile.TemporaryDirectory() as temp:
            tarball = Path(temp) / "asset"
            tarball.write_bytes(b"0123456789")
            args = argparse.Namespace(server_log=str(Path(temp) / "log"), rate=0, drop_at=None)
            handler = make_handler(Scenario(args, tarball, "", "asset", "1.0.0"))
            server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                def get(start):
                    url = f"http://127.0.0.1:{server.server_port}/asset.tar.gz"
                    return urllib.request.urlopen(
                        urllib.request.Request(url, headers={"Range": f"bytes={start}-"}), timeout=5)

                with get(4) as response:
                    self.assertEqual((response.status, response.read()), (206, b"456789"))
                for start in (10, 11):
                    with self.assertRaises(urllib.error.HTTPError) as caught:
                        get(start)
                    self.assertEqual(caught.exception.code, 416)
                    self.assertEqual(caught.exception.headers["Content-Range"], "bytes */10")
                    caught.exception.close()
            finally:
                server.shutdown()
                server.server_close()
                thread.join(timeout=5)


if __name__ == "__main__":
    unittest.main()
