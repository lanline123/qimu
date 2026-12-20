#!/usr/bin/env bash
# Invoke from the checkout on a Linux release builder with the pinned Rust
# toolchain, mingw, NSIS, osslsigncode and the DeckCraft submodule installed.
set -euo pipefail
cd "$(dirname "$0")/.."
target=x86_64-pc-windows-gnu
role=${1:?choose client, server or linux}
sha=$(git rev-parse HEAD)
export QIMU_BUILD_ID=${QIMU_BUILD_ID:-${sha:0:12}}
case "$QIMU_BUILD_ID" in *[!a-zA-Z0-9._-]*) echo "Invalid build ID" >&2; exit 2;; esac
if [[ ${QIMU_RELEASE_GATE:-required} != dev ]]; then
    for flow in check-rust test-rust module-model; do
        result=$(gh run list --workflow "$flow.yml" --commit "$sha" --limit 1 --json conclusion --jq '.[0].conclusion')
        [[ $result == success ]] || { echo "$flow is not green for $sha" >&2; exit 1; }
    done
fi
unset GH_TOKEN
if [[ $role == linux ]]; then
    cargo zigbuild --release --locked -p qimu-server --target x86_64-unknown-linux-gnu.2.32
    mkdir -p dist
    cp target/x86_64-unknown-linux-gnu/release/qimu-server dist/qimu-server
    (cd dist && sha256sum qimu-server > qimu-server.sha256)
    exit 0
fi
case "$role" in
    client) packages=(-p qimu-client -p qimu-cli); files=(qimu-client.exe qimu.exe); script=启幕-客户端.nsi; setup=启幕-Setup.exe ;;
    server) packages=(-p qimu-server); files=(qimu-server.exe deckcraft-cli.exe); script=启幕-服务器.nsi; setup=启幕服务端-Setup.exe ;;
    *) exit 2 ;;
esac
umask 077
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
if [[ -n ${QIMU_SIGN_PFX_BASE64:-} ]]; then
    printf '%s' "$QIMU_SIGN_PFX_BASE64" | base64 -d > "$work/signing.pfx"
    printf '%s\n' "${QIMU_SIGN_PASSWORD:?missing signing password}" > "$work/pass"
    unset QIMU_SIGN_PFX_BASE64 QIMU_SIGN_PASSWORD GH_TOKEN
elif [[ ${QIMU_SIGN_REQUIRED:-1} == 1 ]]; then
    echo 'No signing certificate configured for release' >&2
    exit 1
else
    echo 'Unsigned development package' >&2
fi
sign() {
    if [[ -f "$work/signing.pfx" ]]; then
        osslsigncode sign -pkcs12 "$work/signing.pfx" -readpass "$work/pass" -h sha256 \
            -ts "${QIMU_TIMESTAMP_URL:-http://timestamp.digicert.com}" -in "$1" -out "$work/signed.exe"
        mv "$work/signed.exe" "$1"
    fi
}
cargo build --locked --release --target "$target" "${packages[@]}"
mkdir -p packaging/win
if [[ $role == server ]]; then
    (cd vendor/deckcraft && cargo build --locked --release --target "$target" -p deckcraft-cli)
    cp "vendor/deckcraft/target/$target/release/deckcraft-cli.exe" packaging/win/
else
    cp packaging/使用说明.txt packaging/win/
fi
for f in "${files[@]}"; do
    if [[ $f != deckcraft-cli.exe ]]; then cp "target/$target/release/$f" packaging/win/; fi
    sign "packaging/win/$f"
done
cp packaging/qimu.ico packaging/win/
cd packaging
cp "$script" "$work/installer.nsi"
# -NOCD keeps paths relative to packaging, including server-host.ps1.
LC_ALL=C.UTF-8 makensis -NOCD "-DBUILD_ID=$QIMU_BUILD_ID" "$work/installer.nsi"
sign "$setup"
sha256sum "$setup" > "$setup.sha256"

