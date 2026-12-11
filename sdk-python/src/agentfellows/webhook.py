"""Checking a webhook call. fella-server signs each call it posts to an
application's tool, and each batch of events it delivers, with the
project's webhook secret, in the header
`Fella-Signature: t=<unix seconds>,v1=<hex>`. The hex is HMAC-SHA256, keyed
by the secret, of the seconds, a full stop and the body. Check it before
acting on the call: anyone can post to a URL.
"""

from __future__ import annotations

import hashlib
import hmac
import time
from typing import Final

#: The header a webhook call's signature is in.
SIGNATURE_HEADER: Final = "Fella-Signature"
#: How old a signed call may be, in seconds.
SIGNATURE_TOLERANCE_SECONDS: Final = 300


def _mac(secret: str, seconds: int, body: str | bytes) -> str:
    """The signature's hex: over the seconds, a full stop and the body."""
    raw = body.encode() if isinstance(body, str) else body
    return hmac.new(secret.encode(), f"{seconds}.".encode() + raw, hashlib.sha256).hexdigest()


def verify_webhook(
    secret: str, header: str | None, body: str | bytes, now: int | None = None
) -> bool:
    """Whether `header` is the secret's signature over `body`, made within
    five minutes of `now` (unix seconds; the clock's by default). Pass the
    body exactly as it arrived, before parsing it: the signature is over
    its bytes.
    """
    seconds: int | None = None
    given: str | None = None
    for part in (header or "").split(","):
        name, _, value = part.strip().partition("=")
        if name == "t" and value.isascii() and value.isdigit():
            seconds = int(value)
        elif name == "v1":
            given = value
    if seconds is None or given is None:
        return False
    if abs((int(time.time()) if now is None else now) - seconds) > SIGNATURE_TOLERANCE_SECONDS:
        return False
    # compare_digest takes the same time whatever differs, so the answer's
    # timing tells nothing about the right signature.
    return hmac.compare_digest(_mac(secret, seconds, body).encode(), given.lower().encode())


def sign_webhook(secret: str, body: str | bytes, now: int | None = None) -> str:
    """Signs a body as fella-server does: for tests of an application's webhook."""
    seconds = int(time.time()) if now is None else now
    return f"t={seconds},v1={_mac(secret, seconds, body)}"
