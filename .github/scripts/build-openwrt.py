#!/usr/bin/env python3
"""Wrap a release archive's static Linux binary as OpenWrt packages.

    build-openwrt.py ARCHIVE_DIR VERSION OPENWRT_ARCH OUT_DIR [--revision N]

ARCHIVE_DIR is the unpacked seedpipe-VERSION-linux-ARCH directory, and
OPENWRT_ARCH the package architecture (`cat /etc/apk/arch` on 25.12, `opkg
print-architecture` before), one of ARCHITECTURES. REVISION counts packages of
the same seedpipe version, as opkg skips one it already has. Writes an .ipk for
OpenWrt 24.10 and older and an .apk for 25.12 and newer; both are unsigned.

The .apk is in the version 2 format, which apk-tools 3 also installs: it is
only gzip and tar, so building it needs neither apk-tools nor root.
"""
import argparse
import gzip
import hashlib
import io
import os
import pathlib
import re
import tarfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
PACKAGING = ROOT / "packaging/openwrt"
NAME = "seedpipe"
DESCRIPTION = "Torrent streaming server with a web console"
URL = "https://github.com/lieranderl/seedpipe"
LICENSES = "/usr/share/licenses/seedpipe"
CONFFILES = ["/etc/config/seedpipe"]
# The ELF class and machine each architecture runs. 32-bit ARM is missing on
# purpose: the armv7 binary needs an FPU that some of those routers lack.
AARCH64, X86_64 = (2, 183), (2, 62)
ARCHITECTURES = {
    "aarch64_cortex-a53": AARCH64,
    "aarch64_cortex-a72": AARCH64,
    "aarch64_cortex-a76": AARCH64,
    "aarch64_generic": AARCH64,
    "x86_64": X86_64,
}
# Fixed ids are OpenWrt's to give out; without one the router picks a free id.
USER = "seedpipe:seedpipe"

HEAD = "#!/bin/sh\n"
FUNCTIONS = """[ "${IPKG_NO_SCRIPT}" = "1" ] && exit 0
[ -s "${IPKG_INSTROOT}/lib/functions.sh" ] || exit 0
. "${IPKG_INSTROOT}/lib/functions.sh"
"""
APK_ENV = f'export root="${{IPKG_INSTROOT}}"\nexport pkgname="{NAME}"\n'
UPGRADE = "export PKG_UPGRADE=1\n"
IPK_SCRIPTS = {
    "postinst": HEAD + FUNCTIONS + "default_postinst $0 $@\n",
    "prerm": HEAD + FUNCTIONS + "default_prerm $0 $@\n",
}
APK_SCRIPTS = {
    "post-install": HEAD + FUNCTIONS + APK_ENV + "add_group_and_user\ndefault_postinst\n",
    # Stops the old daemon, so that the new one starts from a closed library.
    "pre-upgrade": HEAD + UPGRADE + FUNCTIONS + APK_ENV + "default_prerm\n",
    "post-upgrade": HEAD + UPGRADE + FUNCTIONS + APK_ENV + "add_group_and_user\ndefault_postinst\n",
    "pre-deinstall": HEAD + FUNCTIONS + APK_ENV + "default_prerm\n",
}


def check_binary(binary, arch):
    if arch not in ARCHITECTURES:
        raise SystemExit(f"no package for {arch}: expected one of {', '.join(ARCHITECTURES)}")
    machine = int.from_bytes(binary[18:20], "little")
    if binary[:4] != b"\x7fELF" or (binary[4], machine) != ARCHITECTURES[arch]:
        raise SystemExit(f"the archive's seedpipe is not a binary for {arch}")
    # Android's and FreeBSD's binaries have the same machine. A static Linux one
    # names no other system (0 or 3) and no loader (a PT_INTERP header, 3).
    start = int.from_bytes(binary[32:40], "little")
    size, count = (int.from_bytes(binary[at:at + 2], "little") for at in (54, 56))
    headers = [int.from_bytes(binary[at:at + 4], "little") for at in range(start, start + size * count, size or 1)]
    if binary[7] not in (0, 3) or 3 in headers:
        raise SystemExit("the archive's seedpipe is not a static Linux binary")


def package_versions(version, revision):
    """The .ipk and .apk spellings; both sort -rc.N before the release."""
    match = re.fullmatch(r"(\d+\.\d+\.\d+)(?:-rc\.(\d+))?", version)
    if not match:
        raise SystemExit(f"version {version} is not MAJOR.MINOR.PATCH or MAJOR.MINOR.PATCH-rc.N")
    base, rc = match.groups()
    ipk, apk = (f"{base}~rc{rc}", f"{base}_rc{rc}") if rc else (base, base)
    return f"{ipk}-r{revision}", f"{apk}-r{revision}"


def package_files(archive):
    """Every installed file as {path: (mode, bytes)}."""
    def read(name):
        return (PACKAGING / name).read_bytes()

    return {
        "/usr/bin/seedpipe": (0o755, (archive / "seedpipe").read_bytes()),
        "/etc/init.d/seedpipe": (0o755, read("seedpipe.init")),
        "/etc/hotplug.d/block/90-seedpipe": (0o644, read("seedpipe.hotplug")),
        "/etc/config/seedpipe": (0o600, read("seedpipe.config")),
        "/etc/uci-defaults/95-seedpipe": (0o644, read("seedpipe.uci-defaults")),
        "/lib/upgrade/keep.d/seedpipe": (0o644, b"/etc/seedpipe/\n"),
        f"{LICENSES}/LICENSE": (0o644, (archive / "LICENSE").read_bytes()),
        f"{LICENSES}/NOTICE": (0o644, (archive / "NOTICE").read_bytes()),
        f"{LICENSES}/THIRD-PARTY-LICENSES.txt.gz": (
            0o644,
            gzip.compress((archive / "THIRD-PARTY-LICENSES.txt").read_bytes(), mtime=0),
        ),
    }


