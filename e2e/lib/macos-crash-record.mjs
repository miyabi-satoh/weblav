// 確認の間に WebLAV が落ちたら、OS のクラッシュの記録 (.ips) を集める (→ e2e/README.md「macOS の確認」)。
// 集めるのに失敗しても、テストの結果は変えずに知らせるだけにする
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { sleep } from './common.mjs';

const REPORTS_DIR = path.join(os.homedir(), 'Library', 'Logs', 'DiagnosticReports');
/** 落ちてから .ips が書かれるまで待つ長さ (ミリ秒)。OS は、落ちた後に別のプロセスで書く */
const REPORT_DELAY_MS = 10_000;

// 名前は、束の名前でなく実行ファイルの名前 (weblav) で始まる
async function crashReports() {
	const names = await fs.readdir(REPORTS_DIR).catch((error) => {
		if (error.code === 'ENOENT') return [];
		throw error;
	});
	return names.filter((name) => name.startsWith('weblav-') && name.endsWith('.ips'));
}

/** 今ある記録を控える。返す関数を確認の後に呼ぶと、増えた記録を `dir` に写し、その名前を返す */
export async function watchCrashes(dir) {
	const report = (error) =>
		console.error(`[macos-check] クラッシュの記録を集められませんでした: ${error.message}`);
	let before;
	try {
		before = await crashReports();
	} catch (error) {
		report(error);
		return async () => [];
	}
	return async () => {
		const copied = [];
		try {
			await sleep(REPORT_DELAY_MS);
			for (const name of await crashReports()) {
				if (before.includes(name)) continue;
				await fs.mkdir(dir, { recursive: true });
				await fs.copyFile(path.join(REPORTS_DIR, name), path.join(dir, name));
				copied.push(name);
			}
		} catch (error) {
			report(error);
		}
		return copied;
	};
}
