#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p build/fixture
cp design.json bench/scene.html build/fixture/
swiftc -swift-version 6 -parse-as-library -O bench/{Control,Workload}.swift -o build/control
for mode in light dark; do
    build/control "$mode" "$PWD/build/fixture"
    build/control "$mode" "$PWD/build/fixture" --narrow
done
