#!/bin/bash
set -uo pipefail
# 応えなくなったアプリ ($1) と、そのアプリの WebKit のプロセスのスタックを、フォルダー $2 に書く (../lib/macos-hang.mjs が裏で流す)。
# どのアプリの WebKit のプロセスかを launchctl procinfo で見るのに、管理者の権限が要る

pid=$1
dir=$2

ps -axo pid,stat,pcpu,time,lstart,command | grep -E "^ *($pid|PID) |com\.apple\.WebKit\." | grep -v grep >"$dir/processes.txt"

# 3秒の間、10ミリ秒ごとに読む。既定の1ミリ秒ごとだと、読む側の負荷で VM のほかの処理が遅くなる
take() {
	sample "$2" 3 10 -file "$dir/$1-$2.txt" >"$dir/$1-$2.log" 2>&1
}

take weblav "$pid" &
for child in $(pgrep -f 'com\.apple\.WebKit\.'); do
	# WebKit のプロセスは launchd の子なので、親でなく、OS が持ち主とみるアプリで選ぶ (Safari のものなどを除く)
	info=$(launchctl procinfo "$child" 2>/dev/null)
	grep -qE "^[[:space:]]*responsible pid = $pid\$" <<<"$info" || continue
	name=$(ps -o comm= -p "$child")
	take "${name##*.}" "$child" &
done
wait
