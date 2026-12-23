#!/usr/bin/env bash
# Wrap an existing package-linux.sh archive in a local amd64 Debian package.
set -euo pipefail

if [[ $# != 2 ]]; then
    echo "usage: package-deb.sh <shellpp-*-linux-x64.tar.gz> <out-dir>" >&2
    exit 2
fi

archive="$1"
out="$2"
archive_name="${archive##*/}"
if [[ ! "$archive_name" =~ ^shellpp-([0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?)-linux-x64\.tar\.gz$ ]]; then
    echo "package-deb: expected a versioned Shell++ x64 Linux archive" >&2
    exit 2
fi

# Sort a release candidate before its final release in dpkg.
upstream_version="${BASH_REMATCH[1]}"
prerelease="${BASH_REMATCH[2]}"
build_metadata="${BASH_REMATCH[3]}"
base_version="${upstream_version%"${prerelease}${build_metadata}"}"
version="${base_version}${prerelease/#-/\~}${build_metadata//-/+}-0local1"
dpkg --validate-version "$version"
name="${archive_name%.tar.gz}"
staging="$(mktemp -d)"
trap 'rm -rf -- "$staging"' EXIT

payload=(shellpp shellpp.desktop shellpp.png LICENSE THIRD_PARTY_NOTICES.md README-linux.txt)
members=()
for file in "${payload[@]}"; do
    members+=("$name/$file")
done
tar --extract --gzip --file "$archive" --directory "$staging" \
    --no-same-owner --no-same-permissions --no-recursion -- "$name/" "${members[@]}"

source_dir="$staging/$name"
if [[ ! -d "$source_dir" || -L "$source_dir" ]]; then
    echo "package-deb: expected archive directory $name" >&2
    exit 1
fi
for file in "${payload[@]}"; do
    if [[ ! -f "$source_dir/$file" || -L "$source_dir/$file" ]]; then
        echo "package-deb: expected regular archive file $name/$file" >&2
        exit 1
    fi
done

pkg="$staging/package"
install -Dm755 "$source_dir/shellpp" "$pkg/usr/bin/shellpp"
install -Dm644 "$source_dir/shellpp.desktop" "$pkg/usr/share/applications/shellpp.desktop"
install -Dm644 "$source_dir/shellpp.png" "$pkg/usr/share/icons/hicolor/128x128/apps/shellpp.png"
doc="$pkg/usr/share/doc/shellpp"
install -Dm644 "$source_dir/LICENSE" "$doc/copyright"
install -m644 "$source_dir/THIRD_PARTY_NOTICES.md" "$doc/"
install -m644 "$source_dir/README-linux.txt" "$doc/"

installed_size="$(du -sk "$pkg" | cut -f1)"
mkdir -p "$pkg/DEBIAN"
cat > "$pkg/DEBIAN/control" <<EOF
Package: shellpp
Version: $version
Architecture: amd64
Section: net
Priority: optional
Maintainer: Shell++ contributors <packages@shellpp.invalid>
Homepage: https://github.com/proxyboy228/shellpp
Installed-Size: $installed_size
Depends: libc6 (>= 2.35), libgcc-s1, libxcb1, libxkbcommon0, libxkbcommon-x11-0, libx11-xcb1, libwayland-client0, libfontconfig1, libfreetype6
Recommends: ca-certificates, fonts-dejavu-core, libegl1, libegl-mesa0, libgl1-mesa-dri
Suggests: libvulkan1, mesa-vulkan-drivers, gnome-keyring
Description: Local-first SSH and SFTP client
 Shell++ provides terminal sessions, SFTP and port forwarding for desktop users.
EOF
(
    cd "$pkg"
    find usr -type f -print0 | sort -z | xargs -0 md5sum > DEBIAN/md5sums
)

export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(stat -c %Y "$source_dir")}"
mkdir -p "$out"
deb="shellpp_${version}_amd64.deb"
dpkg-deb --root-owner-group --build "$pkg" "$staging/$deb"
install -m644 "$staging/$deb" "$out/$deb"
echo "package-deb: $out/$deb"
