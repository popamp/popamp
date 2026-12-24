#!/bin/sh
# Puts what Popamp loads at run time on Windows into <dir>, to go beside
# popamp.exe: opus.dll (from vcpkg), libopenmpt.dll and its helpers (the
# official build), the Visual C++ runtime DLLs they need, the GeneralUser
# GS SoundFont for MIDI, and their licenses under <dir>/licenses. Linux
# takes these from the system.
# Usage: packaging/windows/fetch-libs.sh <dir>
# Needs: Git Bash on Windows, curl, sha256sum, vcpkg
# (VCPKG_INSTALLATION_ROOT, as GitHub's Windows runners set it) and Visual
# Studio with the C++ tools. Zips open with Windows' own tar: Git Bash on
# the runners no longer has unzip.
set -eu

dir=${1:?usage: fetch-libs.sh <dir>}

# Pinned downloads; a new version means a new hash here.
openmpt_version=0.8.10
openmpt_sha256=52481ca47d5386616adabd8048d0e7161f8abef9063afc9b241daca1e00251db
soundfont_commit=684543d5e5efaef08d02be50dcda8d552478fa60
soundfont_sha256=9575028c7a1f589f5770fccc8cff2734566af40cd26ed836944e9a5152688cfe

vcpkg_root=${VCPKG_INSTALLATION_ROOT:?set VCPKG_INSTALLATION_ROOT to the vcpkg folder}

mkdir -p "$dir/licenses"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

fetch() { # <url> <sha256> <file>
    curl -fsSL --retry 3 -o "$3" "$1"
    echo "$2  $3" | sha256sum -c --quiet -
}

fetch "https://lib.openmpt.org/files/libopenmpt/dev/libopenmpt-$openmpt_version+release.dev.windows.vs2022.zip" \
    "$openmpt_sha256" "$tmp/openmpt.zip"
mkdir -p "$tmp/openmpt"
"$SYSTEMROOT/System32/tar.exe" -xf "$tmp/openmpt.zip" -C "$tmp/openmpt"
cp "$tmp/openmpt/bin/amd64/"*.dll "$dir/"
mkdir -p "$dir/licenses/libopenmpt"
cp "$tmp/openmpt/LICENSE.txt" "$tmp/openmpt/Licenses/"* "$dir/licenses/libopenmpt/"

raw="https://raw.githubusercontent.com/mrbumpy409/GeneralUser-GS/$soundfont_commit"
fetch "$raw/GeneralUser-GS.sf2" "$soundfont_sha256" "$dir/GeneralUser-GS.sf2"
curl -fsSL --retry 3 -o "$dir/licenses/GeneralUser-GS.txt" "$raw/documentation/LICENSE.txt"

"$vcpkg_root/vcpkg" install opus:x64-windows >/dev/null
cp "$vcpkg_root/installed/x64-windows/bin/opus.dll" "$dir/"
cp "$vcpkg_root/installed/x64-windows/share/opus/copyright" "$dir/licenses/opus.txt"

# The Visual C++ runtime these DLLs were built against, beside them, so
# they load on a Windows without the Redistributable. popamp.exe has the
# runtime linked in (.cargo/config.toml) and needs none of it. Microsoft
# allows shipping these files with a program (Visual Studio's
# "Distributable Code"); they come from the newest Visual Studio here.
vswhere="/c/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe"
vs=$(cygpath -u "$("$vswhere" -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | tr -d '\r')")
crt=$(ls -d "$vs"/VC/Redist/MSVC/*/x64/Microsoft.VC*.CRT | sort -V | tail -1)
for f in vcruntime140.dll vcruntime140_1.dll msvcp140.dll; do
    cp "$crt/$f" "$dir/"
done

ls "$dir"
