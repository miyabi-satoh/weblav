#!/usr/bin/env bash
# 引数のコマンドを、Terminal.app の新しい窓でこのリポジトリから流し、終わるまで待って、出力と終了コードを返す。
# macOS の画面を使う確かめ (just macos-check) は、許可を付けた Terminal.app から流す。エージェントのシェル (Herdr・hc のタブ・Claude Code) は、ログインした画面のセッションの外か、許可の付かないアプリの下で動くため (e2e/README.md「macOS の確認」)。
# 出力は窓にも出す。終わったら、流した窓を閉じる。
set -euo pipefail
if [ "$#" -lt 1 ]; then
    echo "使い方: bash scripts/in-terminal.sh <コマンド>..." >&2
    exit 2
fi
repo=$(cd "$(dirname "$0")/.." && pwd)
dir=$(mktemp -d "${TMPDIR:-/tmp}/weblav-terminal.XXXXXX")
trap 'rm -rf "$dir"' EXIT
# Terminal.app のシェルは、呼んだ側の PATH (cargo・just など) を持たないので、渡す
{
    echo '#!/bin/bash'
    # 呼んだ側の PATH には OS の道具の場所 (/usr/sbin の ioreg・lsof など) が無いことがあるので、OS の既定の場所も後ろに足す
    printf 'export PATH=%q:/usr/bin:/bin:/usr/sbin:/sbin\n' "$PATH"
    printf 'cd %q\n' "$repo"
    printf 'dir=%q\n' "$dir"
    printf 'command=('
    printf '%q ' "$@"
    printf ')\n'
    cat <<'INNER'
# 終了コードは、窓を閉じられて止まったときも書く (書かれないと、呼んだ側が待ち続ける)。書いてから名前を替えるので、呼んだ側は書きかけを読まない
code=129
trap 'echo "$code" > "$dir/exit.tmp"; mv "$dir/exit.tmp" "$dir/exit"' EXIT
# ADR: Ctrl-C はコマンドが受けて片付けるので、ここでは抜けない。窓を閉じたときだけ抜ける
trap ':' INT TERM
trap 'exit' HUP
# ADR: tee は Ctrl-C でも窓を閉じても止めない (止まると、片付けているコマンドの出力が、ログに残らない)
"${command[@]}" 2>&1 | (trap '' INT HUP; exec tee "$dir/output.log")
code=${PIPESTATUS[0]}
# シェルが終わってから閉じるので、「終了しますか」の確かめは出ない。Terminal が自分を操作するので、オートメーションの許可も尋ねない
tty=$(tty)
(sleep 1; osascript -e "tell application \"Terminal\" to close (every window whose tty of selected tab is \"$tty\")") </dev/null >/dev/null 2>&1 &
disown
INNER
} > "$dir/run.command"
chmod +x "$dir/run.command"
open -a Terminal "$dir/run.command"
while [ ! -f "$dir/exit" ]; do sleep 1; done
cat "$dir/output.log"
exit "$(cat "$dir/exit")"
