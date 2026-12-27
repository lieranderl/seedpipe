#!/usr/bin/env bash
# Build the package for Samsung (Tizen) TVs from the two servers that
# packaging/webos/servers.sh has built:
#
#   packaging/tizen/build.sh [--developer]
#
# The .tpk lands in target/tizen. With --developer the app's service answers a
# computer on the home network that knows the key in target/tizen/key: a retail
# TV gives a computer no logs. Never give such a package to anybody else.
#
# Signed with the test certificates of Tizen's .NET SDK, unless AUTHOR_P12,
# AUTHOR_PASSWORD, DISTRIBUTOR_P12 and DISTRIBUTOR_PASSWORD name others. Needs
# THIRD-PARTY-LICENSES.txt in the repository's root (`make licenses`), Node.js,
# .NET 8 and zig (as Python's ziglang). Runs on Linux.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
servers="$root/target/webos/servers"
version="$(cat "$servers/VERSION")"
build="$(cat "$servers/BUILD")"
# Tizen takes only X.Y.Z: a release candidate has its release's number.
number="${version%-rc.*}"
[[ -s "$root/THIRD-PARTY-LICENSES.txt" ]] || { echo "no THIRD-PARTY-LICENSES.txt: run make licenses" >&2; exit 1; }

out="$root/target/tizen"
work="$out/work"
rm -rf "$work"
mkdir -p "$work/parts/bin" "$work/parts/lib" "$work/parts/res" "$work/parts/shared/res"
key=
suffix=
case "${1:-}" in
  '') ;;
  --developer)
    [[ -s "$out/key" ]] || (umask 077; od -An -N18 -tx1 /dev/urandom | tr -d ' \n' > "$out/key")
    key="$(cat "$out/key")"
    suffix=-developer
    ;;
  *) echo "unknown option $1" >&2; exit 2 ;;
esac

cp "$root/LICENSE" "$root/NOTICE" "$root/THIRD-PARTY-LICENSES.txt" "$work/parts/res/"
install -m 755 "$servers/seedpipe" "$servers/seedpipe-static" "$work/parts/bin/"
python3 -m ziglang cc -target arm-linux-gnueabi.2.17 -shared -Os -s \
  -o "$work/parts/lib/libseedpipe-probe.so" "$here/service/probe.c"
cp "$root/packaging/webos/app/largeIcon.png" "$work/parts/shared/res/icon.png"
# Mozilla's root certificates, as this Node.js carries them.
node -e '
  const { writeFileSync } = require("fs");
  const [dir, version, build, key] = process.argv.slice(1);
  const roots = require("tls").rootCertificates;
  if (roots.length < 100) throw new Error("Node.js without root certificates");
  writeFileSync(dir + "/cacert.pem",
    "# Mozilla CA certificates (MPL 2.0, https://mozilla.org/MPL/2.0/), from Node.js " + process.version + "\n" + roots.join("\n") + "\n");
  writeFileSync(dir + "/build.json", JSON.stringify({ version, build, ...(key && { key }) }) + "\n");
' "$work/parts/res" "$version" "$build" "$key"

cp -R "$here/app" "$here/service" "$work/"
rm -rf "$work"/{app,service}/{bin,obj}
sed -i "s/version=\"0\.0\.0\"/version=\"$number\"/" "$work"/{app,service}/tizen-manifest.xml
signing=()
if [[ -n "${AUTHOR_P12:-}" ]]; then
  signing=("-p:AuthorPath=$AUTHOR_P12" "-p:AuthorPass=${AUTHOR_PASSWORD:?}"
    "-p:DistributorPath=${DISTRIBUTOR_P12:?}" "-p:DistributorPass=${DISTRIBUTOR_PASSWORD:?}")
fi
export DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1
dotnet build "$work/app/app.csproj" -c Release -v quiet "-p:Parts=$work/parts" "${signing[@]}"

tpk="$out/seedpipe-$version-samsung-tizen$suffix.tpk"
mv "$work/app/bin/Release/tizen80/io.seedpipe.tizen-$number.tpk" "$tpk"
for file in bin/Seedpipe.dll bin/SeedpipeService.dll bin/seedpipe bin/seedpipe-static lib/libseedpipe-probe.so \
  res/cacert.pem res/build.json shared/res/icon.png author-signature.xml signature1.xml; do
  unzip -l "$tpk" "$file" > /dev/null || { echo "$tpk has no $file" >&2; exit 1; }
done
shipped="$(unzip -p "$tpk" res/build.json)"
if [[ -z "$key" && "$shipped" == *'"key"'* ]]; then
  rm "$tpk"
  echo "$tpk had a developer's key" >&2
  exit 1
fi
rm -rf "$work"
sha256sum "$tpk"
