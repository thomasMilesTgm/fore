#!/usr/bin/env python3
"""Serve only the viewer, its model mapping and the selected recording."""
import http.server
import pathlib
import sys
import urllib.parse


def handler(directory, recording=""):
    root = pathlib.Path(directory).resolve()
    replay = pathlib.Path(recording).resolve() if recording else None
    models = root.parent / "models"

    class Viewer(http.server.SimpleHTTPRequestHandler):
        def __init__(self, *args, **kwargs):
            super().__init__(*args, directory=str(root), **kwargs)

        def translate_path(self, path):
            url_path = urllib.parse.unquote(urllib.parse.urlsplit(path).path)
            if ".." in pathlib.PurePosixPath(url_path).parts:
                raise PermissionError("traversal")
            if replay and url_path == "/replay.jsonl.gz":
                return str(replay)
            resolved = pathlib.Path(super().translate_path(path)).resolve()
            mapped = (url_path.startswith("/models/") or url_path == "/models")
            allowed_models = (mapped and models.resolve() == models
                              and (root / "models").is_symlink()
                              and (root / "models").resolve() == models
                              and resolved.is_relative_to(models))
            if not resolved.is_relative_to(root) and not allowed_models:
                raise PermissionError("outside viewer")
            return str(resolved)

        def send_head(self):
            try:
                return super().send_head()
            except (PermissionError, RuntimeError):
                self.send_error(404)
                return None

    return Viewer


if __name__ == "__main__":
    port, directory, recording = sys.argv[1:]
    http.server.ThreadingHTTPServer(("127.0.0.1", int(port)),
                                    handler(directory, recording)).serve_forever()
