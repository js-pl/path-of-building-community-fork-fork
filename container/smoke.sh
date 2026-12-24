#!/bin/sh
# Builds the default agent container's images with Podman, or with Docker
# (`ENGINE=docker`), and checks its defaults from inside (docs/agent.md,
# "Testing", the default container): non-root, no capabilities, a read-only root filesystem, the harnesses
# installed, HTTPS only to the allowlist, no route out but the proxy, none
# to the host's own services. The arguments are those of
# crates/cli/src/container.rs.
#
#   container/smoke.sh                  # from a checkout, with Podman installed
#   ENGINE=docker container/smoke.sh    # with Docker
set -eu

engine=${ENGINE:-podman}
case $engine in
podman)
    build='' run='' network=--disable-dns outside=podman
    gateway='{{range .Subnets}}{{.Gateway}} {{end}}' ;;
docker)
    build='--build-arg NODE_UID=65533'
    run='--security-opt seccomp=builtin --pull never'
    network='--ipv6=false -o com.docker.network.bridge.gateway_mode_ipv4=isolated'
    outside=bridge
    gateway='{{range .IPAM.Config}}{{.Gateway}} {{end}}' ;;
*) echo "ENGINE is podman or docker, not $engine" >&2; exit 2 ;;
esac

root=$(cd "$(dirname "$0")/.." && pwd)
tag=smoke-$$
net=pob-smoke-$$
ctx=$(mktemp -d)
cleanup() {
    [ -z "${service:-}" ] || kill "$service" 2>/dev/null || true
    $engine rm -f "pob-proxy-$tag" >/dev/null 2>&1 || true
    $engine network rm -f "$net" >/dev/null 2>&1 || true
    $engine volume rm -f "pob-smoke-home-$$" "pob-smoke-work-$$" >/dev/null 2>&1 || true
    rm -rf "$ctx"
}
trap cleanup EXIT

# The build context, as `pob agent` writes it
cp "$root/container/Containerfile" "$ctx/"
cp -r "$root/container/allow" "$ctx/allow"
mkdir -p "$ctx/proxy"
cp "$root/crates/proxy/Cargo.toml" "$ctx/proxy/"
cp -r "$root/crates/proxy/src" "$ctx/proxy/src"
# shellcheck disable=SC2086 # $build, $run and $network are lists of words
$engine build -q $build -f "$ctx/Containerfile" --target proxy -t "pob-proxy:$tag" "$ctx"
$engine build -q $build -f "$ctx/Containerfile" --target agent -t "pob-agent:$tag" "$ctx"

# No DNS on the internal network: its resolver has no upstream, and the
# agent needs none (the proxy resolves); the proxy is named with --add-host.
# Docker's has a resolver that passes nothing on, and without `isolated` the
# host would have an address on it.
$engine network create --internal $network "$net" >/dev/null
$engine run -d $run --name "pob-proxy-$tag" --network "$net" \
    --read-only --cap-drop all --security-opt no-new-privileges \
    --memory 256m --pids-limit 128 \
    "pob-proxy:$tag" --listen 0.0.0.0:3128 --allow /etc/pob-proxy/claude.txt >/dev/null
$engine network connect "$outside" "pob-proxy-$tag"
ip=$($engine inspect -f "{{(index .NetworkSettings.Networks \"$net\").IPAddress}}" "pob-proxy-$tag")

# A service of the host's on all its addresses, which the agent must not
# reach on any of them or on the network's first
port=$((20000 + $$ % 20000))
python3 -m http.server "$port" --bind 0.0.0.0 --directory "$ctx/allow" >/dev/null 2>&1 &
service=$!
addresses="${ip%.*}.1 $($engine network inspect -f "$gateway" "$outside") $(hostname -I | tr ' ' '\n' | grep -v : | tr '\n' ' ')"
sleep 1

fail=0
curl -sSf -o /dev/null --noproxy '*' "http://127.0.0.1:$port/" \
    && echo "ok    the host's service answers the host" \
    || { echo "FAIL  the host's service answers the host"; fail=1; }
check() {
    # check <what> <shell test>: runs the test in the agent container
    if $engine run --rm $run --network "$net" --add-host "pob-proxy:$ip" \
        --read-only --tmpfs /tmp:rw,nosuid,nodev,size=512m \
        -v "pob-smoke-home-$$:/home/node" -v "pob-smoke-work-$$:/work" \
        --cap-drop all --security-opt no-new-privileges \
        --memory 4g --cpus 2 --pids-limit 512 \
        "pob-agent:$tag" sh -c "$2" >/dev/null 2>&1; then
        echo "ok    $1"
    else
        echo "FAIL  $1"
        fail=1
    fi
}
check "not root" '[ "$(id -u)" != 0 ]'
check "no capabilities" 'grep -q "^CapEff:[[:space:]]*0000000000000000$" /proc/self/status'
check "the root filesystem is read-only" '! touch /usr/x && touch /tmp/x /work/x /home/node/x'
check "Claude Code is installed" 'claude --version'
check "Codex is installed" 'codex --version'
check "HTTPS to an allowed host" \
    'code=$(curl -sS -o /dev/null -w "%{http_code}" --max-time 20 https://api.anthropic.com/) && [ "$code" != 000 ]'
check "no HTTPS to another host" '! curl -sS -o /dev/null --max-time 20 https://example.com/'
check "HTTPS to PyPI" \
    'code=$(curl -sS -o /dev/null -w "%{http_code}" --max-time 20 https://pypi.org/simple/) && [ "$code" != 000 ]'
check "no npm without --allow" '! curl -sS -o /dev/null --max-time 20 https://registry.npmjs.org/'
check "no plain HTTP" '! curl -fsS -o /dev/null --max-time 20 http://api.anthropic.com/'
check "no route out without the proxy" \
    '! curl -sS -o /dev/null --noproxy "*" --max-time 10 https://1.1.1.1/'
check "no names from outside" '! getent hosts example.com'
check "none of the host's services ($addresses)" \
    "for a in $addresses; do ! curl -sS -o /dev/null --noproxy '*' --max-time 3 http://\$a:$port/ || exit 1; done"
$engine logs "pob-proxy-$tag" 2>&1 | sed 's/^/proxy: /'
exit $fail
