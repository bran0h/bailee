#!/usr/bin/env python3
"""Fill a running bailee with realistic demo mail (fictional brands only).

    python3 scripts/demo.py                 # SMTP on 127.0.0.1:1025
    python3 scripts/demo.py --port 2525

Used for the README screenshots, and handy for trying the UI.
"""

import argparse
import smtplib
import time
from email.message import EmailMessage
from email.utils import formatdate, make_msgid

BUTTON = (
    'display:inline-block;background:{bg};color:#fff;text-decoration:none;'
    'padding:12px 22px;border-radius:8px;font-weight:600'
)


def shell(brand, color, inner, footer="You're receiving this because you have an account."):
    return f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width">
<title>{brand}</title></head>
<body style="margin:0;background:#f4f4f7;font-family:-apple-system,Segoe UI,Roboto,Helvetica,Arial,sans-serif;color:#1f2330">
<table role="presentation" width="100%" cellpadding="0" cellspacing="0" style="background:#f4f4f7;padding:32px 12px">
<tr><td align="center">
<table role="presentation" width="100%" cellpadding="0" cellspacing="0" style="max-width:560px;background:#fff;border-radius:14px;overflow:hidden">
<tr><td style="background:{color};padding:22px 32px;color:#fff;font-size:20px;font-weight:700;letter-spacing:-.01em">{brand}</td></tr>
<tr><td style="padding:32px;font-size:15px;line-height:1.6">{inner}</td></tr>
<tr><td style="padding:18px 32px;background:#fafafb;color:#8a8fa0;font-size:12px">{footer}<br>
<a href="https://example.com/unsubscribe" style="color:#8a8fa0">Unsubscribe</a> · {brand}, 1 Example Street</td></tr>
</table></td></tr></table></body></html>"""


def message(sender, to, subject, text, html=None, project=None, unsubscribe=False):
    m = EmailMessage()
    m["From"], m["To"], m["Subject"] = sender, to, subject
    m["Date"] = formatdate(localtime=True)
    m["Message-ID"] = make_msgid(domain=sender.split("@")[-1].rstrip(">"))
    if project:
        m["X-Bailee-Project"] = project
    if unsubscribe:
        m["List-Unsubscribe"] = "<https://example.com/unsubscribe>, <mailto:unsubscribe@example.com>"
        m["List-Unsubscribe-Post"] = "List-Unsubscribe=One-Click"
    m.set_content(text)
    if html:
        m.add_alternative(html, subtype="html")
    return m


def pdf(title):
    """A tiny valid one-page PDF."""
    stream = f"BT /F1 18 Tf 72 720 Td ({title}) Tj ET".encode()
    objs = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R "
        b"/Resources << /Font << /F1 5 0 R >> >> >>",
        b"<< /Length " + str(len(stream)).encode() + b" >>\nstream\n" + stream + b"\nendstream",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ]
    out, offsets = b"%PDF-1.4\n", []
    for i, o in enumerate(objs, 1):
        offsets.append(len(out))
        out += f"{i} 0 obj\n".encode() + o + b"\nendobj\n"
    xref = len(out)
    out += f"xref\n0 {len(objs) + 1}\n0000000000 65535 f \n".encode()
    out += b"".join(f"{o:010} 00000 n \n".encode() for o in offsets)
    out += f"trailer\n<< /Size {len(objs) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
    return out


def demo():
    acme = "Acme <hello@acme.example>"
    yield message(
        "Acme CI <ci@acme.example>", "dev-team@acme.example",
        "Build #1287 failed on main",
        "Build #1287 failed on main.\n\n✗ test: checkout/total.spec.ts\n\nhttps://ci.acme.example/builds/1287",
        shell("Acme CI", "#b91c1c",
              "<h2 style='margin:0 0 8px'>Build #1287 failed</h2><p style='margin:0 0 16px;color:#5b6070'>main · a1b2c3d · 4m 12s</p>"
              "<pre style='background:#1f2330;color:#f8d7da;padding:14px;border-radius:8px;font-size:13px;white-space:pre-wrap'>✗ checkout/total.spec.ts\n  expected 42.00, got 41.99</pre>"
              f"<p><a href='https://ci.acme.example/builds/1287' style='{BUTTON.format(bg='#b91c1c')}'>Open build</a></p>"),
        project="ci",
    )
    m = message(
        "Acme Billing <billing@acme.example>", "Maria Silva <maria@example.com>",
        "Invoice INV-2041 for December",
        "Hi Maria,\n\nYour invoice INV-2041 for €49.00 is attached.\n\nAcme Billing",
        shell("Acme Billing", "#0f766e",
              "<p>Hi Maria,</p><p>Your invoice for December is attached.</p>"
              "<table width='100%' style='border-collapse:collapse;margin:18px 0;font-size:14px'>"
              "<tr><td style='padding:8px 0;border-bottom:1px solid #eee'>Team plan · 5 seats</td><td align='right' style='border-bottom:1px solid #eee'>€45.00</td></tr>"
              "<tr><td style='padding:8px 0;border-bottom:1px solid #eee'>Extra storage</td><td align='right' style='border-bottom:1px solid #eee'>€4.00</td></tr>"
              "<tr><td style='padding:10px 0;font-weight:700'>Total</td><td align='right' style='font-weight:700'>€49.00</td></tr></table>"
              f"<p><a href='https://acme.example/billing/INV-2041' style='{BUTTON.format(bg='#0f766e')}'>View invoice</a></p>"),
        project="billing",
    )
    m.add_attachment(pdf("Invoice INV-2041"), maintype="application", subtype="pdf", filename="INV-2041.pdf")
    yield m
    yield message(
        "Orbit Notes <digest@orbitnotes.example>", "Tom Becker <tom@example.com>",
        "Your weekly digest: 3 notes shared with you",
        "3 notes were shared with you this week:\n\n- Q1 roadmap\n- Launch checklist\n- Interview notes\n\nhttps://orbitnotes.example/shared",
        shell("Orbit Notes", "#4338ca",
              "<h2 style='margin:0 0 12px'>3 notes shared with you</h2>"
              + "".join(f"<p style='margin:0 0 10px;padding:12px 14px;border:1px solid #e6e7ee;border-radius:10px'><strong>{t}</strong><br><span style='color:#8a8fa0;font-size:13px'>{w}</span></p>"
                        for t, w in [("Q1 roadmap", "Shared by Ana · 2 days ago"), ("Launch checklist", "Shared by Leo · 4 days ago"), ("Interview notes", "Shared by Kim · 6 days ago")])
              + f"<p><a href='https://orbitnotes.example/shared' style='{BUTTON.format(bg='#4338ca')}'>Open Orbit Notes</a></p>",
              footer="You get this digest every Monday."),
        unsubscribe=True,
    )
    yield message(
        "Fernway Travel <trips@fernway.example>", "Maria Silva <maria@example.com>",
        "Your trip to Lisbon is confirmed ✈️",
        "Booking FW-88213 is confirmed.\n\nOut: Fri 6 Feb, 08:40\nBack: Mon 9 Feb, 19:15\n\nhttps://fernway.example/trips/FW-88213",
        shell("Fernway Travel", "#c2410c",
              "<h2 style='margin:0 0 4px'>Lisbon, here you come</h2><p style='margin:0 0 18px;color:#5b6070'>Booking FW-88213</p>"
              "<table width='100%' style='font-size:14px;border-collapse:collapse'>"
              "<tr><td style='padding:10px 0;color:#8a8fa0'>Outbound</td><td>Fri 6 Feb · 08:40 → 11:05</td></tr>"
              "<tr><td style='padding:10px 0;color:#8a8fa0'>Return</td><td>Mon 9 Feb · 19:15 → 23:30</td></tr>"
              "<tr><td style='padding:10px 0;color:#8a8fa0'>Hotel</td><td>Casa do Rio · 3 nights</td></tr></table>"
              f"<p style='margin-top:20px'><a href='https://fernway.example/trips/FW-88213' style='{BUTTON.format(bg='#c2410c')}'>Manage booking</a></p>"),
    )
    yield message(
        acme, "Bob Novak <bob@example.com>", "Reset your password",
        "Someone asked to reset your Acme password. Use this link within 30 minutes:\n\nhttps://acme.example/reset?token=7f3a9c\n\nIf it wasn't you, ignore this email.",
        shell("Acme", "#6d28d9",
              "<p>Someone asked to reset your Acme password.</p>"
              f"<p><a href='https://acme.example/reset?token=7f3a9c' style='{BUTTON.format(bg='#6d28d9')}'>Choose a new password</a></p>"
              "<p style='color:#8a8fa0;font-size:13px'>The link expires in 30 minutes. If it wasn't you, ignore this email.</p>"),
        project="web",
    )
    yield message(
        acme, "Jane Doe <jane@example.com>", "Your verification code: 482913",
        "Your Acme verification code is 482913. It expires in 10 minutes.",
        shell("Acme", "#6d28d9",
              "<p>Enter this code to finish signing in:</p>"
              "<p style='font-size:34px;font-weight:700;letter-spacing:.3em;margin:18px 0;color:#6d28d9'>482913</p>"
              "<p style='color:#8a8fa0;font-size:13px'>It expires in 10 minutes.</p>"),
        project="web",
    )
    yield message(
        acme, "Jane Doe <jane@example.com>", "Welcome to Acme, Jane 👋",
        "Hi Jane,\n\nThanks for signing up! Confirm your email to get started:\n\nhttps://acme.example/confirm?t=c0ffee\n\nThe Acme team",
        shell("Acme", "#6d28d9",
              "<h1 style='margin:0 0 12px;font-size:26px;letter-spacing:-.02em'>Welcome aboard, Jane!</h1>"
              "<p>Thanks for signing up. Confirm your email address and you're ready to go: your workspace, "
              "three starter templates and a 14-day trial of the Team plan are waiting.</p>"
              f"<p style='margin:24px 0'><a href='https://acme.example/confirm?t=c0ffee' style='{BUTTON.format(bg='#6d28d9')}'>Confirm email</a></p>"
              "<p style='margin:0'>Questions? Just reply, a human reads every message.</p>"
              "<p style='margin:18px 0 0'>— Sam, from Acme</p>"),
        project="web",
    )


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=1025)
    a = ap.parse_args()
    n = 0
    with smtplib.SMTP(a.host, a.port) as s:
        for m in demo():
            s.send_message(m)
            n += 1
            time.sleep(0.05)  # distinct arrival times
    print(f"sent {n} demo messages to {a.host}:{a.port}")


if __name__ == "__main__":
    main()
