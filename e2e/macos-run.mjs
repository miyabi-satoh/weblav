// `just macos-check` の入口。macOS の自動の確認 (`macos/*.test.mjs`) を1ファイルずつ順に回す。
//
// 既定ではビルドして確かめ用の束を作る。--no-build で省き、--prepare ではダイアログを出さず事前確認だけ行う。
// Terminal.app から流す。エージェントは bash scripts/in-terminal.sh just macos-check ... を使う。
// 引数でテストファイルを選べる。`tray` のように名前だけなら `macos/tray.test.mjs`
import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { stripVTControlCharacters } from 'node:util';

let prepare = false;
let noBuild = false;
const names = [];
for (const arg of process.argv.slice(2)) {
	if (arg === '--prepare') prepare = true;
	else if (arg === '--no-build') noBuild = true;
	else if (arg.startsWith('--')) {
		console.error('使い方: just macos-check [--prepare] [--no-build] [テスト名...]');
		process.exit(2);
	} else names.push(arg);
}
if (process.platform !== 'darwin') {
	console.error('[macos-check] macOS で回してください');
	process.exit(1);
}

const e2eDir = path.dirname(fileURLToPath(import.meta.url));
const repoDir = path.dirname(e2eDir);
if (!noBuild) {
	for (const [command, args] of [
		['just', ['build']],
		[process.execPath, ['scripts/bundle-mac.mjs', '--check']]
	]) {
		const result = spawnSync(command, args, { cwd: repoDir, stdio: 'inherit' });
		if (result.error || result.status !== 0) {
			if (result.error) console.error(`[macos-check] ${result.error.message}`);
			process.exit(1);
		}
	}
}
const { APP, HOME, assertGuiSession, assertPermissions, assertScreenUnlocked, watchSystemDialogs } =
	await import('./lib/macos.mjs');
const problems = [];
for (const check of [
	assertGuiSession,
	assertScreenUnlocked,
	() => assertPermissions({ ask: !prepare }),
	() => {
		if (!fs.existsSync(APP))
			throw new Error(
				`${APP} がありません。just macos-check を --no-build なしで流して作ってください`
			);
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
if (prepare) {
	console.log('[macos-check] 事前確認 OK');
	process.exit(0);
}

const macosDir = path.join(e2eDir, 'macos');
const files = (
	names.length > 0
		? names.map((name) => (name.endsWith('.mjs') ? name : `${name}.test.mjs`))
		: fs.readdirSync(macosDir).filter((name) => name.endsWith('.test.mjs'))
)
	.sort()
	.map((name) => path.join(macosDir, name));

// 回している間に画面が眠ってロックされると、窓が前面にならずに落ちる。眠りかけていれば起こし (-u)、終わるまで眠らせない
const awake = spawn('caffeinate', ['-d', '-i', '-u', '-w', String(process.pid)], {
	stdio: 'ignore'
});

const failureDir = path.join(e2eDir, 'screenshots', 'macos-failures');
const dialogLog = path.join(failureDir, 'system-dialogs.txt');
// 落ちた回の記録。テストの出力 (どの段で何が返ったか) と、確かめ用の WebLAV のログ (終わるとデータの置き場ごと消える) を残す
const outputLog = path.join(failureDir, 'test-output.log');
const appLogs = path.join(failureDir, 'app-logs');
fs.mkdirSync(failureDir, { recursive: true });
for (const file of [dialogLog, outputLog, appLogs])
	fs.rmSync(file, { recursive: true, force: true });
let dialogSeen = false;
const stopWatching = watchSystemDialogs((windows) => {
	dialogSeen = true;
	for (const { owner, name } of windows) {
		const line = `[macos-check] システムの確認のダイアログが出ています: ${owner}「${name}」。答えないと、テストの操作が届かずに落ちることがあります`;
		console.error(line);
		const sound = spawn('afplay', ['/System/Library/Sounds/Glass.aiff'], { stdio: 'ignore' });
		sound.on('error', () => {});
		try {
			fs.appendFileSync(dialogLog, `${line}\n`);
		} catch (error) {
			console.error(`[macos-check] ダイアログを記録できません: ${error.message}`);
		}
	}
});
try {
	// 確かめ用の WebLAV は同じデータの置き場を使うので、ファイルを並べて回さない
	process.exitCode = await new Promise((resolve) => {
		const child = spawn(
			process.execPath,
			[
				'--test',
				'--test-concurrency=1',
				// 画面に出すものと同じ形で、ファイルにも書く
				'--test-reporter=spec',
				'--test-reporter-destination=stdout',
				'--test-reporter=spec',
				`--test-reporter-destination=${outputLog}`,
				...files
			],
			{ cwd: e2eDir, stdio: 'inherit' }
		);
		child.once('error', () => resolve(1));
		child.once('close', (code) => resolve(code ?? 1));
	});
} finally {
	await stopWatching();
	awake.kill();
	if (process.exitCode === 0) fs.rmSync(outputLog, { force: true });
	else {
		// spec の reporter は色を出し先ごとでなく一度に決めるので、Terminal.app から流すとファイルにも色の符号が入る
		try {
			fs.writeFileSync(outputLog, stripVTControlCharacters(fs.readFileSync(outputLog, 'utf8')));
		} catch (error) {
			if (error.code !== 'ENOENT')
				console.error(`[macos-check] テストの出力を整えられません: ${error.message}`);
		}
		try {
			fs.cpSync(path.join(HOME, 'logs'), appLogs, { recursive: true });
		} catch (error) {
			if (error.code !== 'ENOENT')
				console.error(`[macos-check] WebLAV のログを残せません: ${error.message}`);
		}
		console.error(
			'[macos-check] 落ちた回の記録: e2e/screenshots/macos-failures/test-output.log (テストの出力)・app-logs/ (WebLAV のログ。最後に回したファイルの分)'
		);
	}
	fs.rmSync(HOME, { recursive: true, force: true });
	if (dialogSeen) {
		console.error(
			process.exitCode === 0
				? '[macos-check] 実行中にシステムの確認のダイアログが出ました (e2e/screenshots/macos-failures/system-dialogs.txt)'
				: '[macos-check] 落ちたのは、途中で出たシステムの確認のダイアログのせいかもしれません (e2e/screenshots/macos-failures/system-dialogs.txt)'
		);
	}
}
