#!/usr/bin/env bash
# テストと計測に使う作業ツリーを作る。
# usage: scenario.sh <name> <empty-dir>   (最後の行に作業ディレクトリを出す)
set -euo pipefail

export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com
export GIT_AUTHOR_DATE='2026-01-01T00:00:00Z' GIT_COMMITTER_DATE='2026-01-01T00:00:00Z'

name=$1
cd "$2"
if [[ ${name} == nongit ]]; then
   pwd
   exit
fi

git init -q -b main repo
cd repo
git remote add origin https://github.com/example/repo.git
if [[ ${name} == unborn ]]; then
   printf 'a\nb\n' > a
   git add a
   pwd
   exit
fi
printf '1\n2\n3\n' > a
git add a
git commit -qm init

diverge() {
   git switch -qc other
   echo other > a
   git commit -qam other
   git switch -q main
   echo main > a
   git commit -qam main
}

case ${name} in
dirty)
   echo stashed >> a
   git stash -q
   printf 'x\ny\n' >> a
   echo staged > s
   git add s
   echo new > untracked
   ;;
worktree)
   git worktree add -q -b feature ../linked
   cd ../linked
   ;;
detached) git switch -q --detach ;;
rebase)
   diverge
   git rebase other > /dev/null 2>&1 || true
   ;;
merge)
   diverge
   git merge -q --no-commit -s ours other > /dev/null 2>&1
   ;;
conflict)
   diverge
   git merge -q other > /dev/null 2>&1 || true
   ;;
wide) git switch -qc 'feature/日本語の長いブランチ名-🚀-とても長い名前' ;;
*) ;;
esac
pwd
