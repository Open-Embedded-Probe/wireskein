#!/bin/sh
# The web app built: the GUI core for wasm32 (cargo, crates/wireskein-view-wasm), its JS glue (the wasm-bindgen CLI
# into src/wasm-pkg), then the screens (npm ci when node_modules is missing, vite into dist/).
#
#   ./build.sh          everything
#   ./build.sh wasm     only the wasm side
#
# Needs: rustup target add wasm32-unknown-unknown; the wasm-bindgen CLI of the same version as Cargo.lock's
# wasm-bindgen (cargo install --locked wasm-bindgen-cli --version 0.2.130; WASM_BINDGEN=/path/to/wasm-bindgen to
# use another); Node.js 22.12 or later (package.json's engines). JOBS=N passes -jN to cargo.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
bindgen=${WASM_BINDGEN:-wasm-bindgen}
want=0.2.130
got=$("$bindgen" --version | awk '{print $2}')
if [ "$got" != "$want" ]; then
  echo "wasm-bindgen $got: $want is wanted (cargo install --locked wasm-bindgen-cli --version $want)" >&2
  exit 1
fi
cd "$root"
# the workspace's release profile, with the wasm a little smaller (fat LTO, abort on panic: the panic hook logs it);
# (-C target-feature=+simd128 tried on 2026-12-30: analysis within 5 % either way, 1 % smaller: not worth a browser it
# would leave out)
# not stripped by cargo (wasm-bindgen reads its target_features section) but by wasm-bindgen (the names)
CARGO_PROFILE_RELEASE_LTO=true CARGO_PROFILE_RELEASE_PANIC=abort CARGO_PROFILE_RELEASE_STRIP=false \
  cargo build --release -p wireskein-view-wasm --target wasm32-unknown-unknown ${JOBS:+-j$JOBS}
"$bindgen" --target web --remove-name-section --remove-producers-section --out-dir "$here/src/wasm-pkg" \
  target/wasm32-unknown-unknown/release/wireskein_view_wasm.wasm
ls -l "$here"/src/wasm-pkg/*.wasm
[ "${1:-}" = wasm ] && exit 0
cd "$here"
[ -d node_modules ] || npm ci
npm run build
