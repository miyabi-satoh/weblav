// 配る形 (MSIX・.deb・.app) に入る実行ファイルが、トレイの weblav だけであることを確かめる。
// 開発・テスト用の weblav-cli (`--create-user --admin` で管理者を足せる) を配ると、
// 戻し方を知っているだけで管理者になれてしまうため (→ docs/distribution.md「コンソールの扱い」)。
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { EXECUTABLE } from './mac-app.mjs';
import { EXES } from './msix.mjs';

test('MSIX に入れる exe はトレイの weblav.exe だけ', () => {
	assert.deepEqual(EXES, ['weblav.exe']);
});

test('.deb に入れるビルドの成果物はトレイの weblav だけ', () => {
	const cargo = readFileSync('Cargo.toml', 'utf8');
	const assets = /\[package\.metadata\.deb\][\s\S]*?\nassets = \[([\s\S]*?)\n\]/.exec(cargo);
	assert.ok(assets, 'Cargo.toml に [package.metadata.deb] の assets が無い');
	const built = [...assets[1].matchAll(/\["(target\/[^"]+)"/g)].map((m) => m[1]);
	assert.deepEqual(built, ['target/release/weblav']);
});

test(
	'.app の Contents/MacOS に入るのはトレイの weblav だけ',
	{ skip: process.platform !== 'darwin' && 'iconutil は macOS にしかない' },
	async (t) => {
		const { assembleApp } = await import('./mac-app.mjs');
		const dir = mkdtempSync(join(tmpdir(), 'weblav-package-contents-'));
		t.after(() => rmSync(dir, { recursive: true, force: true }));
		const binary = join(dir, 'weblav');
		writeFileSync(binary, '');
		const appDir = join(dir, 'WebLAV.app');
		await assembleApp({ binary, appDir, version: '1.0.0', build: '1' });
		assert.deepEqual(readdirSync(join(appDir, 'Contents/MacOS')), [EXECUTABLE]);
	}
);
