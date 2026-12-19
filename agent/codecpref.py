"""Hardware-decoded codec first. selkies offers its video codecs in its own
order (AV1, HEVC, H.264) and a browser answers with the first one it decodes at
all, software included; selkies then keeps that codec. A browser decoding AV1
in software (no AV1 hardware) stalls at high rates. This page shim reorders the
browser's answer (setCodecPreferences) so codecs the browser reports as
hardware-decoded (mediaCapabilities `powerEfficient`) come first, each group in
the offer's order; selkies moves the display to the answer's first codec. A
browser with no hardware codec, or one whose first offered codec is already
hardware-decoded, answers untouched.

The sidebar's encoder menu gains Auto (CODEC_AUTO_JS), the default: stored picks
are dropped before selkies reads them and the answer is reordered as above. Any
other pick is manual: it is remembered, and answers are left alone so it holds
across reconnects. Going back to Auto first moves the server to the menu's top
codec (selkies keeps the last encoder otherwise; WebSockets has no answer to
reorder), then reloads into a fresh negotiation."""
from pathlib import Path


def _shim(name: str) -> str:
    return Path(__file__).with_name(f"shim_{name}.js").read_text(encoding="utf-8")


CODECPREF_JS = _shim("codecpref")


# ponytail: selkies' menu is a native <select id="encoderSelect">, so an option added
# from outside is enough; a renamed id just loses Auto (panel and stream keep working).
CODEC_AUTO_JS = _shim("codec_auto")


def inject_codecpref(html: str) -> str:
    """Before </head>, so the shim wraps createAnswer before selkies answers
    and drops stored picks before selkies' deferred modules read them."""
    if "</head>" not in html:
        return html
    return html.replace("</head>", CODECPREF_JS + CODEC_AUTO_JS + "</head>", 1)
