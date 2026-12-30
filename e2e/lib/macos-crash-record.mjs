// 確認の間に WebLAV が落ちたら、OS のクラッシュの記録 (.ips) を集める (→ e2e/README.md「macOS の確認」)。
// 集めるのに失敗しても、知らせるだけにする。落ちた回を流し直さないのは run-files.mjs (crashesSince) が受け持つ。
// 通ったテストの途中で落ちていても全体を失敗にするのは、run-files.mjs と、集めた記録があれば macos-run.mjs がする
import { execFile } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';
import { sleep, waitFor } from './common.mjs';

const execFileAsync = promisify(execFile);

const REPORTS_DIR = path.join(os.homedir(), 'Library', 'Logs', 'DiagnosticReports');
// macOS 26 は、書き終わった記録を1分ほどで Retired へ移す
const REPORT_DIRS = [REPORTS_DIR, path.join(REPORTS_DIR, 'Retired')];
/** 終わる間際に落ちた分が OS のログに出るまで待つ長さ */
const LOG_DELAY_MS = 3_000;
/** .ips がそろうまで待つ長さの上限。VM では、落ちてから書き終わるまで1分を超えることがある */
const REPORTS_TIMEOUT_MS = 180_000;

// 名前は、束の名前でなく実行ファイルの名前 (weblav) で始まる
async function crashReports() {
	const found = new Set();
	for (const dir of REPORT_DIRS) {
		const names = await fs.readdir(dir).catch((error) => {
			if (error.code === 'ENOENT') return [];
			throw error;
		});
		for (const name of names)
			if (name.startsWith('weblav-') && name.endsWith('.ips')) found.add(name);
	}
	return [...found];
}

/** 記録を `dir` に写す。一覧を読んだ後に Retired へ移っていることがあるので、順に探す */
async function copyReport(name, dir) {
	for (const from of REPORT_DIRS) {
		try {
			await fs.copyFile(path.join(from, name), path.join(dir, name));
			return;
		} catch (error) {
			if (error.code !== 'ENOENT') throw error;
		}
	}
	throw new Error(`${name} がありません`);
}

/**
 * `since` から後に WebLAV が落ちた回数。カーネルが、クラッシュの記録のために落ちたプロセスを残すときのログで数える。
 * .ips を書くプロセスでは待てない (macOS 27 は書く間だけ動くものがあるが、26 は常駐のものが書く)
 */
export async function crashCount(since) {
	await sleep(LOG_DELAY_MS);
	const { stdout } = await execFileAsync(
		'/usr/bin/log',
		[
			'show',
			...['--style', 'compact', '--start', `@${Math.floor(since / 1000)}`],
			'--predicate',
			'process == "kernel" AND eventMessage BEGINSWITH "weblav[" AND eventMessage CONTAINS "Corpse allowed"'
		],
		{ maxBuffer: 16 * 1024 * 1024, timeout: 120_000 }
	);
	return stdout.split('\n').filter((line) => line.includes('Corpse allowed')).length;
}

/** 今ある記録を控える。返す関数を確認の後に呼ぶと、増えた記録を `dir` に写し、その名前を返す */
export async function watchCrashes(dir) {
	const report = (error) =>
		console.error(`[macos-check] クラッシュの記録を集められませんでした: ${error.message}`);
	const since = Date.now();
	let before;
	try {
		before = await crashReports();
	} catch (error) {
		report(error);
		return async () => [];
	}
	const added = async () => (await crashReports()).filter((name) => !before.includes(name));
	return async () => {
		const copied = [];
		try {
			const crashes = await crashCount(since);
			await waitFor(added, (names) => names.length >= crashes, {
				label: `クラッシュの記録が ${crashes} 件そろう`,
				timeout: REPORTS_TIMEOUT_MS
			});
		} catch (error) {
			// 数えられない・そろわないときも、書かれた分は集める
			report(error);
		}
		for (const name of await added().catch((error) => (report(error), []))) {
			try {
				await fs.mkdir(dir, { recursive: true });
				await copyReport(name, dir);
				copied.push(name);
			} catch (error) {
				// 1件写せなくても、残りは集める
				report(error);
			}
		}
		return copied;
	};
}
