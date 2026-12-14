#!/usr/bin/env python3
"""Run with python3 scripts/test-viewer-server.py."""
import http.client
import http.server
import importlib.util
import pathlib
import tempfile
import threading
import unittest
import sys

sys.dont_write_bytecode = True

spec = importlib.util.spec_from_file_location("viewer_server", pathlib.Path(__file__).with_name("viewer-server.py"))
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class Confinement(unittest.TestCase):
    def test_hosted_recordings(self):
        # PAGES_ROOT can point at the artifact staged by the Pages workflow.
        import os
        root = pathlib.Path(os.environ.get("PAGES_ROOT",
            pathlib.Path(__file__).resolve().parent.parent / "viewer"))
        source = pathlib.Path(__file__).resolve().parent.parent / "viewer"
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), module.handler(root))
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            for name in ["demo", "figure8"]:
                for suffix in ["jsonl.gz", "captions.json"]:
                    path = f"recordings/{name}.{suffix}"
                    conn = http.client.HTTPConnection(*server.server_address)
                    try:
                        conn.request("GET", "/" + path)
                        response = conn.getresponse()
                        self.assertEqual(response.status, 200, path)
                        self.assertEqual(response.read(), (source / path).read_bytes())
                    finally:
                        conn.close()
        finally:
            server.shutdown()
            thread.join()
            server.server_close()

    def test_boundaries(self):
        with tempfile.TemporaryDirectory() as temp:
            base = pathlib.Path(temp)
            root = base / "repo" / "viewer"
            root.mkdir(parents=True)
            outside = base / "outside"
            outside.mkdir()
            (outside / "marker").write_text("outside")
            (root / "index.html").write_text("viewer")
            (root / ".not-served").symlink_to(outside / "marker")
            (root / "escape").symlink_to(outside)
            models = root.parent / "models"
            models.mkdir()
            (models / "mesh").write_text("mesh")
            (root / "models").symlink_to(models, target_is_directory=True)
            server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), module.handler(root))
            thread = threading.Thread(target=server.serve_forever)
            thread.start()
            def request(path, status, body=None):
                conn = http.client.HTTPConnection(*server.server_address)
                try:
                    conn.request("GET", path)
                    response = conn.getresponse()
                    self.assertEqual(response.status, status, path)
                    data = response.read()
                    if body is not None:
                        self.assertEqual(data, body)
                    self.assertNotIn(b"outside", data)
                finally:
                    conn.close()
            try:
                request("/", 200, b"viewer")
                request("/models/mesh", 200, b"mesh")
                for path in ["/../outside/marker", "/%2e%2e/outside/marker", "/escape/marker", "/.not-served"]:
                    request(path, 404)
                (models / "mesh").unlink()
                models.rmdir()
                models.symlink_to(outside, target_is_directory=True)
                request("/models/marker", 404)
            finally:
                server.shutdown()
                thread.join()
                server.server_close()


if __name__ == "__main__":
    unittest.main()
