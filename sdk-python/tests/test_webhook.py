"""Webhook signatures, as the TypeScript SDK's tests check them."""

from __future__ import annotations

import hashlib
import hmac

from agentfellows import SIGNATURE_HEADER, sign_webhook, verify_webhook

BODY = '{"tool":"posts.draft"}'


def test_a_signature_is_made_as_the_server_makes_it() -> None:
    expected = hmac.new(b"whs_secret", f"1000.{BODY}".encode(), hashlib.sha256).hexdigest()
    assert sign_webhook("whs_secret", BODY, 1000) == f"t=1000,v1={expected}"
    assert SIGNATURE_HEADER == "Fella-Signature"


def test_a_signature_is_checked_with_its_time() -> None:
    header = sign_webhook("whs_secret", BODY, 1000)
    assert verify_webhook("whs_secret", header, BODY, 1100)
    assert verify_webhook("whs_secret", header, BODY.encode(), 1100), "the body as bytes"
    assert verify_webhook(
        "whs_secret", header.upper().replace("T=", "t=").replace("V1", "v1"), BODY, 1100
    )
    assert not verify_webhook("whs_other", header, BODY, 1100), "another secret"
    assert not verify_webhook("whs_secret", header, "{}", 1100), "another body"
    assert not verify_webhook("whs_secret", header, BODY, 1301), "too old"
    assert not verify_webhook("whs_secret", header, BODY, 699), "from too far ahead"
    assert not verify_webhook("whs_secret", "t=1000", BODY, 1000), "no signature"
    assert not verify_webhook("whs_secret", None, BODY, 1000), "no header"
    assert not verify_webhook("whs_secret", "t=1000,v1=zz", BODY, 1000), "not hex"
    assert not verify_webhook("whs_secret", "t=١٠٠٠,v1=00", BODY, 1000), "digits of another script"


def test_the_clocks_time_is_used_unless_given() -> None:
    assert verify_webhook("whs_secret", sign_webhook("whs_secret", BODY), BODY)
