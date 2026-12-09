#!/bin/bash
# Compile libnozy_ffi for the iPhone and generate the Swift bridge.
# Runs on the EAS Mac before CocoaPods. Android builds skip this.
set -euo pipefail

echo "eas-ios-ffi: platform=${EAS_BUILD_PLATFORM:-unset}"
if [ "${EAS_BUILD_PLATFORM:-}" = "android" ]; then
  echo "eas-ios-ffi: skip on Android"
  exit 0
fi

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT=""
dir="$SCRIPT_DIR"
while [ "$dir" != "/" ]; do
  if [ -f "$dir/nozy-ffi/Cargo.toml" ] && [ -f "$dir/Cargo.toml" ]; then
    ROOT="$dir"
    break
  fi
  dir="$(dirname "$dir")"
done

if [ -z "$ROOT" ]; then
  echo "eas-ios-ffi: nozy-ffi was not in the EAS upload."
  echo "The archive must include nozy-ffi/, src/, and zeaking/."
  exit 1
fi

if ! command -v rustup >/dev/null 2>&1; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain stable
fi
# shellcheck disable=SC1091
source "$HOME/.cargo/env"
rustup target add aarch64-apple-ios

# zeaking's lightwalletd feature runs prost in build.rs. The EAS Mac has no protoc.
if ! command -v protoc >/dev/null 2>&1; then
  echo "eas-ios-ffi: protoc missing, installing"
  PROTOC_VER="29.3"
  case "$(uname -m)" in
    arm64|aarch64) PROTOC_ARCH="osx-aarch_64" ;;
    x86_64) PROTOC_ARCH="osx-x86_64" ;;
    *)
      echo "eas-ios-ffi: unsupported arch $(uname -m)"
      exit 1
      ;;
  esac
  PROTOC_TMP="$(mktemp -d)"
  curl -fsSL -o "$PROTOC_TMP/protoc.zip" \
    "https://github.com/protocolbuffers/protobuf/releases/download/v${PROTOC_VER}/protoc-${PROTOC_VER}-${PROTOC_ARCH}.zip"
  unzip -q -o "$PROTOC_TMP/protoc.zip" -d "$HOME/.local"
  chmod +x "$HOME/.local/bin/protoc"
  export PATH="$HOME/.local/bin:$PATH"
fi
export PROTOC="$(command -v protoc)"
echo "eas-ios-ffi: protoc=$PROTOC version=$(protoc --version)"

IOS_DIR="$ROOT/nozy-mobile/modules/nozy-wallet/ios"
GEN_DIR="$IOS_DIR/generated"
mkdir -p "$GEN_DIR"

echo "eas-ios-ffi: compiling libnozy_ffi for aarch64-apple-ios"
cd "$ROOT"
cargo build -p nozy-ffi --release --target aarch64-apple-ios
cp "$ROOT/target/aarch64-apple-ios/release/libnozy_ffi.a" "$IOS_DIR/libnozy_ffi.a"

echo "eas-ios-ffi: generating Swift bindings"
cargo run -p nozy-ffi --features bindgen --bin uniffi-bindgen -- \
  generate \
  --library "$IOS_DIR/libnozy_ffi.a" \
  --language swift \
  --out-dir "$GEN_DIR"

echo "eas-ios-ffi: linked $IOS_DIR/libnozy_ffi.a"
