// OS ごとの確認のテスト1本 (シナリオ) の枠。テストごとに事前の状態をそろえ、新しいデータでアプリを起動し、
// 落ちたら原因を決める材料を残してから片付ける (→ docs/testing.md「OS ごとの確認の作り」)。
// OS ごとの違い (起動・止め方・材料の取り方) は `platform` が受け持つ。
import test from 'node:test';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { cleanUp } from './common.mjs';
import { attemptName, hasPanic } from './run-files.mjs';

const defaultFailureDir = fileURLToPath(new URL('../failures/', import.meta.url));

/** 止める合図を受けてから、片付けを待つ長さ。アプリの終了の要求は 20 秒まで待つので、それより長くする */
const INTERRUPT_CLEANUP_TIMEOUT_MS = 50_000;

/** 実行中のシナリオの片付け。止める合図を受けたら、これを流してから終わる */
let activeCleanup;
let activePlatform;
let interrupting = false;
for (const [signal, number] of [
	['SIGINT', 2],
	['SIGTERM', 15],
	['SIGHUP', 1]
]) {
	process.on(signal, () => {
		// 2度目の合図は待たずに終わる
		if (interrupting) process.exit(128 + number);
		interrupting = true;
		const timer = setTimeout(() => process.exit(128 + number), INTERRUPT_CLEANUP_TIMEOUT_MS);
		// 起動の途中で止めたアプリは、まだ片付けの一覧に無いので、残ったものもまとめて止める
		Promise.resolve(activeCleanup?.())
			.finally(() => activePlatform?.stopLeftover?.())
			.catch((error) => console.error('止めたときの後片付けに失敗しました:', error))
			.finally(() => {
				clearTimeout(timer);
				process.exit(128 + number);
			});
	});
}

function callerFile() {
	const original = Error.prepareStackTrace;
	try {
		Error.prepareStackTrace = (_, frames) => frames;
		const frames = new Error().stack;
		const frame = frames.find((entry) => {
			const file = entry.getFileName();
			return file && file !== import.meta.url && !file.endsWith('/scenario.mjs');
		});
		const file = frame?.getFileName();
		return file?.startsWith('file:') ? fileURLToPath(file) : file;
	} finally {
		Error.prepareStackTrace = original;
	}
}

export function defineScenarios(platform) {
	function scenario(title, options, fn) {
		if (typeof options === 'function') [fn, options] = [options, {}];
		const file = callerFile();
		if (!file) throw new Error('シナリオのファイル名を取得できません');
		const safeTitle = title.replace(/[\\/\x00-\x1f<>:"|?*]/g, '_').replace(/^\.+$/, '_');
		return test(title, options, async (t) => {
			const apps = [];
			const dirs = [];
			const deferred = [];
			const afterStop = [];
			const notes = [];
			const ctx = {
				t,
				running: undefined,
				apps,
				notes,
				async work(name) {
					const safeName = String(name).replace(/[^\w-]/g, '_');
					// macOS の一時フォルダーは /private/var へのリンクなので、アプリが返すパスと比べられるよう実体のパスにする
					const dir = await fs.mkdtemp(
						path.join(await fs.realpath(os.tmpdir()), `weblav-e2e-${safeName}-`)
					);
					dirs.push(dir);
					return dir;
				},
				/** アプリが動いているうちに流す後片付け (窓を閉じる・クリップボードを戻すなど)。登録の逆順に流す */
				defer(step) {
					deferred.push(step);
				},
				/** アプリを止めた後に流す後片付け (アプリが開いているボリュームを外すなど)。登録の逆順に流す */
				deferAfterStop(step) {
					afterStop.push(step);
				},
				async launch(launchOptions) {
					// 止める合図を受けた後は、後片付けの後ろで新しくアプリを起動しない
					if (interrupting) throw new Error('止める合図を受けたので起動しない');
					// 新しいデータでの起動は、前のログを消す
					if (apps.length > 0) await keepPanicLogs();
					const running = await platform.launch(launchOptions);
					apps.push(running);
					ctx.running = running;
					return running;
				},
				note(text) {
					notes.push(String(text));
				}
			};
			let failed = false;
			let failure;
			let captured = false;
			const dir = path.join(
				process.env.E2E_FAILURE_DIR || defaultFailureDir,
				attemptName(file, Number(process.env.E2E_ATTEMPT || 1)),
				safeTitle
			);
			let panicLogs = 0;
			/** アプリのログに panic があれば、テストが通っていても記録に写す。run-files.mjs が見て、全体を失敗にする */
			const keepPanicLogs = async () => {
				for (const logs of (await platform.logDirs?.(ctx)) ?? []) {
					const found = await hasPanic(logs).catch((error) => {
						// 起動する前か、テストの中でデータごと消した
						if (error.code === 'ENOENT') return false;
						throw error;
					});
					if (!found) continue;
					const to = path.join(dir, `panic-${++panicLogs}`, 'app-logs');
					await fs.cp(logs, to, { recursive: true });
				}
			};
			const capture = async (error) => {
				if (captured) return;
				captured = true;
				ctx.error = error;
				try {
					await fs.mkdir(dir, { recursive: true });
					await platform.captureEvidence(dir, ctx);
				} catch (captureError) {
					console.error('失敗時の記録を残せません:', captureError);
				}
			};
			// 手順は流すときに数える。後片付けの中で起動したアプリも止めるため
			const runCleanup = () =>
				cleanUp([
					async () => {
						await cleanUp([...deferred].reverse());
					},
					async () => {
						await cleanUp([...apps].reverse().map((running) => () => platform.stop(running)));
					},
					// ログを書き終える、アプリを止めた後に見る
					keepPanicLogs,
					async () => {
						await cleanUp([...afterStop].reverse());
					},
					async () => {
						await cleanUp(
							[...dirs].reverse().map((dir) => () => fs.rm(dir, { recursive: true, force: true }))
						);
					}
				]);
			let cleaning;
			const cleanupOnce = () => (cleaning ??= runCleanup());
			activeCleanup = cleanupOnce;
			activePlatform = platform;
			try {
				try {
					ctx.startState = await platform.preflight({ title });
				} catch (error) {
					throw new Error(`事前条件を満たせません: ${error.message}`, { cause: error });
				}
				await fn(ctx);
			} catch (error) {
				failed = true;
				failure = error;
				await capture(error);
			} finally {
				try {
					await cleanupOnce();
				} catch (cleanupError) {
					// ADR: シナリオが通って後片付けだけが落ちたときは、材料を取らずにエラーだけを返す。後片付けの途中では、
					// アプリがもう止まっていて、取れる材料が無いため
					if (!failed) throw cleanupError;
					console.error('後片付けに失敗しました:', cleanupError);
				} finally {
					activeCleanup = undefined;
				}
			}
			if (failed) throw failure;
		});
	}
	return { scenario };
}
