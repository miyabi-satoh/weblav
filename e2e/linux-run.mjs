// Linux の自動の確認 (`linux/*.test.mjs`) を1ファイルずつ順に回す。VM の中で linux-vm-run.mjs が動かす
// (手元のデスクトップでは回さない。ログイン時に起動の .desktop と、ブラウザーの既定を書き換えるため)。
//
// 引数でテストファイルを選べる。`tray` のように名前だけなら `linux/tray.test.mjs`
import os from 'node:os';
import { runFiles } from './lib/run-files.mjs';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

if (process.platform !== 'linux') {
	console.error('[linux-check] Linux で回してください');
	process.exit(1);
}

const e2eDir = path.dirname(fileURLToPath(import.meta.url));

// 共有フォルダーをホームと同じファイルシステムに置き、ユーザーと同じ freedesktop のごみ箱を使う
const tmpDir = path.join(os.homedir(), 'weblav-e2e-tmp');
fs.mkdirSync(tmpDir, { recursive: true });
process.env.TMPDIR = tmpDir;
const { HOME, assertEnvironment, platform } = await import('./lib/linux.mjs');
try {
	await assertEnvironment();
} catch (error) {
	console.error(`[linux-check] ${error.message}`);
	fs.rmSync(tmpDir, { recursive: true, force: true });
	process.exit(1);
}

const linuxDir = path.join(e2eDir, 'linux');
const names = process.argv.slice(2);
const files = (
	names.length > 0
		? names.map((name) => (name.endsWith('.mjs') ? name : `${name}.test.mjs`))
		: fs.readdirSync(linuxDir).filter((name) => name.endsWith('.test.mjs'))
)
	.sort()
	.map((name) => path.join(linuxDir, name));

try {
	process.exitCode = await runFiles({
		files,
		cwd: e2eDir,
		failureDir: path.join(e2eDir, 'failures', 'linux'),
		label: 'linux-check'
	});
} finally {
	try {
		await platform.stopLeftover();
	} finally {
		fs.rmSync(HOME, { recursive: true, force: true });
		fs.rmSync(tmpDir, { recursive: true, force: true });
	}
}
