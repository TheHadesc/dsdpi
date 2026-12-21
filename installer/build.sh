#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

target=x86_64-pc-windows-gnullvm
linker=${DSDPI_LINKER:-x86_64-w64-mingw32-clang}
windres=${DSDPI_WINDRES:-x86_64-w64-mingw32-windres}
makensis=${DSDPI_MAKENSIS:-makensis}
mkdir -p .build dist

if [[ -z "${GPUI_SHADERS_DIR:-}" || ! -f "$GPUI_SHADERS_DIR/quad_vs.cso" ]]; then
    echo 'GPUI_SHADERS_DIR must point to the D3D11 shaders compiled by GPUI 0.3.0 on Windows.' >&2
    exit 1
fi
GPUI_SHADERS_DIR=$(realpath "$GPUI_SHADERS_DIR")
export GPUI_SHADERS_DIR

fetch() {
    local archive="$1" url="$2" hash="$3"
    if [[ ! -f "$archive" ]]; then
        curl --fail --silent --show-error --location --output "$archive.part" "$url"
        mv "$archive.part" "$archive"
    fi
    echo "$hash  $archive" | sha256sum --check
}

fetch .build/goodbyedpi-0.2.3rc3-2.zip \
    https://github.com/ValdikSS/GoodbyeDPI/releases/download/0.2.3rc3/goodbyedpi-0.2.3rc3-2.zip \
    37f96b32d050dadcc930a639eba68e1ccd57ed5c04a5f77dfca908f01905a4c5
fetch .build/zapret2-v1.0.9.zip \
    https://github.com/bol-van/zapret2/releases/download/v1.0.9/zapret2-v1.0.9.zip \
    e0c9bcc6044e285717bab15a2d32f9cb2ea1c266f51bcea03277d6509e47789f
unzip -oq .build/goodbyedpi-0.2.3rc3-2.zip 'goodbyedpi-0.2.3rc3-2/x86_64/*' 'goodbyedpi-0.2.3rc3-2/licenses/*' -d .build/goodbyedpi-0.2.3rc3
unzip -oq .build/zapret2-v1.0.9.zip 'zapret2-v1.0.9/binaries/windows-x86_64/*' 'zapret2-v1.0.9/lua/*' 'zapret2-v1.0.9/docs/LICENSE.txt' -d .build/zapret2-v1.0.9

(
    cd installer
    "$windres" --codepage=65001 -i dsdpi.rc -O coff -o ../.build/dsdpi-resource.o
)
resource_hash=$(sha256sum .build/dsdpi-resource.o)
resource=".build/dsdpi-resource-${resource_hash%% *}.o"
mv .build/dsdpi-resource.o "$resource"
CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER="$linker" \
    cargo rustc --locked --release --target "$target" -- -C "link-arg=$PWD/$resource"
cargo metadata --locked --format-version 1 --filter-platform "$target" > .build/rust-metadata.json
python3 installer/rust-notices.py .build/rust-metadata.json .build/RUST-DEPENDENCIES.txt
"$makensis" -V2 -INPUTCHARSET UTF8 installer/setup.nsi
