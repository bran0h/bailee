#!/usr/bin/env python3
"""End-to-end smoke test for a bailee binary. Standard library only.

Usage: scripts/smoke-test.py path/to/bailee
"""

import json
import os
import smtplib
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from email.message import EmailMessage


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def start(binary, smtp, http, storage):
    proc = subprocess.Popen(
        [binary, "--smtp", f"127.0.0.1:{smtp}", "--http", f"127.0.0.1:{http}", "--storage", storage],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    for _ in range(100):
        try:
            urllib.request.urlopen(f"http://127.0.0.1:{http}/healthz", timeout=1)
            return proc
        except OSError:
            time.sleep(0.05)
    proc.kill()
    sys.exit("bailee did not start")


def get(http, path):
    with urllib.request.urlopen(f"http://127.0.0.1:{http}{path}", timeout=30) as r:
        body = r.read()
        return json.loads(body) if r.headers.get_content_type() == "application/json" else body.decode()


def send(smtp, subject, to="dev@example.com"):
    m = EmailMessage()
    m["Subject"] = subject
    m["From"] = "App <app@example.com>"
    m["To"] = to
    m.set_content("Your code is 482913. Confirm: https://example.com/confirm?t=abc")
    m.add_alternative('<p>Code <b>482913</b></p><a href="https://example.com/confirm?t=abc">Confirm</a>', subtype="html")
    with smtplib.SMTP("127.0.0.1", smtp, timeout=10) as s:
        s.login("any", "thing")
        s.send_message(m)


def check(cond, what):
    print(("ok   " if cond else "FAIL ") + what)
    if not cond:
        sys.exit(1)


def main():
    binary = sys.argv[1]
    smtp, http = free_port(), free_port()
    storage = tempfile.mkdtemp(prefix="bailee-smoke-")
    proc = start(binary, smtp, http, storage)
    try:
        # A waiting request returns as soon as matching mail arrives.
        since = int(time.time() * 1000)
        result = {}
        t = threading.Thread(target=lambda: result.update(get(http, f"/api/messages/latest?to=dev@example.com&since={since}&wait=10s")))
        t.start()
        time.sleep(0.3)
        send(smtp, "Welcome")
        t.join()
        check(result.get("subject") == "Welcome", "latest?wait returns the new message")
        mid = result["id"]

        codes = get(http, f"/api/messages/{mid}/codes")
        check(codes["first"] == "482913", "codes endpoint finds the verification code")
        links = get(http, f"/api/messages/{mid}/links")
        check(any(l["text"] == "Confirm" for l in links), "links endpoint finds the confirm link")

        v2 = get(http, "/api/v2/messages")
        check(v2["total"] == 1 and v2["items"][0]["Content"]["Headers"]["Subject"] == ["Welcome"], "MailHog v2 API")
        search = get(http, "/api/v2/search?kind=to&query=dev@example.com")
        check(search["total"] == 1, "MailHog search")

        metrics = get(http, "/metrics")
        check("bailee_messages_received_total 1" in metrics, "Prometheus metrics")

        html = get(http, "/")
        check("<html" in html.lower(), "web UI is embedded")
    finally:
        proc.terminate()
        proc.wait()

    # Persistence: the message survives a restart.
    proc = start(binary, smtp, http, storage)
    try:
        check(get(http, "/api/messages")["total"] == 1, "messages persist across restarts")
    finally:
        proc.terminate()
        proc.wait()
    print("all smoke tests passed")


if __name__ == "__main__":
    main()
