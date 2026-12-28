// macOS の自動の確認 (`macos/*.test.mjs`) を1ファイルずつ順に回す。`just macos-check-vm` (macos-vm-run.mjs) が、
// 用意した VM の中で流す。引数でテストファイルを選べる。`menu-bar` のように名前だけなら `macos/menu-bar.test.mjs`
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { testFiles } from './lib/common.mjs';
import { crashCount, watchCrashes } from './lib/macos-crash-record.mjs';
import { SCREEN_STOPPED_CODE } from './lib/macos-call.mjs';
import { runFiles } from './lib/run-files.mjs';

// キーボードとマウスを使い、ごみ箱やログイン項目も変えるので、使っている Mac では流さない
if (
	execFileSync('/usr/sbin/sysctl', ['-n', 'kern.hv_vmm_present'], {
		encoding: 'utf8'
	}).trim() !== '1'
) {
	console.error('[macos-check] just macos-check-vm で、VM の中で流してください');
	process.exit(1);
}

const e2eDir = import.meta.dirname;
const names = process.argv.slice(2);
const {
	APP,
	HOME,
	platform,
	assertGuiSession,
	assertPermissions,
	assertScreenUnlocked,
	watchSystemDialogs
} = await import('./lib/macos.mjs');
const problems = [];
for (const check of [
	assertGuiSession,
	assertScreenUnlocked,
	assertPermissions,
	() => {
		if (!fs.existsSync(APP)) throw new Error(`${APP} がありません`);
	}
]) {
	try {
		await check();
	} catch (error) {
		problems.push(error.message);
	}
}
if (problems.length) {
	for (const problem of problems) console.error(`[macos-check] ${problem}`);
	process.exit(1);
}

const macosDir = path.join(e2eDir, 'macos');
const files = testFiles(macosDir, names);

// 回している間に画面が眠ってロックされると、窓が前面にならずに落ちる。眠りかけていれば起こし (-u)、終わるまで眠らせない
const awake = spawn('caffeinate', ['-d', '-i', '-u', '-w', String(process.pid)], {
	stdio: 'ignore'
});

const failureDir = path.join(e2eDir, 'failures', 'macos');
const since = Date.now();
const dialogLog = path.join(failureDir, 'system-dialogs.txt');
const dialogLines = [];
const collectCrashes = await watchCrashes(path.join(failureDir, 'crashes'));
const stopWatching = watchSystemDialogs((windows) => {
	for (const { owner, name } of windows) {
		const line = `[macos-check] システムの確認のダイアログが出ています: ${owner}「${name}」。答えないと、テストの操作が届かずに落ちることがあります`;
		console.error(line);
		dialogLines.push(line);
	}
});
try {
	process.exitCode = await runFiles({
		files,
		cwd: e2eDir,
		failureDir,
		label: 'macos-check',
		stopCode: SCREEN_STOPPED_CODE,
		countCrashes: () => crashCount(since)
	});
} finally {
	await stopWatching();
	awake.kill();
	try {
		try {
			// 画面が止まっていると、WebLAV を止める操作も戻らない。VM の複製は、流し手が消す
			if (process.exitCode !== SCREEN_STOPPED_CODE) await platform.stopLeftover();
		} finally {
			fs.rmSync(HOME, { recursive: true, force: true });
		}
	} catch (error) {
		// 投げると、下の記録を集めずに終わる
		console.error(`[macos-check] 残った WebLAV を片付けられませんでした: ${error.message}`);
		process.exitCode ||= 1;
	}
	if (dialogLines.length) {
		fs.mkdirSync(failureDir, { recursive: true });
		fs.writeFileSync(dialogLog, `${dialogLines.join('\n')}\n`);
		console.error(
			'[macos-check] 実行中にシステムの確認のダイアログが出ました (e2e/failures/macos/system-dialogs.txt)'
		);
	}
	const crashes = await collectCrashes();
	if (crashes.length) {
		// 通ったテストの途中で落ちていても、アプリの不具合なので成功にしない
		process.exitCode ||= 1;
		console.error(
			`[macos-check] 実行中に WebLAV が落ちました (${crashes.length} 件)。クラッシュの記録は記録の置き場の failures/crashes/ にあります: ${crashes.join(', ')}`
		);
	}
}
