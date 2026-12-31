#!/usr/bin/env bash
set -euo pipefail

vars=(NESTO_URL NESTO_API_KEY AWS_ENDPOINT_URL_S3 AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY AWS_REGION BUCKET)
for v in "${vars[@]}"; do
  if [[ -z ${!v:-} || ${!v} == *$'\n'* || ${!v} == *$'\r'* ]]; then
    printf 'usage: set these environment variables (single line each), then run %s\n' "$0" >&2
    printf '  %s\n' "${vars[@]}" >&2
    exit 1
  fi
done

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
base=${NESTO_URL%/}
failed=0
status=000

# 1x1 rgb png
printf '\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90\x77\x53\xde\x00\x00\x00\x0cIDAT\x78\xda\x63\xf8\xcf\xc0\x00\x00\x03\x01\x01\x00\xf7\x03\x41\x43\x00\x00\x00\x00IEND\xae\x42\x60\x82' >"$tmp/smoke.png"

# one curl config line, escaped for a double-quoted value
header() {
  local v="$1: $2"
  v=${v//\\/\\\\}
  v=${v//\"/\\\"}
  printf 'header = "%s"\n' "$v"
}

auth() {
  header Authorization "Bearer $1"
}

storage() {
  header X-S3-Endpoint "$1"
  header X-S3-Access-Key-Id "$AWS_ACCESS_KEY_ID"
  header X-S3-Secret-Access-Key "$AWS_SECRET_ACCESS_KEY"
  header X-S3-Region "$AWS_REGION"
  header X-S3-Bucket "$BUCKET"
}

# reads the curl config from stdin, so secrets stay out of the process list
request() {
  : >"$tmp/body"
  status=$(curl -q -sS --max-time 120 -o "$tmp/body" -w '%{http_code}' -K - "$@") || status=000
}

has() {
  grep -Eq "$1" "$tmp/body"
}

report() {
  if [[ $1 == 0 ]]; then
    printf 'pass  %s\n' "$2"
  else
    printf 'fail  %s (status %s)\n' "$2" "$status"
    failed=1
  fi
}

object_path() {
  sed -n 's/.*"path":"\([A-Za-z0-9_./-]*\)".*/\1/p' "$tmp/body"
}

request "$base/healthz" </dev/null
ok=1
[[ $status == 200 ]] && ok=0
report "$ok" 'healthz 200'

request -X POST -F "file=@$tmp/smoke.png" "$base/v1/neon/upload" < <(auth "${NESTO_API_KEY}-wrong")
ok=1
[[ $status == 401 ]] && ok=0
report "$ok" 'wrong key 401'

request -F "file=@$tmp/smoke.png" "$base/v1/neon/upload" < <(auth "$NESTO_API_KEY"; storage https://example.com)
ok=1
[[ $status == 422 ]] && has '"code":"invalid_storage_config"' && ok=0
report "$ok" 'non-neon endpoint 422 invalid_storage_config'

request -F "file=@$tmp/smoke.png" "$base/v1/neon/upload" < <(auth "$NESTO_API_KEY"; storage "$AWS_ENDPOINT_URL_S3")
ok=1
[[ $status == 201 ]] && has '"converted":false' && ok=0
report "$ok" 'upload without convert 201'
if [[ $status == 201 ]]; then printf '      created: %s\n' "$(object_path)"; fi

request -F "file=@$tmp/smoke.png" -F convert=webp "$base/v1/neon/upload" < <(auth "$NESTO_API_KEY"; storage "$AWS_ENDPOINT_URL_S3")
ok=1
[[ $status == 201 ]] && has '"converted":true' && [[ $(object_path) == *.webp ]] && ok=0
report "$ok" 'upload with convert=webp 201'
if [[ $status == 201 ]]; then printf '      created: %s\n' "$(object_path)"; fi

path=$(object_path)
request --json "{\"path\":\"$path\"}" "$base/v1/neon/delete" < <(auth "$NESTO_API_KEY"; storage "$AWS_ENDPOINT_URL_S3")
ok=1
[[ $status == 200 ]] && has '"deleted":true' && ok=0
report "$ok" 'delete 200'

exit "$failed"