def tar_gz(files, mtime, prefix="./", checksums=False, end=True):
    """A gzipped tar of {path: (mode, bytes)}, owned by root, with its directories.

    An .apk wants names without PREFIX, the SHA-1 of every file in its header
    (CHECKSUMS) and no END blocks in the part before the files.
    """
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w", format=tarfile.PAX_FORMAT) as tar:
        def add(name, mode, data=None):
            info = tarfile.TarInfo(name)
            info.mode, info.mtime, info.uname, info.gname = mode, mtime, "root", "root"
            if data is None:
                info.type = tarfile.DIRTYPE
                tar.addfile(info)
            else:
                info.size = len(data)
                if checksums:
                    info.pax_headers = {"APK-TOOLS.checksum.SHA1": hashlib.sha1(data).hexdigest()}
                tar.addfile(info, io.BytesIO(data))

        seen = set()
        for path, (mode, data) in sorted(files.items()):
            relative = pathlib.PurePosixPath(path.lstrip("/"))
            for parent in reversed(relative.parents):
                if parent not in seen:
                    seen.add(parent)
                    if str(parent) != ".":
                        add(f"{prefix}{parent}/", 0o755)
                    elif prefix:
                        add(prefix, 0o755)
            add(f"{prefix}{relative}", mode, data)
        length = tar.offset
    return gzip.compress(raw.getvalue() if end else raw.getvalue()[:length], mtime=0)


def build_ipk(files, version, arch, mtime, out):
    control = "".join(f"{key}: {value}\n" for key, value in [
        ("Package", NAME),
        ("Version", version),
        ("License", "Apache-2.0"),
        ("Section", "net"),
        ("Require-User", USER),
        ("URL", URL),
        ("Architecture", arch),
        ("Installed-Size", sum(len(data) for _, data in files.values())),
        ("Description", DESCRIPTION),
    ])
    meta = {
        "control": (0o644, control.encode()),
        "conffiles": (0o644, "".join(f"{path}\n" for path in CONFFILES).encode()),
        **{name: (0o755, text.encode()) for name, text in IPK_SCRIPTS.items()},
    }
    out.write_bytes(tar_gz({
        "debian-binary": (0o644, b"2.0\n"),
        "data.tar.gz": (0o644, tar_gz(files, mtime)),
        "control.tar.gz": (0o644, tar_gz(meta, mtime)),
    }, mtime))


def build_apk(files, version, arch, mtime, out):
    # What opkg keeps in its own database, OpenWrt's scripts and sysupgrade
    # read from these files in an .apk.
    lists = f"/lib/apk/packages/{NAME}"
    hashes = "".join(f"{path} {hashlib.sha256(files[path][1]).hexdigest()}\n" for path in CONFFILES)
    files = {
        **files,
        f"{lists}.list": (0o644, "".join(f"{path}\n" for path in sorted(files)).encode()),
        f"{lists}.conffiles": (0o644, "".join(f"{path}\n" for path in CONFFILES).encode()),
        f"{lists}.conffiles_static": (0o644, hashes.encode()),
        f"{lists}.rusers": (0o644, f"{USER}\n".encode()),
    }
    data = tar_gz(files, mtime, prefix="", checksums=True)
    info = "".join(f"{key} = {value}\n" for key, value in [
        ("pkgname", NAME),
        ("pkgver", version),
        ("pkgdesc", DESCRIPTION),
        ("url", URL),
        ("builddate", mtime),
        ("size", sum(len(content) for _, content in files.values())),
        ("arch", arch),
        ("origin", NAME),
        ("license", "Apache-2.0"),
        ("datahash", hashlib.sha256(data).hexdigest()),
    ])
    control = {
        ".PKGINFO": (0o644, info.encode()),
        **{f".{name}": (0o755, text.encode()) for name, text in APK_SCRIPTS.items()},
    }
    out.write_bytes(tar_gz(control, mtime, prefix="", end=False) + data)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("archive", type=pathlib.Path)
    parser.add_argument("version")
    parser.add_argument("arch")
    parser.add_argument("out", type=pathlib.Path)
    parser.add_argument("--revision", type=int, default=1)
    args = parser.parse_args()

    ipk_version, apk_version = package_versions(args.version, args.revision)
    files = package_files(args.archive)
    check_binary(files["/usr/bin/seedpipe"][1], args.arch)
    mtime = int(os.environ.get("SOURCE_DATE_EPOCH") or (args.archive / "seedpipe").stat().st_mtime)
    args.out.mkdir(parents=True, exist_ok=True)
    # Named like the release's archives; only a repackaged version says so.
    stem = f"seedpipe-{args.version}" + (f"-r{args.revision}" if args.revision != 1 else "")
    for kind, version, build in [("ipk", ipk_version, build_ipk), ("apk", apk_version, build_apk)]:
        out = args.out / f"{stem}-openwrt-{args.arch}.{kind}"
        build(files, version, args.arch, mtime, out)
        print(f"{out} {out.stat().st_size}")


if __name__ == "__main__":
    main()
