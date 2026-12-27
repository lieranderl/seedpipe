#!/bin/sh
# Install or update seedpipe under Entware (Keenetic, Netcraze and other
# routers with /opt), as root:
#
#   opkg update && opkg install curl ca-bundle
#   curl -fsSL https://raw.githubusercontent.com/lieranderl/seedpipe/main/packaging/entware/install.sh | sh
#
# Add `-s -- X.Y.Z` after `sh` for a certain version. It takes the release's
# static Linux binary and checks it against the release's SHA256SUMS. All it
# writes is under /opt, except the log, in RAM. SEEDPIPE_RELEASES replaces the
# releases' address in tests.
set -u

releases="${SEEDPIPE_RELEASES:-https://github.com/lieranderl/seedpipe/releases}"
guide="https://github.com/lieranderl/seedpipe/blob/main/packaging/entware/README.md"
binary=/opt/bin/seedpipe
service=/opt/etc/init.d/S99seedpipe
config=/opt/etc/seedpipe/config.json
state=/opt/var/lib/seedpipe
# In RAM: /opt may be the router's flash.
log=/tmp/seedpipe/seedpipe.log
# Where the log was up to 1.6.1.
old_log=/opt/var/log/seedpipe.log
# Tells our service script from one written by hand.
mark="# Written by seedpipe's Entware installer"

fail() {
	echo "seedpipe: $1" >&2
	exit 1
}

# Download $1 to the file $2.
fetch() {
	if command -v curl >/dev/null; then
		curl -fsSL --connect-timeout 30 --speed-limit 1 --speed-time 60 -o "$2" "$1"
	else
		wget -q -T 60 -O "$2" "$1"
	fi
}

# The first value of the string setting $1 in the config file.
setting() {
	sed -n "s/.*\"$1\"[[:space:]]*:[[:space:]]*\"\([^\"]*\)\".*/\1/p" "$config" | head -n 1
}

# Whether version $1 is newer than $2.
newer() {
	opkg compare-versions "$(echo "$1" | sed 's/-rc\./~rc/')" '>>' "$(echo "$2" | sed 's/-rc\./~rc/')"
}

installed_version() {
	"$binary" --version 2>/dev/null | sed -n 's/^seedpipe \([^ ]*\).*/\1/p'
}

