#!/usr/bin/env bash
set -euo pipefail
for executable in protoc-gen-reallyme-buffa protoc-gen-reallyme-buffa-packaging; do
  if ! installed_version="$("${executable}" --version)"; then
    printf 'Unable to check the installed generator version.\n' >&2
    exit 1
  fi
  if [[ "${installed_version}" != "${executable} 0.1.3" ]]; then
    printf 'The published ReallyMe Buffa 0.1.3 generators are required.\n' >&2
    exit 1
  fi
done
cd "$(dirname "${BASH_SOURCE[0]}")"
buf generate
rustfmt --edition 2021 src/gen/mod.rs
