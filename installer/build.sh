#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

target=x86_64-pc-windows-gnullvm
linker=${DSDPI_LINKER:-x86_64-w64-mingw32-clang}
windres=${DSDPI_WINDRES:-x86_64-w64-mingw32-windres}
makensis=${DSDPI_MAKENSIS:-makensis}
archive=.build/goodbyedpi.zip
url=https://github.com/ValdikSS/GoodbyeDPI/releases/download/0.2.2/goodbyedpi-0.2.2.zip

mkdir -p .build dist
if [[ ! -f "$archive" ]]; then
    curl --fail --silent --show-error --location --output "$archive.part" "$url"
    mv "$archive.part" "$archive"
fi
echo "00a2f8b99cd817f8c7fc4c449033015f039d18af213de78cb66bf202277c0628  $archive" | sha256sum --check
unzip -oq "$archive" 'goodbyedpi-0.2.2/x86_64/*' 'goodbyedpi-0.2.2/licenses/*' -d .build

(
    cd installer
    "$windres" --codepage=65001 -i dsdpi.rc -O coff -o ../.build/dsdpi-resource.o
)
resource_hash=$(sha256sum .build/dsdpi-resource.o)
resource=".build/dsdpi-resource-${resource_hash%% *}.o"
mv .build/dsdpi-resource.o "$resource"
CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER="$linker" \
    cargo rustc --locked --release --target "$target" -- -C "link-arg=$PWD/$resource"
"$makensis" -V2 installer/setup.nsi