write_service() {
	cat >"$1" <<-EOF
		#!/opt/bin/sh
		$mark, which replaces it at an update.
		# Settings are in $config.

		ENABLED=$2
		PROCS=seedpipe
		ARGS="--log-file $log serve --config $config"
		PREARGS=""
		DESC=seedpipe
		PRECMD=prepare_logs
		PATH=/opt/bin:/opt/sbin:/usr/sbin:/usr/bin:/sbin:/bin
		# The logs are in RAM, so they stay small: at 512 KiB the log starts
		# over, and one older one is kept. Up to 1.6.1 seedpipe does not do
		# that itself, only this script at a start.
		export SEEDPIPE_LOG_MAX=512KiB SEEDPIPE_EVENTS_DIR=${log%/*}
		prepare_logs() {
		    # Any user can write to /tmp: use no directory that is not root's.
		    if [ -L ${log%/*} ] || [ "\$(ls -ldn ${log%/*} | awk '{ print \$3 }')" != 0 ]; then
		        rm -rf ${log%/*}
		        mkdir ${log%/*} || exit 1
		    fi
		    chmod 700 ${log%/*}
		    [ ! -f $log ] || [ "\$(wc -c <$log)" -lt 524288 ] || mv $log $log.old
		}

		# SIGHUP, which rc.func sends for this, stops seedpipe.
		[ "\${1:-}" != reconfigure ] || set -- restart "\${2:-}"

		. /opt/etc/init.d/rc.func
	EOF
}

write_config() {
	token="$(head -c 16 /dev/urandom | hexdump -ve '1/1 "%02x"')"
	[ "${#token}" = 32 ] || fail "cannot make a token"
	mkdir -p "${config%/*}" || fail "cannot write to ${config%/*}"
	if ! mkdir -p "$state" || ! chmod 700 "$state"; then
		fail "cannot create $state"
	fi
	if ! (
		umask 077
		cat >"$config.new" <<-EOF
			{
			  "listen": "0.0.0.0:7373",
			  "lan_control": true,
			  "web_ui": true,
			  "token": "$token",
			  "state_dir": "$state",
			  "profile": "tv",
			  "no_upnp": true,
			  "no_natpmp": true
			}
		EOF
	) || ! mv "$config.new" "$config"; then
		fail "cannot write $config"
	fi
}

main() {
	# Entware's tools first: the firmware's own may lack options used here.
	PATH=/opt/sbin:/opt/bin:/usr/sbin:/usr/bin:/sbin:/bin
	export PATH
	unset LD_LIBRARY_PATH LD_PRELOAD

	if [ ! -f /opt/etc/init.d/rc.func ] || [ ! -x /opt/bin/opkg ]; then
		fail "Entware is not installed in /opt; see $guide"
	fi
	[ "$(id -u)" = 0 ] || fail "run this as root"
	machine="$(uname -m)"
	case "$machine" in
	aarch64 | x86_64) ;;
	*) fail "there is no build for this router's CPU ($machine); it takes ARM64 or x86-64" ;;
	esac

	# A setup by hand has its token and library elsewhere: starting ours
	# instead would look as if they were lost.
	byhand="to move it, see $guide#moving-from-a-setup-by-hand"
	for file in /opt/etc/init.d/*seedpipe*; do
		[ -e "$file" ] || continue
		grep -qF "$mark" "$file" || fail "seedpipe was set up by hand here ($file); $byhand"
		[ "$file" = "$service" ] || fail "the service was renamed to $file; name it $service again. ENABLED=no in it switches it off"
	done
	if [ ! -e "$service" ]; then
		found="$(command -v seedpipe)"
		[ -z "$found" ] || fail "seedpipe was set up by hand here ($found); $byhand"
		[ -z "$(pidof seedpipe)" ] || fail "seedpipe was set up by hand here and is running; $byhand"
	fi

	# On /opt: /tmp is RAM, and the binary then moves into place at once.
	mkdir -p /opt/tmp
	dir="$(mktemp -d /opt/tmp/seedpipe.XXXXXX)" || fail "cannot write to /opt/tmp"
	trap 'rm -rf "$dir"' EXIT
	trap 'exit 1' HUP INT TERM
	cd "$dir" || exit 1

	from="$releases/latest/download"
	[ -z "${1:-}" ] || from="$releases/download/v${1#v}"
	fetch "$from/SHA256SUMS" sums ||
		fail "cannot read $from/SHA256SUMS; check the version, the router's connection and its clock. Without curl, first run 'opkg update && opkg install curl ca-bundle'"
	line="$(grep "^[0-9a-f]\{64\}  seedpipe-[0-9][^/ ]*-linux-$machine\.tar\.gz\$" sums | head -n 1)"
	[ -n "$line" ] || fail "that release has no file for linux-$machine"
	archive="${line#*  }"
	version="${archive#seedpipe-}"
	version="${version%"-linux-$machine.tar.gz"}"

	# Going back is for a version asked for by name.
	now="$(installed_version)"
	if [ -z "${1:-}" ] && [ -n "$now" ] && newer "$now" "$version"; then
		fail "version $now is installed and newer than $version; to go back, end the command with 'sh -s -- $version'"
	fi

	if [ "$now" != "$version" ]; then
		echo "Downloading seedpipe $version for $machine"
		fetch "$releases/download/v$version/$archive" "$archive" ||
			fail "cannot download $archive"
		echo "$line" | sha256sum -c >/dev/null 2>&1 ||
			fail "$archive does not match its checksum; nothing was installed"
		tar -xzf "$archive" "${archive%.tar.gz}/seedpipe" ||
			fail "cannot unpack $archive; is /opt full?"
		new="${archive%.tar.gz}/seedpipe"
		chown 0:0 "$new"
		chmod 755 "$new"
		"./$new" --version >/dev/null || fail "seedpipe $version does not run on this router; nothing was installed"
	else
		new=
	fi

	# Written aside first, so that a full drive breaks no working setup.
	enabled=yes
	mode=755
	if [ -e "$service" ]; then
		[ -x "$service" ] || mode=644
		grep -q '^ENABLED="\{0,1\}yes"\{0,1\}[[:space:]]*$' "$service" || enabled=no
	fi
	write_service service "$enabled" || fail "cannot write to /opt"
	chmod "$mode" service
	[ -e "$config" ] || write_config

	# From here to the end an interrupt would leave seedpipe stopped.
	trap '' HUP INT TERM
	on=
	[ "$mode" != 755 ] || [ "$enabled" != yes ] || on=1
	if [ -e "$service" ]; then
		sh "$service" stop >/dev/null 2>&1
		[ -z "$(pidof seedpipe)" ] || fail "the running seedpipe does not stop; run this again once it has"
	fi
	if [ -n "$new" ] && [ -e "$binary" ]; then
		mv "$binary" old || give_up "cannot write to ${binary%/*}"
	fi
	mv -f service "$service" || give_up "cannot write $service"
	[ -z "$new" ] || mv "$new" "$binary" || give_up "cannot write $binary"
	rm -f "$old_log" "$old_log.old"

	if [ -z "$on" ]; then
		echo "seedpipe $version is installed, and switched off as before."
		return
	fi
	# A proxy for the download must not get the requests to the router itself.
	unset http_proxy HTTP_PROXY all_proxy ALL_PROXY
	start
	report
}

# In a session of its own where possible: Ctrl-C here would stop it too. Not
# from $dir, which is about to go.
start() {
	(
		cd / || exit
		if command -v start-stop-daemon >/dev/null; then
			start-stop-daemon -S -b -x "$service" -- start
		else
			"$service" start
		fi
	) >/dev/null 2>&1
}

# Fail with $1 after the old version, if there was one, is back.
give_up() {
	echo "seedpipe: $1" >&2
	if [ -e "$dir/old" ]; then
		sh "$service" stop >/dev/null 2>&1
		mv -f "$dir/old" "$binary" && echo "seedpipe: version $now is back in place" >&2
	fi
	[ -z "$on" ] || start
	exit 1
}

# Whether seedpipe itself listens on port $1: another server there could answer
# in its place.
listens() {
	port_hex="$(printf ':%04X' "$1")"
	inodes="$(awk -v port="$port_hex" '$4 == "0A" && $2 ~ port "$" { print $10 }' /proc/net/tcp /proc/net/tcp6 2>/dev/null)"
	for inode in $inodes; do
		for pid in $(pidof seedpipe); do
			# shellcheck disable=SC2010 # links to sockets, not file names
			ls -l "/proc/$pid/fd" 2>/dev/null | grep -qF "socket:[$inode]" && return 0
		done
	done
	return 1
}

# Say where the console is, once the daemon answers.
report() {
	listen="$(setting listen)"
	listen="${listen:-127.0.0.1:7373}"
	port="${listen##*:}"
	host="${listen%:*}"
	everywhere=
	case "$host" in
	'' | 0.0.0.0 | '[::]')
		everywhere=1
		host=127.0.0.1
		;;
	esac
	tries=0
	until listens "$port" && fetch "http://$host:$port/healthz" /dev/null 2>/dev/null; do
		tries=$((tries + 1))
		if [ "$tries" -gt 20 ]; then
			if [ -n "$(pidof seedpipe)" ]; then
				tail -n 5 "$log" >&2
			else
				# rc.func drops what a failed start says, so ask again.
				"$binary" serve --config "$config" >"$dir/said" 2>&1 &
				sleep 3
				kill $! 2>/dev/null
				tail -n 5 "$dir/said" >&2
			fi
			give_up "version $version does not answer; what it said is above"
		fi
		sleep 1
	done
	if [ -n "$everywhere" ]; then
		# The address this SSH session came in on, or the LAN bridge's.
		host="$(echo "${SSH_CONNECTION:-}" | cut -d ' ' -f 3)"
		case "$host" in
		*.*.*.*) host="${host##*:}" ;;
		*) host="$(ip -4 addr show br0 2>/dev/null | sed -n 's/.*inet \([0-9.]*\).*/\1/p' | head -n 1)" ;;
		esac
	fi
	echo
	echo "seedpipe $version is running."
	echo "Console: http://${host:-ROUTER-IP}:$port/ui"
	token="$(setting token)"
	[ -z "$token" ] || echo "Token:   $token"
}

# Last, so that a download cut short runs nothing.
main "$@"
