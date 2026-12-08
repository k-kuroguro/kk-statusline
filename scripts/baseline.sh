#!/usr/bin/env bash
# 移行元の ccstatusline の出力を tests/baseline/ に保存する。
# 認証情報や実際のキャッシュに触れないよう HOME を差し替える。
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
cc="$(mise where github:k-kuroguro/ccstatusline)/ccstatusline.js"
deno=$(mise which deno 2> /dev/null || command -v deno)
settings=${1:-${HOME}/.config/ccstatusline}
mkdir -p tests/baseline
for spec in full:dirty first:dirty compact:dirty no_limits:dirty full:nongit full:worktree full:detached full:rebase full:merge full:unborn full:conflict full:wide; do
   json=${spec%:*} scenario=${spec#*:}
   tmp=$(mktemp -d)
   mkdir -p "${tmp}/work" "${tmp}/home/.config"
   cp -r "${settings}" "${tmp}/home/.config/ccstatusline"
   cwd=$(scripts/scenario.sh "${scenario}" "${tmp}/work" | tail -n1)
   # fixture の時刻 (基準は 1796342400) を現在時刻にずらす
   offset=$(($(date +%s) - 1796342400))
   jq --argjson o "${offset}" '
      if .prompt_cache then .prompt_cache.expires_at += $o | .prompt_cache.last_miss_at += $o else . end
      | if .rate_limits then .rate_limits[].resets_at += $o else . end
   ' "tests/fixtures/${json}.json" > "${tmp}/shifted.json"
   sed "s|__CWD__|${cwd}|g; s|__TRANSCRIPT__|${root}/tests/fixtures/transcript.jsonl|g" "${tmp}/shifted.json" > "${tmp}/in.json"
   for _ in 1 2; do
      env -i HOME="${tmp}/home" PATH="${root}/tests/fixtures:$(dirname "$(mise which jq)"):/usr/bin:/bin" COLUMNS=160 \
         "${deno}" run -A "${cc}" --config "${tmp}/home/.config/ccstatusline/settings.json" < "${tmp}/in.json" > "${tmp}/out.txt" || echo "exit $?" >> "${tmp}/out.txt"
      sleep 1
   done
   cp "${tmp}/out.txt" "tests/baseline/${json}-${scenario}.txt"
   trash "${tmp}" 2> /dev/null || true
done
