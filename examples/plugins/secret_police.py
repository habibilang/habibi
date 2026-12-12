#!/usr/bin/env python3
"""A lint plugin: reports diagnostics, never rewrites the module.

* a string literal containing "password" is a HaramError (stops the build)
* a string literal in SHOUTING CAPS is a MakruhWarning

    habibi check examples/hello.habibi --plugin examples/plugins/secret_police.py
"""
import json
import sys


def strings(node):
    """Yield (span, text) for every string literal expression."""
    if isinstance(node, dict):
        if "Str" in node.get("kind", {}) and "span" in node:
            yield node["span"], node["kind"]["Str"]
        for value in node.values():
            yield from strings(value)
    elif isinstance(node, list):
        for item in node:
            yield from strings(item)


request = json.load(sys.stdin)
diagnostics = []
for span, text in strings(request["module"]):
    if "password" in text.lower():
        diagnostics.append({"level": "Haram", "span": span,
                            "message": "A password in plain text? Even the angels are looking away"})
    elif len(text) > 3 and text.isupper():
        diagnostics.append({"level": "Makruh", "span": span, "label": "LOUD HABIBI",
                            "message": "Why are we shouting? The neighbours are asleep"})
json.dump({"diagnostics": diagnostics}, sys.stdout)
