#!/usr/bin/env bash
set -euo pipefail

BASE=http://127.0.0.1:21080

curl -s "$BASE/api/v1/languages" | head -c 200; echo

curl -s -X POST "$BASE/api/v1/pastes" \
  -H 'Authorization: Bearer doxland_your_key_here' \
  -H 'Content-Type: application/json' \
  --data '{"title":"hello","content":"hi\n","syntax":"text","expiry":"1d","visibility":"unlisted","burn_after_read":false,"password":null,"encrypted":false,"comments_enabled":true,"pow":null}'

doxland paste --title "notes" --expiry 1w < notes.txt
doxland get https://doxland.example/p/Ab3dE5gH9jK1
