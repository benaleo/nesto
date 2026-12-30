#!/usr/bin/env bash
set -euo pipefail
key=$(openssl rand -base64 32 | tr '+/' '-_' | tr -d '=\n')
printf 'NESTO_API_KEY=%s\n' "$key"
printf 'NESTO_API_KEY_HASH=%s\n' "$(printf %s "$key" | sha256sum | cut -d' ' -f1)"
