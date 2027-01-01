// アプリがアクセシビリティの要求に応えない間の、アプリと WebKit のプロセスのスタックを残す (→ e2e/README.md「macOS の確認」)。
// 落ちたテストの材料 (`captureEvidence`) は時間切れの後に取るので、その時にはアプリが応え、どこで止まっていたかが分からない。
import { spawn } from 'node:child_process';
import fsSync from 'node:fs';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { withTimeout } from './common.mjs';

/** 応えなかった (kAXErrorCannotComplete) 読み取りのエラー。コードの後は、戻るまでにかかった時間 (`AX_STRICT`) */
const NO_ANSWER = /\(-25204, (\d+)ms\)/;
/** 応える用意が無くてすぐに失敗したのと、待っても応えなかったのを分ける長さ */
const NO_ANSWER_MS = 1000;
/** 材料を取るときに、スタックを取り終えるのを待つ上限。読むのは数秒で、残りは関数の名前を引く時間 */
const COPY_LIMIT_MS = 30_000;

/**
 * 応えない間のスタックを、テストごとに1回だけ裏で取る。`command(pid, dir)` は、`dir` に書き出すコマンドと引数を返す。
 * 取っている間もテストは待たず、結果も変えない。写すのは落ちたときだけ
 */
export function hangRecorder(command, { copyLimit = COPY_LIMIT_MS } = {}) {
	let record = null;
	let paused = false;
	return {
		/** 次のテストのために、取ったことを忘れる */
		reset() {
			record = null;
		},
		/** 起動を待つ間は取らない。起動の途中のアプリは1秒以上応えないことがあり、そこで1回の分を使うと、後で止まったときに取れない */
		pause() {
			paused = true;
		},
		resume() {
			paused = false;
		},
		/** `pid` のアプリの読み取りが `message` で失敗した。待っても応えなかったのなら、取り始める */
		notice(pid, message) {
			if (paused || record || !pid || !(Number(message.match(NO_ANSWER)?.[1]) >= NO_ANSWER_MS))
				return;
			console.log(`アプリが応えないので、スタックを取り始めます: ${message}`);
			try {
				const dir = fsSync.mkdtempSync(path.join(os.tmpdir(), 'weblav-hang-'));
				// テストのエラーや、ほかのログと突き合わせるため
				fsSync.writeFileSync(
					path.join(dir, 'started.txt'),
					`${new Date().toISOString()}\n${message}\n`
				);
				const child = spawn(...command(pid, dir), { stdio: 'ignore' });
				// 取り終える前にテストが全部終わったら、待たずに終わる
				child.unref();
				const done = new Promise((resolve, reject) => {
					child.on('error', reject);
					child.on('exit', (code, signal) =>
						code === 0
							? resolve()
							: reject(new Error(`応えない間のスタックを取れない (${code ?? signal})`))
					);
				});
				done.catch(() => {});
				record = { dir, done };
			} catch (error) {
				// 元の失敗を隠さないよう投げず、写すときに伝える
				record = { done: Promise.reject(error) };
				record.done.catch(() => {});
			}
		},
		/** 取ってあれば、終わるのを上限まで待って `to` に写す。上限を過ぎるか取るのに失敗したら、書けた分を写してから投げる */
		async copyTo(to) {
			if (!record || record.copied) return;
			record.copied = true;
			const { dir, done } = record;
			try {
				await withTimeout(done, copyLimit, '応えない間のスタックを取る');
			} finally {
				if (dir) await fs.cp(dir, to, { recursive: true });
			}
		}
	};
}
