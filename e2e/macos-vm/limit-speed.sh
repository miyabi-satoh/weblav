#!/bin/bash
set -euo pipefail
# 確かめ用の WebLAV のポートから送る速さを 240Mbit/s に絞る (prepare.sh が root で流す。理由は e2e/README.md「macOS の確認」)。
# 速さは e2e/lib/macos.mjs の loosenSpeedLimit と揃える

# e2e/lib/common.mjs の PORT と揃える
PORT=18370

(
	cat /etc/pf.conf
	echo "dummynet out quick on lo0 proto tcp from any port $PORT to any pipe 1"
) >/etc/pf.weblav-e2e.conf
pfctl -E -f /etc/pf.weblav-e2e.conf

heap_size() { sysctl -n "net.inet.ip.dummynet.$1"; }

# FIX: macOS の dummynet は、送り待ちを並べる表 (ready_heap と extract_heap) を最初に使うときに、待たずにメモリを確保する。
# まれに確保できず、そのときのパケットが管に残り、後のパケットもすべてその後ろで止まる (XNU の ip_dummynet.c の heap_insert)。
# 表は一度できれば残るので、ここで両方を作らせ、できなければ管を消してやり直す。
# 閉じたポートに接続すると、断る返事が管を通る。extract_heap は遅れのある管が使うので、作る間だけ遅れを付ける
for _ in {1..20}; do
	dnctl pipe 1 config bw 240Mbit/s delay 10ms
	nc -z -G 1 127.0.0.1 "$PORT" || true
	if (($(heap_size ready_heap) > 0 && $(heap_size extract_heap) > 0)); then
		dnctl pipe 1 config bw 240Mbit/s
		exit 0
	fi
	echo '速さの絞りがパケットを通さないので、入れ直します' >&2
	dnctl -q flush
done
echo '速さの絞りを入れられませんでした' >&2
exit 1
