#!/usr/bin/env bash
# Builds the Debian package of the master, talixio-fleet_<version>_<arch>.deb, from an executable already built.
#   packaging/build-deb.sh <talixio-agent> <amd64|arm64> <output folder>
# The package brings the executable and the setup scripts to /usr/lib/talixio-fleet. Its postinst puts them in place
# (scripts/setup/fleet-update.sh --from-package): a copy first, checks after, the version before if anything fails.
# It holds no setting and no secret, and never writes over the ones of the machine.
set -euo pipefail
[ $# -eq 3 ] || { echo "usage: $0 <talixio-agent> <amd64|arm64> <output folder>" >&2; exit 2; }
exe="$1" arch="$2" out="$3"
case "$arch" in amd64|arm64) ;; *) echo "architecture: amd64 or arm64" >&2; exit 2 ;; esac
[ -f "$exe" ] || { echo "no executable $exe" >&2; exit 1; }
root="$(cd "$(dirname "$0")/.." && pwd)"
version="$(sed -n 's/^version = "\([0-9][0-9.]*\)"$/\1/p' "$root/Cargo.toml" | sed -n 1p)"
tree="$(mktemp -d)"
trap 'rm -rf "$tree"' EXIT
chmod 755 "$tree"
lib="$tree/usr/lib/talixio-fleet"
install -d -m 755 "$tree/DEBIAN" "$lib" "$tree/usr/sbin" "$tree/usr/share/doc/talixio-fleet"
install -m 755 "$exe" "$lib/talixio-agent"
for f in "$root"/scripts/setup/fleet-*.sh; do
    [ "$(basename "$f")" = fleet-install.sh ] || install -m 755 "$f" "$lib/"
done
install -m 644 "$root/scripts/setup/fleet.env.example" "$lib/"
for c in fleet-update fleet-auto fleet-secrets fleet-check; do ln -s "../lib/talixio-fleet/$c.sh" "$tree/usr/sbin/$c"; done
# updates without a terminal: installed, never enabled here (sudo fleet-auto button|auto)
install -d -m 755 "$tree/usr/lib/systemd/system"
install -m 644 "$root"/packaging/systemd/talixio-fleet-update.{path,timer,service} "$tree/usr/lib/systemd/system/"
install -m 644 "$root/LICENSE" "$tree/usr/share/doc/talixio-fleet/copyright"
install -m 755 "$root"/packaging/debian/{preinst,postinst,prerm,postrm} "$tree/DEBIAN/"
# read by preinst, before anything of the package is on the disk
install -m 755 "$root/scripts/setup/fleet-update.sh" "$tree/DEBIAN/fleet-update.sh"
size="$(du -sk "$tree/usr" | cut -f1)"
sed -e "s/@VERSION@/$version/" -e "s/@ARCH@/$arch/" -e "s/@SIZE@/$size/" "$root/packaging/debian/control" > "$tree/DEBIAN/control"
chmod 644 "$tree/DEBIAN/control"
mkdir -p "$out"
dpkg-deb --root-owner-group -Zxz --build "$tree" "$out/talixio-fleet_${version}_$arch.deb"
