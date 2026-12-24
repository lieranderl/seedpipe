#!/bin/sh
# Install or update seedpipe on an OpenWrt router, as root:
#
#   wget -O- https://raw.githubusercontent.com/lieranderl/seedpipe/main/packaging/openwrt/install.sh | sh
#
# Add `-s -- X.Y.Z` after `sh` for a certain version. It picks the release's
# package for the router's architecture and package manager, and checks it
# against the SHA-256 GitHub keeps for the file.
#
# Everything comes from GitHub's API: the wget of OpenWrt 24.10 hangs on
# https://github.com, where the usual download links are. SEEDPIPE_API
# replaces the API's address in tests.
set -u

api="${SEEDPIPE_API:-https://api.github.com/repos/lieranderl/seedpipe}"
guide="https://github.com/lieranderl/seedpipe/blob/main/packaging/openwrt/README.md"

fail() {
	echo "seedpipe: $1" >&2
	exit 1
}

# The package's own files answer this even while opkg or apk is busy.
installed() {
	[ -e /usr/lib/opkg/info/seedpipe.control ] || [ -e /lib/apk/packages/seedpipe.list ]
}

installed_version() {
	if [ "$kind" = apk ]; then
		apk list -I seedpipe 2>/dev/null | sed -n 's/^seedpipe-\([0-9][^ ]*\)-r[0-9]* .*/\1/p'
	else
		opkg list-installed seedpipe 2>/dev/null | sed -n 's/^seedpipe - \(.*\)-r[0-9]*$/\1/p'
	fi | sed 's/[~_]rc/-rc./'
}

# Whether version $1 is newer than $2.
newer() {
	if [ "$kind" = apk ]; then
		[ "$(apk version -t "$(echo "$1" | sed 's/-rc\./_rc/')" "$(echo "$2" | sed 's/-rc\./_rc/')")" = '>' ]
	else
		opkg compare-versions "$(echo "$1" | sed 's/-rc\./~rc/')" '>>' "$(echo "$2" | sed 's/-rc\./~rc/')"
	fi
}

# The field $1 of the release's file $package.
asset() {
	jsonfilter -i release.json -e "@.assets[@.name=\"$package\"].$1"
}

main() {
	[ -r /etc/openwrt_release ] || fail "this is not OpenWrt"
	[ "$(id -u)" = 0 ] || fail "run this as root"

	DISTRIB_ARCH=
	# shellcheck source=/dev/null
	. /etc/openwrt_release
	[ -n "$DISTRIB_ARCH" ] || fail "/etc/openwrt_release names no architecture"
	if command -v apk >/dev/null; then
		kind=apk
	elif command -v opkg >/dev/null; then
		kind=ipk
	else
		fail "found neither apk nor opkg"
	fi
	# The package would replace the init script and lose the token in it.
	if [ -e /etc/init.d/seedpipe ] && ! installed; then
		fail "seedpipe was set up by hand here; remove that setup first: $guide#moving-from-the-manual-setup"
	fi

	# OpenWrt 23.05 and older. Not by trying it: a failed download looks alike.
	wget --help 2>&1 | grep -q -e --header ||
		fail "this router's wget is too old; run 'opkg update && opkg install wget-ssl', then this again"

	dir="$(mktemp -d /tmp/seedpipe.XXXXXX)" || fail "cannot write to /tmp"
	trap 'rm -rf "$dir"' EXIT
	trap 'exit 1' HUP INT TERM
	cd "$dir" || exit 1

	release=latest
	[ -z "${1:-}" ] || release="tags/v${1#v}"
	wget -q -T 30 -O release.json "$api/releases/$release" ||
		fail "cannot read the release from $api/releases/$release; check the version, the router's connection and its clock. GitHub also allows an address 60 requests an hour; to install by hand, see $guide"
	version="$(jsonfilter -i release.json -e '@.tag_name')"
	version="${version#v}"
	[ -n "$version" ] || fail "GitHub's answer names no version"
	package="seedpipe-$version-openwrt-$DISTRIB_ARCH.$kind"
	url="$(asset url)"
	digest="$(asset digest)"
	[ -n "$url" ] || fail "seedpipe $version has no OpenWrt package for $DISTRIB_ARCH; see $guide"
	case "$digest" in
	sha256:?*) ;;
	*) fail "GitHub gives no checksum for $package" ;;
	esac

	# Going back is for a version asked for by name.
	now="$(installed_version)"
	if [ -z "${1:-}" ] && [ -n "$now" ] && newer "$now" "$version"; then
		fail "version $now is installed and newer than $version; to go back, end the command with 'sh -s -- $version'"
	fi

	echo "Downloading seedpipe $version for $DISTRIB_ARCH"
	wget -q -T 30 --header='Accept: application/octet-stream' -O "$package" "$url" ||
		fail "cannot download $package"
	echo "${digest#sha256:}  $package" | sha256sum -c >/dev/null 2>&1 ||
		fail "$package does not match its checksum; nothing was installed"

	# The checksum above stands in for the signature the package lacks.
	if [ "$kind" = apk ]; then
		apk add --allow-untrusted "./$package" || fail "apk could not install the package"
	else
		opkg install ${1:+--force-downgrade} "./$package" || fail "opkg could not install the package"
	fi
	# opkg calls some installs that change nothing a success.
	now="$(installed_version)"
	[ "$now" = "$version" ] || fail "version ${now:-unknown} is installed, not $version"

	report
}

# Say where the console is, once the daemon answers.
report() {
	enabled="$(uci -q get seedpipe.main.enabled)"
	/etc/init.d/seedpipe enabled || enabled=0
	case "$enabled" in
	0 | off | false | no | disabled)
		echo "seedpipe $version is installed, and switched off as before."
		return
		;;
	esac
	listen="$(uci -q get seedpipe.main.listen)"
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
	until wget -q -T 2 -O /dev/null "http://$host:$port/healthz" 2>/dev/null; do
		tries=$((tries + 1))
		if [ "$tries" -gt 20 ]; then
			echo "seedpipe $version is installed but does not answer. Its log:" >&2
			logread -e seedpipe | tail -n 5 >&2
			exit 1
		fi
		sleep 1
	done
	if [ -n "$everywhere" ]; then
		# 25.12 keeps it as 192.168.1.1/24, and there may be several.
		host="$(uci -q get network.lan.ipaddr)"
		host="${host%% *}"
		host="${host%%/*}"
	fi
	echo
	echo "seedpipe $version is running."
	echo "Console: http://${host:-ROUTER-IP}:$port/ui"
	echo "Token:   $(uci -q get seedpipe.main.token)"
}

# Last, so that a download cut short runs nothing.
main "$@"
