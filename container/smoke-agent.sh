#!/bin/sh
# `pob agent` end to end with Podman, or with Docker (`ENGINE=docker`): it starts a host, mints a token for
# one build, builds the images and runs a check in the container instead
# of the harness (`--exec`), once with Linux's route to the host and once
# with the relay of WSL's mirrored mode, which works on Linux too (Podman's;
# with Docker, once more with proxies in the client's config), then with the
# container's defaults changed in the settings. From inside, the MCP endpoint answers through
# the proxy's route with the token and refuses another; the host's files
# and control socket aren't there. After the run the token is revoked, and
# with `--clean` the build it made is in the trash.
#
#   container/smoke-agent.sh target/release/pob
#   ENGINE=docker container/smoke-agent.sh target/release/pob
set -eu

engine=${ENGINE:-podman}

pob=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
root=$(cd "$(dirname "$0")/.." && pwd)
data=$(mktemp -d)
# The host's files in a directory of their own (not XDG_DATA_HOME, which
# rootless Podman keeps its images under)
export POB_SETTINGS="$data/settings.json" POB_BUILDS="$data/builds" \
    POB_SOCKET="$data/run/control.sock" POB_TOKENS="$data/tokens.json"
mkdir -p "$data/builds/RF"
cp "$root/corpus/generated/gen-0003.xml" "$data/builds/RF/build.xml"
cleanup() {
    pkill -f "$pob host --headless" 2>/dev/null || true
    rm -rf "$data" 2>/dev/null || true
}
trap cleanup EXIT

check='
fail=0
ok() { echo "ok    $1"; }
no() { echo "FAIL  $1"; fail=1; }
init='"'"'{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"smoke","version":"1"}}}'"'"'
post() {
    curl -sS --max-time 20 -X POST "http://pob-proxy:8731/mcp" \
        -H "Content-Type: application/json" -H "Accept: application/json, text/event-stream" "$@"
}
headers=$(mktemp)
if post -D "$headers" -H "Authorization: Bearer $POB_TOKEN" -d "$init" | grep -q serverInfo; then
    ok "MCP initialize through the route, with the token"
else no "MCP initialize through the route, with the token"; fi
sid=$(grep -i "^mcp-session-id:" "$headers" | cut -d" " -f2 | tr -d "\r")
post -H "Authorization: Bearer $POB_TOKEN" -H "Mcp-Session-Id: $sid" \
    -d "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}" >/dev/null
if post -H "Authorization: Bearer $POB_TOKEN" -H "Mcp-Session-Id: $sid" \
    -d "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"summary\",\"arguments\":{}}}" \
    | grep -q "Life"; then ok "a tool call on the granted build"; else no "a tool call on the granted build"; fi
if post -H "Authorization: Bearer $POB_TOKEN" -H "Mcp-Session-Id: $sid" \
    -d "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"copy\",\"arguments\":{\"name\":\"try\"}}}" \
    | grep -q "agent/try"; then ok "a copy in the agent directory"; else no "a copy in the agent directory"; fi
code=$(post -o /dev/null -w "%{http_code}" -H "Authorization: Bearer pob_wrong" -d "$init" || true)
[ "$code" = 401 ] && ok "another token is refused" || no "another token is refused ($code)"
if find / \( -path /proc -o -path /sys \) -prune -o \( -name control.sock -o -name build.xml -o -name tokens.json \) -print 2>/dev/null | grep -q .
then no "no host files or control socket"; else ok "no host files or control socket"; fi
! curl -sS -o /dev/null --max-time 15 https://example.com/ && ok "no HTTPS to another host" \
    || no "no HTTPS to another host"
[ "$HTTPS_PROXY $https_proxy" = "http://pob-proxy:3128 http://pob-proxy:3128" ] && ! env | grep -q "user:secret" \
    && ok "no proxies of the user" || no "no proxies of the user"
npm=$(curl -sS -o /dev/null -w "%{http_code}" --max-time 20 https://registry.npmjs.org/ 2>/dev/null || true)
memory=$(cat /sys/fs/cgroup/memory.max /sys/fs/cgroup/memory/memory.limit_in_bytes 2>/dev/null | head -1)
if [ "$1" = settings ]; then
    [ "$npm" != 000 ] && ok "a host the settings allow" || no "a host the settings allow"
    [ "$memory" = 3221225472 ] && ok "the memory limit of the settings" || no "the memory limit of the settings ($memory)"
else
    [ "$npm" = 000 ] && ok "no npm" || no "no npm ($npm)"
    [ "$memory" = 4294967296 ] && ok "the default memory limit" || no "the default memory limit ($memory)"
fi
exit $fail
'
"$pob" agent claude --engine "$engine" --build RF --exec -- sh -c "$check" sh defaults
if [ "$engine" = docker ]; then
    echo "with proxies in the client's config:"
    mkdir -p "$data/docker"
    p='"http://user:secret@proxy.invalid:3128"'
    echo "{\"proxies\":{\"default\":{\"httpProxy\":$p,\"httpsProxy\":$p,\"ftpProxy\":$p,\"allProxy\":$p,\"noProxy\":\"user:secret\"}}}" \
        >"$data/docker/config.json"
    export DOCKER_CONFIG="$data/docker"
else
    echo "with the relay:"
    export POB_AGENT_ROUTE=relay
fi
"$pob" settings agent.allow registry.npmjs.org
"$pob" settings agent.memory 3g
"$pob" agent claude --engine "$engine" --build RF --agent second --clean --exec -- sh -c "$check" sh settings
[ -z "$($engine volume ls -q --filter name=pob-relay)$($engine ps -aq --filter name=pob-)$($engine network ls -q --filter name=pob-agent-)" ] \
    && echo "ok    the run's containers and network are gone" \
    || { echo "FAIL  the run's containers and network are gone"; exit 1; }
[ -f "$data/builds/trash/second/try/build.xml" ] && [ ! -e "$data/builds/agents/second" ] \
    && [ "$(ls "$data/builds/agents" | wc -l)" = 1 ] && [ -f "$data/builds/RF/build.xml" ] \
    && echo "ok    --clean moved the second run's directory to the trash" \
    || { echo "FAIL  --clean moved the second run's directory to the trash"; exit 1; }

left=$("$pob" agents tokens --json)
echo "$left"
case "$left" in
*'"tokens":[]'*) echo "ok    the run's token is revoked" ;;
*) echo "FAIL  the run's token is revoked"; exit 1 ;;
esac
