#!/bin/sh
# Rebuilds vendor/codiff/walkthrough-guide.md from Codiff's main branch. The result
# matches `codiff --walkthrough-guide`: the authoring guide, then the JSON schema.
set -eu

base=https://raw.githubusercontent.com/nkzw-tech/codiff/main
cd "$(dirname "$0")/.."

guide=$(curl -fsSL "$base/bin/walkthrough-guide.md")
schema=$(curl -fsSL "$base/core/walkthrough/narrative-walkthrough.schema.json" | jq .)
printf '%s\n\n```json\n%s\n```\n' "$guide" "$schema" > vendor/codiff/walkthrough-guide.md
curl -fsSL "$base/LICENSE" > vendor/codiff/LICENSE
