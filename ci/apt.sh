#!/usr/bin/env bash
# apt.sh [OPTION | PACKAGE]... - installs packages of Ubuntu on one of GitHub's machines. The options are those of "apt-get install".
#   Now and then, a server is so slow that apt-get would wait for it for half an hour, although it has time limits of its own. So here
#   each try gets a few minutes, and the next one takes another server.
set -u
[ $# -gt 0 ] || exit 0
[ -n "${GITHUB_ACTIONS:-}" ] || { echo "apt.sh: only GitHub's machines get anything installed. This needs: $*" >&2; exit 1; }
# Only root can stop what runs as root.
try() {
	local limit=$1; shift
	sudo NEEDRESTART_SUSPEND=1 timeout -k 10 "$limit" apt-get -qq -o Acquire::Retries=3 -o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30 "$@" >/dev/null
}
for wait in 5 30 60 0; do
	try 100 update && try 300 install -y "$@" && exit
	echo "apt.sh: this has failed, or it took too long: $*" >&2
	# The servers are in this list, and the first one is what apt-get prefers.
	[ ! -f /etc/apt/apt-mirrors.txt ] || sudo sed -i '1{$!d}' /etc/apt/apt-mirrors.txt
	# apt-get refuses to install anything as long as something is only half installed. If it was stopped, the dpkg that it had started can
	# go on for a while, and doesn't let another one in.
	for _ in {1..12}; do sudo timeout 300 dpkg --configure -a >/dev/null && break; sleep 10; done
	sleep "$wait"
done
exit 1
