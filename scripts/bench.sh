#!/usr/bin/env bash
# 描画時間の中央値を測り、目標 (10ms / 50ms) の 3 倍を超えたら失敗する。
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
cargo build --release --quiet
bin=${root}/target/release/kk-statusline

tmp=$(mktemp -d)
mkdir "${tmp}/work"
cwd=$(scripts/scenario.sh dirty "${tmp}/work" | tail -n1)
sed "s|__CWD__|${cwd}|g; s|__TRANSCRIPT__|${root}/tests/fixtures/transcript.jsonl|g" tests/fixtures/full.json > "${tmp}/in.json"
export PATH="${root}/tests/fixtures:${PATH}" COLUMNS=160 XDG_CACHE_HOME="${tmp}/cache" XDG_CONFIG_HOME="${tmp}/config"

"${bin}" < "${tmp}/in.json" > /dev/null
sleep 1
hyperfine --shell=none --warmup 3 --runs 50 --input "${tmp}/in.json" --export-json "${tmp}/warm.json" "${bin}"
hyperfine --shell=none --runs 30 --input "${tmp}/in.json" --export-json "${tmp}/cold.json" \
   --prepare "find ${tmp}/cache -ignore_readdir_race -type f -delete" "${bin}"

status=0
for spec in warm:0.030 cold:0.150; do
   name=${spec%:*} limit=${spec#*:}
   median=$(jq '[.results[0].measurements[].time_wall_clock.value] | sort | .[length / 2 | floor]' "${tmp}/${name}.json")
   echo "${name}: median ${median}s (limit ${limit}s)"
   jq -en --argjson m "${median}" --argjson l "${limit}" '$m <= $l' > /dev/null || status=1
done
exit "${status}"
