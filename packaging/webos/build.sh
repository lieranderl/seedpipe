#!/usr/bin/env bash
# Build the package for LG webOS TVs from the two servers of servers.sh:
#
#   packaging/webos/build.sh
#
# The .ipk lands in target/webos. Needs THIRD-PARTY-LICENSES.txt in the
# repository's root (`make licenses`), Node.js 20 or newer and npm. Runs on Linux.
set -euo pipefail

cli='@webos-tools/cli@3.2.6'

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
out="$root/target/webos"
version="$(cat "$out/servers/VERSION")"
build="$(cat "$out/servers/BUILD")"
# webOS takes only X.Y.Z: a release candidate has its release's number.
number="${version%-rc.*}"
[[ -s "$root/THIRD-PARTY-LICENSES.txt" ]] || { echo "no THIRD-PARTY-LICENSES.txt: run make licenses" >&2; exit 1; }

work="$out/work"
rm -rf "$work"
mkdir -p "$work"
cd "$work"
cp -R "$here/app" "$here/service" .
cp service/qr.js app/
mkdir service/bin
install -m 755 "$out/servers/seedpipe" "$out/servers/seedpipe-static" service/bin/
cp "$root/LICENSE" "$root/NOTICE" "$root/THIRD-PARTY-LICENSES.txt" service/
# Mozilla's root certificates, as this Node.js carries them: older TVs have
# outdated ones.
node -e '
  const { writeFileSync, readFileSync } = require("fs");
  const [version, number, build] = process.argv.slice(1);
  const roots = require("tls").rootCertificates;
  if (roots.length < 100) throw new Error("Node.js without root certificates");
  writeFileSync("service/cacert.pem",
    "# Mozilla CA certificates (MPL 2.0, https://mozilla.org/MPL/2.0/), from Node.js " + process.version + "\n" + roots.join("\n") + "\n");
  for (const file of ["app/appinfo.json", "service/package.json"]) {
    const json = JSON.parse(readFileSync(file, "utf8"));
    json.version = number;
    writeFileSync(file, JSON.stringify(json, null, 2) + "\n");
  }
  writeFileSync("service/build.json", JSON.stringify({ version, build }) + "\n");
' "$version" "$number" "$build"

# Not minified: that could turn the service into JavaScript old TVs lack, and
# would garble line numbers in a tester's error.
npx --yes --package "$cli" ares-package --no-minify --outdir "$work" app service
ipk="$out/seedpipe-$version-lg-webos.ipk"
mv "$work/io.seedpipe.webos_${number}_all.ipk" "$ipk"

# The TV runs the servers from this file as they were packed.
mkdir unpacked
(cd unpacked && ar x "$ipk" data.tar.gz)
[[ "$(tar -tvzf unpacked/data.tar.gz | grep -c '^-rwxr-xr-x .*/io\.seedpipe\.webos\.service/bin/seedpipe')" == 2 ]] ||
  { echo "the servers are not executable in $ipk" >&2; exit 1; }
rm -rf "$work"
sha256sum "$ipk"
