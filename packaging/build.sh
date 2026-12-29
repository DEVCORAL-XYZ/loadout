#!/bin/sh
# Builds the downloads for a release into dist/. Needs cargo-deb and
# cargo-generate-rpm, on a Debian that's old enough for the result to run elsewhere.
set -eu
cd "$(dirname "$0")/.."
dist="$PWD/dist"
rm -rf "$dist"
mkdir -p "$dist"

cargo build --release --locked
version=$(target/release/loadout --version | cut -d' ' -f2)

cargo deb --no-build --output "$dist"
cargo generate-rpm --output "$dist"

# The same folders as the source, so the install script works in both.
name="loadout-$version-linux-$(uname -m)"
for file in target/release/loadout packaging/install.sh packaging/scripts/postinst \
    packaging/70-loadout.rules packaging/loadout.desktop packaging/loadout.metainfo.xml \
    packaging/loadout.1 \
    media/icon/loadout.svg media/icon/loadout-48.png media/icon/loadout-128.png \
    media/icon/loadout-256.png ui/fonts/OFL.txt README.md LICENSE; do
    install -D -m "$(stat -c %a "$file")" "$file" "target/$name/$file"
done
tar -C target --owner=0 --group=0 -czf "$dist/$name.tar.gz" "$name"
rm -r "target/${name:?}"

cd "$dist"
sha256sum -- * >SHA256SUMS
cat SHA256SUMS
