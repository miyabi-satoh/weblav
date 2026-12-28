// 渡した cargo のコマンドを流し、MSVC の C1056 で失敗したときだけ、警告を出して2回までやり直す (Windows の just が使う)。
//   node scripts/cargo-retry.mjs cargo <cargo の引数…>
// FIX: cc クレートが付ける -Brepro のとき、cl.exe は .o を書いて閉じた後に開き直し、日時の欄を書き換える。その間にほかのプロセスが .o を読んでいると、
// 読む側が書き込みを許していても C1056 で失敗する。相手はすぐ離すので、やり直せば通る。-Brepro を打ち消す指定は cl.exe にも cc にもない。
// ほかの失敗はやり直さない

import { spawn, spawnSync } from 'node:child_process';
import { setTimeout as sleep } from 'node:timers/promises';

const RETRIES = 2;
const WAIT_MS = 1000;
const DRAIN_MS = 1000;
const LOCKED = /fatal error C1056\b/;

const [command, ...args] = process.argv.slice(2);
let interrupted = false;

function runOnce() {
	return new Promise((resolve, reject) => {
		const env = { ...process.env };
		// stderr をパイプで受けると、cargo が色を付けなくなる
		if (process.stderr.isTTY && !env.CARGO_TERM_COLOR && !env.NO_COLOR)
			env.CARGO_TERM_COLOR = 'always';
		// stdout は、呼ぶ側が JSON (--message-format) を読むので、そのまま渡す。cc の出力は stderr に出る
		const child = spawn(command, args, { stdio: ['inherit', 'inherit', 'pipe'], env });
		const chunks = [];
		child.stderr.on('data', (chunk) => {
			chunks.push(chunk);
			process.stderr.write(chunk);
		});
		child.on('error', reject);
		// cl.exe が残すプロセス (vctip.exe など) がパイプを持ち続けると close が来ないので、cargo が終わったら待つのは少しだけにする
		child.on('exit', () => setTimeout(() => child.stderr.destroy(), DRAIN_MS).unref());
		child.on('close', (code) =>
			resolve({ code: code ?? 1, locked: LOCKED.test(Buffer.concat(chunks).toString('utf8')) })
		);
	});
}

async function runWithRetries() {
	const name = [command, args[0]].join(' ');
	for (let retried = 0; ; retried++) {
		const { code, locked } = await runOnce();
		if (code === 0) {
			// vitest の実行し直しの警告 (frontend/scripts/) と同じ「⚠ Flaky test」の形にし、まとめて探せるようにする
			if (retried)
				console.error(
					`⚠ Flaky test: ${name} が C1056 (.o をほかのプロセスが読んでいた) で失敗し、${retried} 回やり直して成功しました`
				);
			return 0;
		}
		if (!locked || interrupted || retried === RETRIES) return code;
		console.error(
			`C1056 (.o をほかのプロセスが読んでいた) で失敗したので、やり直します (${retried + 1}/${RETRIES})`
		);
		await sleep(WAIT_MS);
		if (interrupted) return code;
	}
}

// FIX: cargo は、ビルドスクリプトの出力が UTF-8 として読めないと、出さずに捨てる。日本語の cl.exe は端末のコードページ (ふつうは 932) で書くので、
// C1056 もほかの C++ のエラーも消える。流す間だけ UTF-8 にし、終わったら戻す
async function withUtf8Console(work) {
	if (process.platform !== 'win32') return work();
	const chcp = (...page) =>
		spawnSync('chcp.com', page, {
			encoding: 'latin1',
			stdio: ['inherit', 'pipe', 'ignore']
		}).stdout?.match(/\d+/)?.[0];
	const before = chcp();
	if (!before || before === '65001') return work();
	chcp('65001');
	try {
		return await work();
	} finally {
		chcp(before);
	}
}

// Ctrl+C は cargo にも届く。先に終わってコードページを戻し損ねないよう、cargo が終わるのを待つ
for (const signal of ['SIGINT', 'SIGBREAK']) {
	if (signal === 'SIGINT' || process.platform === 'win32')
		process.on(signal, () => (interrupted = true));
}
process.exitCode = await withUtf8Console(runWithRetries);
