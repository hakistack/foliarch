#!/bin/bash
# Makes the NuGet package for .NET in artifacts/ and tests it. Runs on Linux and needs
# the .NET SDK 10, Python, MinGW-w64 for the Windows library, and cargo-zigbuild with
# Zig, which lets the Linux library run on systems with glibc 2.28 or later.
set -euo pipefail
cd "$(dirname "$0")"
root=$(cd ../.. && pwd)
target=${CARGO_TARGET_DIR:-$root/target}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)

rustup target add x86_64-pc-windows-gnu x86_64-unknown-linux-gnu
cargo build --release --locked -p oficrab-native --target x86_64-pc-windows-gnu
cargo zigbuild --release --locked -p oficrab-native --target x86_64-unknown-linux-gnu.2.28

rm -rf artifacts Oficrab*/{bin,obj}
install -Ds "$target/x86_64-unknown-linux-gnu/release/liboficrab_native.so" -t artifacts/native/linux-x64
install -Ds --strip-program=x86_64-w64-mingw32-strip \
    "$target/x86_64-pc-windows-gnu/release/oficrab_native.dll" -t artifacts/native/win-x64

# Compiled code has to come with the licences of all that is in it.
mkdir artifacts/licences
python3 "$root/tools/licences.py" oficrab-native x86_64-pc-windows-gnu x86_64-unknown-linux-gnu \
    > artifacts/licences/crates.txt
cp "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" artifacts/licences/rust-library.html
cp /usr/share/doc/mingw-w64-x86-64-dev/copyright artifacts/licences/mingw-w64.txt

dotnet pack Oficrab -c Release -p:Version="$version"
# A cache of its own, as another package of this version can be in the usual one.
NUGET_PACKAGES=$PWD/artifacts/cache dotnet run --project Oficrab.Tests -c Release -p:OficrabVersion="$version"
