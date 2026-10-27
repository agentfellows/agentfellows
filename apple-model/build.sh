#!/bin/sh
# Builds bin/fella-apple-model with the Swift compiler alone (Command Line
# Tools are enough; Xcode is not needed).
set -eu
cd "$(dirname "$0")"
mkdir -p bin
swiftc -O -o bin/fella-apple-model Sources/*.swift 2>&1 || exit 1
echo "built $(pwd)/bin/fella-apple-model"
