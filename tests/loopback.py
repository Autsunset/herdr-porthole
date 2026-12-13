import http.server
import base64
import hashlib
import os
import secrets
import selectors
import signal
import socket
import ssl
import struct
import subprocess
import sys
import zlib

measure_previews = sys.argv[1:] == ["previews"]
signal.alarm(240 if measure_previews else 45)
marker = secrets.token_hex(16)


class Page(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def handle(self):
        try:
            super().handle()
        except ssl.SSLError as error:
            if error.reason != "SSLV3_ALERT_CERTIFICATE_UNKNOWN":
                raise

    def do_GET(self):
        self.close_connection = True
        if self.path == f"/{marker}/download":
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Disposition", "attachment; filename=fixture.txt")
            self.send_header("Content-Length", str(len(marker)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(marker.encode("ascii"))
            return
        if self.path == f"/{marker}/redirect":
            self.send_response(302)
            self.send_header("Location", f"http://127.0.0.1:{second.server_port}/{marker}/stream")
            self.send_header("Set-Cookie", f"route={marker}; SameSite=Lax; Path=/")
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        if self.path == f"/{marker}/ws" and self.headers.get("Sec-WebSocket-Key"):
            challenge = self.headers["Sec-WebSocket-Key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
            self.send_response(101)
            self.send_header("Upgrade", "websocket")
            self.send_header("Connection", "Upgrade")
            self.send_header("Sec-WebSocket-Accept", base64.b64encode(hashlib.sha1(challenge.encode()).digest()).decode())
            self.end_headers()
            self.wfile.write(bytes((129, len(marker))) + marker.encode() + b"\x88\x00")
            return
        if self.path == f"/{marker}/sse":
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(f"data: {marker}\n\n".encode())
            return
        if self.path == f"/{marker}/stream" and self.server is second:
            body = """<title>pending</title><link rel="icon" href="data:,"><script>
            const ws = new WebSocket('ws://127.0.0.1:PORT/TOKEN/ws');
            const events = new EventSource('/TOKEN/sse');
            Promise.all([ws, events].map(source => new Promise(resolve => {
              source.onmessage = event => resolve(event.data);
            }))).then(results => {
              events.close();
              if (results.every(item => item === 'TOKEN') && document.cookie.includes('route=TOKEN'))
                document.title = 'verified-TOKEN';
            });
            </script>""".replace("TOKEN", marker).replace("PORT", str(ipv4.server_port)).encode()
            self.send_page(body)
            return
        if self.path != f"/{marker}?test=1":
            self.send_error(404)
            return
        body = (
            "<title>invalid</title><link rel='icon' href='data:,'>"
            "<script>if(location.hash==='#fragment')"
            f"document.title='{marker}:'+location.hostname;</script>"
        ).encode("ascii")
        self.send_page(body)

    def send_page(self, body):
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


class Loopback6(http.server.ThreadingHTTPServer):
    address_family = socket.AF_INET6


def preview_image(index):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    pixels = b"".join(b"\0" + bytes((index, row % 256, 255 - index)) * 800 for row in range(600))
    header = struct.pack(">IIBBBBB", 800, 600, 8, 2, 0, 0, 0)
    encoded = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
               + chunk(b"IDAT", zlib.compress(pixels, 1)) + chunk(b"IEND", b""))
    descriptor = os.memfd_create("porthole-preview-benchmark")
    if os.write(descriptor, encoded) != len(encoded):
        raise OSError("incomplete preview image")
    return descriptor


if measure_previews:
    descriptors = [preview_image(index) for index in range(100)]
    print("previews", os.getpid(), *descriptors, flush=True)
    sys.stdin.buffer.read(1)
    sys.exit(0)


def untrusted_https():
    key = os.memfd_create("porthole-test-key")
    cert = os.memfd_create("porthole-test-cert")
    try:
        key_path = f"/proc/self/fd/{key}"
        cert_path = f"/proc/self/fd/{cert}"
        subprocess.run([
            "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
            "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost",
            "-days", "1", "-keyout", key_path, "-out", cert_path,
        ], stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
            pass_fds=(key, cert), timeout=5, check=True)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert_path, key_path)
    except (OSError, subprocess.SubprocessError):
        return None
    finally:
        os.close(key)
        os.close(cert)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page)
    server.socket = context.wrap_socket(server.socket, server_side=True, do_handshake_on_connect=False)
    return server


with selectors.DefaultSelector() as events:
    ipv4 = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page)
    second = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page)
    events.register(ipv4, selectors.EVENT_READ)
    events.register(second, selectors.EVENT_READ)
    events.register(sys.stdin, selectors.EVENT_READ)
    try:
        ipv6 = Loopback6(("::1", 0), Page)
    except OSError:
        ipv6 = None
    if ipv6:
        events.register(ipv6, selectors.EVENT_READ)
    tls = untrusted_https()
    if tls:
        events.register(tls, selectors.EVENT_READ)
    fixture = os.memfd_create("porthole-preview-test")
    os.write(fixture, base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="))
    os.ftruncate(fixture, 9 * 1024 * 1024)
    print(marker, ipv4.server_port, ipv6.server_port if ipv6 else 0, os.getpid(), fixture,
          tls.server_port if tls else 0, flush=True)
    while True:
        for key, _ in events.select():
            if key.fileobj is sys.stdin:
                sys.exit(0)
            key.fileobj.handle_request()
