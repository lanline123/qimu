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
        # Any successful run for this exact commit passes: a later
        # cancelled or still-running re-dispatch must not mask an
        # earlier green. The three failure shapes stay distinguishable.
        if ! result=$(gh run list --workflow "$flow.yml" --commit "$sha" --limit 100 --json status,conclusion --jq 'if any(.[]; .conclusion == "success") then "success" elif length == 0 then "none" elif any(.[]; .status != "completed") then "running" else "failed:" + (.[0].conclusion // "none") end'); then
            echo "$flow: cannot query workflow runs for $sha (gh failed)" >&2
            exit 1
        fi
        case "$result" in
            success) ;;
            none)
                echo "$flow has no run for $sha; dispatch it and wait for success" >&2
                exit 1 ;;
            running)
                echo "$flow is still running for $sha and has no successful run yet" >&2
                exit 1 ;;
            *)
                echo "$flow has no successful run for $sha (latest conclusion: ${result#failed:})" >&2
                exit 1 ;;
        esac
    done
fi
unset GH_TOKEN
# --locked is a formal-release gate: the committed lockfile currently
# lags the patch table (unused hayro patches), so a dev/test package
# must be allowed to refresh it in the builder. Signed releases keep
# --locked and will fail until the lockfile is regenerated and committed.
locked_args=(--locked)
if [[ ${QIMU_RELEASE_GATE:-required} == dev ]]; then locked_args=(); fi
if [[ $role == linux ]]; then
    cargo zigbuild --release "${locked_args[@]}" -p qimu-server --target x86_64-unknown-linux-gnu.2.32
    mkdir -p dist
    cp target/x86_64-unknown-linux-gnu/release/qimu-server dist/qimu-server
    (cd dist && sha256sum qimu-server > qimu-server.sha256)
    exit 0
fi
case "$role" in
    client) packages=(-p qimu-client -p qimu-cli); files=(qimu-client.exe qimu.exe); script=启幕-客户端.nsi; setup=启幕-Setup.exe ;;
    server) packages=(-p qimu-server); files=(qimu-server.exe); script=启幕-服务器.nsi; setup=启幕服务端-Setup.exe ;;
    *) exit 2 ;;
esac
# Both executables inherit the workspace version.
version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version *= *"\([^"]*\)".*/\1/p' Cargo.toml)
if [[ ! $version =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)(-rc\.([0-9]+))?$ ]]; then
    echo "Unsupported Windows package version: $version" >&2
    exit 2
fi
# Final builds sort after release candidates of the same version.
revision=${BASH_REMATCH[5]:-65535}
numeric="${BASH_REMATCH[1]}.${BASH_REMATCH[2]}.${BASH_REMATCH[3]}.$revision"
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
profile=release
installer_args=()
if [[ $role == client && ${QIMU_RELEASE_GATE:-required} == dev &&
      ${QIMU_SIGN_REQUIRED:-1} == 0 && ! -f "$work/signing.pfx" ]]; then
    profile=staging
    installer_args+=(-DQIMU_FAST_INSTALLER)
fi
echo "Building $role with Cargo profile $profile"
SECONDS=0
cargo build "${locked_args[@]}" --profile "$profile" --target "$target" "${packages[@]}"
echo "Cargo build took ${SECONDS}s"
mkdir -p packaging/win
if [[ $role == client ]]; then
    cp packaging/使用说明.txt packaging/win/
fi
for f in "${files[@]}"; do
    cp "target/$target/$profile/$f" packaging/win/
    sign "packaging/win/$f"
done
cp packaging/qimu.ico packaging/win/
cd packaging
cp "$script" "$work/installer.nsi"
# -NOCD keeps paths relative to packaging, including server-host.ps1.
SECONDS=0
LC_ALL=C.UTF-8 makensis -NOCD "${installer_args[@]}" "-DVERSION=$version" "-DWIN_VERSION=$numeric" "-DBUILD_ID=$QIMU_BUILD_ID" "$work/installer.nsi"
echo "NSIS packaging took ${SECONDS}s"
sign "$setup"
sha256sum "$setup" > "$setup.sha256"

