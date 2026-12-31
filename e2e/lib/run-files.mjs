// OS ごとの確認の実行の入口。ファイルごとに別のプロセスで順に流し、落ちたファイルの出力を残し、
// 止めたときはテストのプロセスまで止める (→ docs/testing.md「OS ごとの確認の作り」)。
import { spawn } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { stripVTControlCharacters } from 'node:util';

/** 止める合図を送ってから強制的に止めるまで待つ長さ。テストの後片付け (scenario.mjs) が終わるのに足りる長さ */
const STOP_TIMEOUT_MS = 60_000;

/** 落ちたファイルを流し直す回数。1ファイルのまれな失敗で、VM の起動からの長い確認をやり直さないため (vitest・Playwright と同じ回数) */
const RETRIES = 2;
/** 流し直しても通らなかったファイルがこの数になったら、続くファイルは流し直さない */
const MAX_RETRIED_FAILURES = 3;

/** ファイルの、その回の記録を置くフォルダーの名前。2回目からは `<ファイル>-<回>` */
export function attemptName(file, attempt) {
	const name = path.basename(file).replace(/\.test\.mjs$/, '');
	return attempt > 1 ? `${name}-${attempt}` : name;
}

/** `dir` の下のファイルのうち `wanted` が選んだものに、アプリの panic の行 (src/logging.rs) があるか */
export async function hasPanic(dir, wanted = () => true) {
	const entries = await fs.readdir(dir, { recursive: true, withFileTypes: true });
	for (const entry of entries) {
		const file = path.join(entry.parentPath, entry.name);
		if (!entry.isFile() || !wanted(file)) continue;
		if ((await fs.readFile(file, 'utf8')).includes('a panic occurred')) return true;
	}
	return false;
}

/** その回の記録に写したアプリのログ (scenario.mjs の app-logs) に、panic の行があるか */
const panicked = (dir) => hasPanic(dir, (file) => file.split(path.sep).includes('app-logs'));

/** テストの出力 (spec の集計の行) から、飛ばしたテストの数を読む */
const skippedCount = (output) => Number(output.match(/^ℹ skipped (\d+)$/m)?.[1] ?? 0);

function signalTree(child, force) {
	if (!child?.pid) return;
	if (process.platform === 'win32') {
		// Windows には止める合図を送る口が無い。Ctrl+C は同じコンソールのテストのプロセスにも直に届き、
		// そちらはシナリオの後片付けを流してから止まるので、1度目は待つ。taskkill は後片付けを飛ばして強制的に止める
		if (!force) return;
		const killer = spawn('taskkill', ['/pid', String(child.pid), '/T', '/F'], { stdio: 'ignore' });
		killer.on('error', () => child.kill());
		killer.on('exit', (code) => {
			if (code !== 0) child.kill();
		});
		return;
	}
	try {
		process.kill(-child.pid, force ? 'SIGKILL' : 'SIGINT');
	} catch (error) {
		if (error.code !== 'ESRCH') console.error('テストを止められません:', error);
	}
}

/**
 * 落ちたファイルは流し直し、通れば成功として数えて、最後に `⚠ Flaky test` の行を出す。
 * `crashesSince` は、渡した時刻 (ms) から後に、OS の記録で WebLAV が落ちた回数を返す。落ちた回は、流し直して通っても不具合が隠れるだけなので、流し直さない。
 * 通ったテストの途中で落ちていても、最後に数えて、全体を失敗にする。数えられなかったときも失敗にする。
 * 一部のスレッドだけが panic で終わってアプリが動き続けたときは、OS の記録に残らないので、シナリオが写したアプリのログで見る。
 * 飛ばしたテストは失敗にせず、数を結果に出す。
 * `stopCode` で終わったファイルがあれば、流し直さず、残りも流さずにその終了コードを返す (続けても通らないと分かったとき)
 */
