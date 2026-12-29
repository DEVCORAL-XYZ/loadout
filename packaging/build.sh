#!/bin/sh
# Builds the downloads for a release into dist/. Needs cargo-deb,
# cargo-generate-rpm, mksquashfs and curl, on a Debian that's old enough for the result to run elsewhere.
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
    packaging/loadout.1 packaging/completions/loadout.bash \
    packaging/completions/_loadout packaging/completions/loadout.fish \
    media/icon/loadout.svg media/icon/loadout-48.png media/icon/loadout-128.png \
    media/icon/loadout-256.png ui/fonts/OFL.txt README.md LICENSE; do
    install -D -m "$(stat -c %a "$file")" "$file" "target/$name/$file"
done
tar -C target --owner=0 --group=0 -czf "$dist/$name.tar.gz" "$name"
rm -r "target/${name:?}"

# An AppImage is a small program that mounts the folder packed behind it.
runtime="https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64"
runtime_sum=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
if [ "$(uname -m)" = x86_64 ]; then
    app="$PWD/target/AppDir"
    rm -rf "$app"
    DESTDIR="$app" PREFIX=/usr packaging/install.sh
    ln -s usr/bin/loadout "$app/AppRun"
    cp packaging/loadout.desktop media/icon/loadout.svg "$app"
    curl -sSfL "$runtime" -o target/runtime
    echo "$runtime_sum  target/runtime" | sha256sum --check --quiet
    mksquashfs "$app" target/app.squashfs -root-owned -noappend -comp zstd -quiet -no-progress
    cat target/runtime target/app.squashfs >"$dist/Loadout-$version-x86_64.AppImage"
    chmod +x "$dist/Loadout-$version-x86_64.AppImage"
fi

cd "$dist"
sha256sum -- * >SHA256SUMS
cat SHA256SUMS
