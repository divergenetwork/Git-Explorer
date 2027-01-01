"""What `scripts/image-check.sh` calls the image with: see there."""

import json
import sys
import time
import urllib.error
import urllib.request

session = {}


def post(path, body):
    request = urllib.request.Request("http://127.0.0.1:8080" + path, json.dumps(body).encode(), {"content-type": "application/json", "accept": "application/json, text/event-stream", **session})
    try:
        with urllib.request.urlopen(request) as answer:
            return answer.status, answer.headers, answer.read().decode()
    except urllib.error.HTTPError as error:
        return error.code, error.headers, error.read().decode()


def rpc(method, params, id=1):
    body = {"jsonrpc": "2.0", "method": method, "params": params}
    if id is not None:
        body["id"] = id
    _, headers, text = post("/mcp", body)
    if headers.get("mcp-session-id"):
        session["mcp-session-id"] = headers["mcp-session-id"]
    if id is not None:
        said = [json.loads(line[5:]) for line in text.splitlines() if line.startswith("data:") and line[5:].strip()] or [json.loads(text)]
        return said[-1]["result"]


def call(name, failed=False, **arguments):
    began = time.monotonic()
    result = rpc("tools/call", {"name": name, "arguments": arguments})
    assert failed is None or bool(result.get("isError")) == failed, (name, arguments, result)
    said = result["content"][0]["text"]
    print("%s %s: %.0f ms, %d characters" % (name, arguments.get("arguments") or arguments.get("url") or "", (time.monotonic() - began) * 1000, len(said)))
    return said


def git(*arguments, **how):
    return call("git", arguments=list(arguments), **how)


for attempt in range(100):
    try:
        post("/", {})
        break
    except urllib.error.URLError:
        time.sleep(0.1)
registration = {"arguments": {}, "template": "77aa", "image": {"digest": "sha256:" + "0" * 64, "references": []}, "kind": "tool", "owner": {"agent": {"template": "9f2c", "index": 1}}}
assert post("/register", registration)[0] == 204
rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "check", "version": "1"}})
rpc("notifications/initialized", {}, None)
tools = rpc("tools/list", {})["tools"]
assert [tool["name"] for tool in tools] == ["clone_repository", "pull_repository", "git", "shell"]

if sys.argv[1] == "first":
    assert "clone_repository" in git("log", failed=True)
    print(call("clone_repository", url="https://github.com/git/git-absent-of-course", failed=True))
    print(call("clone_repository", url="https://github.com/jqlang/jq"))
    assert "jq-1.7" in git("tag")
    git("switch", "--detach", "jq-1.7")
    print(git("status"))
    print(call("pull_repository"))
    assert "#include" in git("show", "HEAD:src/main.c")
    # One with a long history.
    print(call("clone_repository", url="https://github.com/redis/redis"))
    git("blame", "README.md")
    git("log", "-p")
    git("grep", "-n", "malloc", "HEAD")
    git("switch", "--detach", "7.0.0")
    print(call("shell", command="grep -rhoE '^#include <[a-z/_]+\\.h>' src | sort | uniq -c | sort -rn | head -5", timeout_seconds=60))
    print(call("shell", command="find . -name '*.c' | xargs wc -l | sort -n | tail -3; tree -L 1", timeout_seconds=60))
    assert "DONE" not in call("shell", command="echo x > new && echo DONE", timeout_seconds=5)
    # What takes all there is, is ended, and the tool is not.
    print(call("shell", command="one=x; while true; do one=$one$one; done", timeout_seconds=60, failed=None)[-300:])
    print(call("shell", command="f() { f | f & }; f; sleep 100", timeout_seconds=5, failed=None)[-300:])
    print(call("shell", command="for n in $(seq 200); do tail -f /dev/zero > /dev/null & done; wait", timeout_seconds=10, failed=None)[-300:])
    assert call("shell", command="touch README.md && echo DONE; echo still here", timeout_seconds=5).endswith("still here")
    assert "not run here" in git("commit", "-m", "x", failed=True)
else:
    print(git("status"))
    assert "HEAD detached at 7.0.0" in git("status")
    print(call("pull_repository"))
print("EVERY TOOL ANSWERED")