export async function runFiles({
	files,
	cwd,
	failureDir,
	label,
	stopCode,
	crashesSince = async () => 0
}) {
	failureDir = path.resolve(failureDir);
	await fs.rm(failureDir, { recursive: true, force: true });
	await fs.mkdir(failureDir, { recursive: true });
	let interrupted = 0;
	let child;
	let timer;
	// 1度目の合図はテストに渡し、テストが後片付けを済ませて終わるのを待つ。2度目か、待ちが切れたら強制的に止める
	const interrupt = (signal) => {
		if (interrupted) {
			if (child) signalTree(child, true);
			return;
		}
		interrupted = 128 + os.constants.signals[signal];
		if (!child) return;
		signalTree(child, false);
		timer = setTimeout(() => signalTree(child, true), STOP_TIMEOUT_MS);
	};
	const signals = ['SIGINT', 'SIGTERM', 'SIGHUP'];
	for (const signal of signals) process.on(signal, interrupt);
	/** 1ファイルを流して、終了コードと出力を返す */
	const runFile = async (file, attempt) => {
		const chunks = [];
		const env = { ...process.env, E2E_FAILURE_DIR: failureDir, E2E_ATTEMPT: String(attempt) };
		delete env.NODE_TEST_CONTEXT;
		const code = await new Promise((resolve) => {
			child = spawn(
				process.execPath,
				// ADR: テストを同じプロセスで流す (isolation none)。止める合図をシナリオの後片付けが受けられるように
				['--test', '--test-isolation=none', '--test-concurrency=1', '--test-reporter=spec', file],
				{
					cwd,
					detached: process.platform !== 'win32',
					env,
					stdio: ['ignore', 'pipe', 'pipe']
				}
			);
			for (const [stream, destination] of [
				[child.stdout, process.stdout],
				[child.stderr, process.stderr]
			]) {
				stream.on('data', (chunk) => {
					destination.write(chunk);
					chunks.push(chunk);
				});
			}
			child.on('error', (error) => {
				const message = `${error.stack || error}\n`;
				process.stderr.write(message);
				chunks.push(Buffer.from(message));
			});
			child.on('close', (status) => resolve(status ?? 1));
		});
		clearTimeout(timer);
		child = undefined;
		return { code, output: stripVTControlCharacters(Buffer.concat(chunks).toString('utf8')) };
	};
	/** `since` から後に WebLAV が落ちた回数。調べられなければ `undefined` */
	const countCrashes = (since) =>
		crashesSince(since).catch((error) => {
			console.error(`[${label}] WebLAV が落ちたかを調べられません: ${error.message}`);
		});
	/** 記録に写したアプリのログに panic があるか。読めないときは、あるとみる */
	const panicInLogs = (dir) =>
		panicked(dir).catch((error) => {
			console.error(`[${label}] アプリのログを読めません: ${error.message}`);
			return true;
		});
	/**
	 * `since` に始めて落ちた回の間に、WebLAV が落ちたか。調べられないときは、落ちたとみる。
	 * メインスレッドの panic は巻き戻して普通に終わり、OS のクラッシュの記録に残らないので、アプリのログでも見る
	 */
	const crashed = async (dir, since) =>
		(await panicInLogs(dir)) || (await countCrashes(since)) !== 0;
	const startedAt = Date.now();
	const results = [];
	let stopped = false;
	/** 流し直しても通らなかったファイルの数 */
	let brokenFiles = 0;
	let crashes;
	try {
		for (const file of files) {
			if (interrupted || stopped) break;
			/** 落ちた回の記録の置き場 */
			const failures = [];
			let passed = false;
			let skipped = 0;
			let panicDir;
			// 直らない失敗が続いたら、流し直さない。広く壊れているときに残りを何度も流すと、VM の時間の上限で打ち切られ、記録が残らない
			const attempts = brokenFiles < MAX_RETRIED_FAILURES ? 1 + RETRIES : 1;
			for (let attempt = 1; attempt <= attempts; attempt++) {
				const dir = path.join(failureDir, attemptName(file, attempt));
				await fs.mkdir(dir, { recursive: true });
				if (interrupted) break;
				const attemptAt = Date.now();
				const { code, output } = await runFile(file, attempt);
				passed = code === 0 && !interrupted;
				stopped = stopCode !== undefined && code === stopCode;
				skipped = skippedCount(output);
				if (passed) {
					if (await panicInLogs(dir)) panicDir = dir;
					// テストが自分で残した記録があれば、消さない
					await fs.rmdir(dir).catch((error) => {
						if (error.code !== 'ENOTEMPTY' && error.code !== 'ENOENT') throw error;
					});
					break;
				}
				await fs.writeFile(path.join(dir, 'test-output.log'), output);
				failures.push(dir);
				if (interrupted || stopped) break;
				if (attempt === attempts) break;
				if (await crashed(dir, attemptAt)) {
					console.error(`[${label}] WebLAV が落ちたので流し直しません: ${file}`);
					break;
				}
				if (interrupted) break;
				console.log(`[${label}] 落ちたので流し直します (${attempt + 1} 回目): ${file}`);
			}
			if (!passed) brokenFiles++;
			results.push({ file, passed, failures, skipped, panicDir });
		}
		// 通ったテストの途中で落ちていても、アプリの不具合なので成功にしない
		if (!interrupted && !stopped) crashes = await countCrashes(startedAt);
	} finally {
		clearTimeout(timer);
		for (const signal of signals) process.removeListener(signal, interrupt);
	}
	console.log(`[${label}] 結果:`);
	for (const { file, passed, failures, skipped, panicDir } of results) {
		const note = skipped ? ` (${skipped} 件は飛ばした)` : '';
		console.log(`  ${passed && !panicDir ? '成功' : '失敗'}: ${file}${note}`);
		for (const dir of failures) console.log(`    記録: ${dir}`);
		if (panicDir) console.log(`    テストは通ったが、WebLAV の一部が落ちた。記録: ${panicDir}`);
	}
	const skippedTotal = results.reduce((sum, { skipped }) => sum + skipped, 0);
	if (skippedTotal) console.log(`  飛ばしたテスト: ${skippedTotal} 件`);
	if (stopped && results.length < files.length)
		console.log(`  流していない: ${files.length - results.length} ファイル`);
	for (const { file, passed, failures } of results)
		if (passed && failures.length) console.log(`⚠ Flaky test: ${file}`);
	if (interrupted) return interrupted;
	if (stopped) return stopCode;
	if (crashes === undefined) {
		console.error(`[${label}] WebLAV が落ちていないことを確かめられないので、失敗にします`);
		return 1;
	}
	if (crashes > 0) {
		console.error(`[${label}] 実行中に WebLAV が落ちました (${crashes} 回)`);
		return 1;
	}
	return results.every(({ passed, panicDir }) => passed && !panicDir) ? 0 : 1;
}
