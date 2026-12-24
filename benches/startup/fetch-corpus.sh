#!/usr/bin/env bash
# downloads the real scripts used by the startup benchmark, pinned by version and checksum
set -euo pipefail

cd "$(dirname "$0")"
mkdir -p corpus

fetch() {
  local url=$1 integrity=$2 member=$3 out=$4
  [ -f "corpus/$out" ] && return
  local tmp
  tmp=$(mktemp)
  curl -fsSL "$url" -o "$tmp"
  local actual
  actual="sha512-$(openssl dgst -sha512 -binary "$tmp" | base64 -w0)"
  if [ "$actual" != "$integrity" ]; then
    echo "checksum mismatch for $url" >&2
    rm -f "$tmp"
    exit 1
  fi
  tar -xzOf "$tmp" "package/$member" > "corpus/$out.part"
  mv "corpus/$out.part" "corpus/$out"
  rm -f "$tmp"
}

npm=https://registry.npmjs.org
fetch $npm/typescript/-/typescript-5.9.3.tgz \
  sha512-jl1vZzPDinLr9eUt3J/t7V6FgNEw9QjvBPdysz9KfQDD41fQrC2Y4vKQdiaUpFT4bXlb1RHhLpp8wtm6M5TgSw== \
  lib/typescript.js typescript.js
fetch $npm/three/-/three-0.180.0.tgz \
  sha512-o+qycAMZrh+TsE01GqWUxUIKR1AL0S8pq7zDkYOQw8GqfX8b8VoCKYUoHbhiX5j+7hr8XsuHDVU6+gkQJQKg9w== \
  build/three.cjs three.js
fetch $npm/react-dom/-/react-dom-19.2.0.tgz \
  sha512-UlbRu4cAiGaIewkPyiRGJk0imDN2T3JjieT6spoL2UeSf5od4n5LB/mQ4ejmxhCFT1tYe8IvaFulzynWovsEFQ== \
  cjs/react-dom-client.development.js react-dom.js
fetch $npm/lodash/-/lodash-4.17.21.tgz \
  sha512-v2kDEe57lecTulaDIuNTPy3Ry4gLGJ6Z1O3vE1krgXZNrsQ+LFTGHVxVjcXPs17LhbZVGedAJv8XZ1tvj5FvSg== \
  lodash.js lodash.js
ls -l corpus
