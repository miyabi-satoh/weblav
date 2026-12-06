// `just macos-check` の入口。macOS の自動の確認 (`macos/*.test.mjs`) を1ファイルずつ順に回す。
//
// ビルドはしない。/Applications/WebLAV.app で回す (別のものは環境変数 WEBLAV_APP で指す)。
// 引数でテストファイルを選べる。`tray` のように名前だけなら `macos/tray.test.mjs`
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

if (process.platform !== 'darwin') {
	console.error('[macos-check] macOS で回してください');
	process.exit(1);
}

const e2eDir = path.dirname(fileURLToPath(import.meta.url));
const { APP, HOME, assertGuiSession, assertPermissions, assertScreenUnlocked, watchSystemDialogs } =
	await import('./lib/macos.mjs');
try {
	await assertGuiSession();
	await assertScreenUnlocked();
	await assertPermissions();
	if (!fs.existsSync(APP))
		throw new Error(`${APP} がありません。先に just install-mac で入れてください`);
} catch (error) {
	console.error(`[macos-check] ${error.message}`);
	process.exit(1);
}

const macosDir = path.join(e2eDir, 'macos');
const names = process.argv.slice(2);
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
fs.mkdirSync(failureDir, { recursive: true });
fs.rmSync(dialogLog, { force: true });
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
		const child = spawn(process.execPath, ['--test', '--test-concurrency=1', ...files], {
			cwd: e2eDir,
			stdio: 'inherit'
		});
		child.once('error', () => resolve(1));
		child.once('close', (code) => resolve(code ?? 1));
	});
} finally {
	await stopWatching();
	awake.kill();
	fs.rmSync(HOME, { recursive: true, force: true });
	if (dialogSeen) {
		console.error(
			process.exitCode === 0
				? '[macos-check] 実行中にシステムの確認のダイアログが出ました (e2e/screenshots/macos-failures/system-dialogs.txt)'
				: '[macos-check] 落ちたのは、途中で出たシステムの確認のダイアログのせいかもしれません (e2e/screenshots/macos-failures/system-dialogs.txt)'
		);
	}
}
