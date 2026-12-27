"""Serving a JAZMIN file's embedded files over HTTP, with the WSGI helper (spec 6.8, USER-GUIDE 27.13).

    python examples/serve_files.py          (in python/, with the package installed)

It writes a small file with a page, an image and a document, opens it, and drives `jazmin.serve_files` with a few
requests — a page, a byte range, a conditional request, a missing file — printing each answer. No network: it calls
the WSGI application directly, the way a test would. `jazmin.serve_files_asgi` is the same for ASGI (Starlette,
FastAPI). The key is made up; never use example keys for real data.
"""

import tempfile
from pathlib import Path

import jazmin

PAGE = b"<!doctype html><title>Claim</title><p>Photo of the damage.</p>"
PHOTO = bytes((i * 7 + 3) & 255 for i in range(500_000))  # stand-in for a real JPEG


def request(app, path, method="GET", **headers):
    """Call the WSGI app once and return (status:int, headers:dict, body:bytes)."""
    environ = {"REQUEST_METHOD": method, "PATH_INFO": path}
    for name, value in headers.items():
        environ["HTTP_" + name.upper()] = value
    captured = {}

    def start_response(status, response_headers):
        captured["status"] = int(status.split(" ", 1)[0])
        captured["headers"] = {name.lower(): value for name, value in response_headers}

    body = app(environ, start_response)
    try:
        data = b"".join(body)
    finally:
        if hasattr(body, "close"):
            body.close()
    return captured["status"], captured["headers"], data


def main():
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "claims.jzm"
        key = jazmin.generate_key()
        jazmin.write(
            path, [{"name": "id", "type": "int"}], [{"id": 1}], key=key,
            files=[
                {"path": "claims/CL-0015/index.html", "content": PAGE},
                {"path": "claims/CL-0015/photo-1.bin", "content": PHOTO},
            ],
            package={"entry": "claims/CL-0015/index.html"},
        )

        with jazmin.open(path, key=key) as reader:
            # What this key can see is what is served; a request outside /files/ or a 404 goes to the fallback.
            def fallback(environ, start_response):
                start_response("404 Not Found", [("content-type", "text/plain; charset=utf-8")])
                return [b"no such page"]

            app = jazmin.serve_files(reader, prefix="/files/", fallback=fallback)

            print("1. A page gets the document's security policy and a sandbox")
            status, headers, body = request(app, "/files/claims/CL-0015/index.html")
            print("   status:", status, "| type:", headers["content-type"])
            print("   policy:", headers["content-security-policy"][:60], "...")

            print("2. A whole file streams, with an ETag (its SHA-256) for caching")
            status, headers, body = request(app, "/files/claims/CL-0015/photo-1.bin")
            print("   status:", status, "| length:", headers["content-length"], "| etag:", headers["etag"][:18], "...")

            print("3. The same ETag back as If-None-Match is answered 304")
            status, _headers, body = request(app, "/files/claims/CL-0015/photo-1.bin",
                                             IF_NONE_MATCH=headers["etag"])
            print("   status:", status, "| body bytes:", len(body))

            print("4. A byte range (one per request) is served from its blocks: 206")
            status, headers, body = request(app, "/files/claims/CL-0015/photo-1.bin", RANGE="bytes=100000-100099")
            print("   status:", status, "| content-range:", headers["content-range"], "| body bytes:", len(body))

            print("5. A file this key cannot see is 404, and falls through to the fallback")
            status, _headers, body = request(app, "/files/claims/CL-9999/secret.bin")
            print("   status:", status, "| body:", body.decode())


if __name__ == "__main__":
    main()
