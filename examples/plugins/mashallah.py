#!/usr/bin/env python3
"""A rewriting plugin: adds " Mashallah!" to every string literal printed by YallaSay.

Protocol (docs/PLUGINS.md): read one JSON request on stdin, write one JSON
response on stdout. Leave "module" out of the response to change nothing.

    habibi run examples/hello.habibi --plugin examples/plugins/mashallah.py
"""
import json
import sys


def rewrite(node):
    """Walk any JSON value; edit Call{Builtin YallaSay} arguments in place."""
    if isinstance(node, dict):
        call = node.get("Call")
        if call and call["callee"] == {"Builtin": "YallaSay"}:
            for arg in call["args"]:
                if "Str" in arg["kind"]:
                    arg["kind"]["Str"] += " Mashallah!"
        for value in node.values():
            rewrite(value)
    elif isinstance(node, list):
        for item in node:
            rewrite(item)


request = json.load(sys.stdin)
assert request["protocol"] == 1, "this plugin speaks protocol 1"
module = request["module"]
rewrite(module)
json.dump({"module": module, "diagnostics": []}, sys.stdout)
