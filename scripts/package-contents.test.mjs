// 配る形 (MSIX・.deb・.app) に入る実行ファイルが、トレイの weblav だけであることを確かめる。
// 開発・テスト用の weblav-cli (`--create-user --admin` で管理者を足せる) を配ると、
// 戻し方を知っているだけで管理者になれてしまうため (→ docs/distribution.md「コンソールの扱い」)。
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { EXES } from './msix.mjs';

test('MSIX に入れる exe はトレイの weblav.exe だけ', () => {
	assert.deepEqual(EXES, ['weblav.exe']);
});

test('.deb に入れる実行ファイルはトレイの weblav だけ', () => {
	// cargo-deb と同じく cargo が読んだ値を使う。Cargo.toml の書き方によらず assets を漏らさないため
	const metadata = JSON.parse(
		execFileSync('cargo', ['metadata', '--format-version', '1', '--no-deps', '--offline'], {
			encoding: 'utf8'
		})
	);
	const assets = metadata.packages.find((p) => p.name === 'weblav')?.metadata?.deb?.assets;
	assert.ok(Array.isArray(assets), 'Cargo.toml の [package.metadata.deb] に assets が無い');
	// 実行ファイルとして入るもの (実行の権限が付くか、usr/bin に置くもの) を、置き場所によらず拾う
	const executables = assets
		.map((asset) => (Array.isArray(asset) ? asset : [asset.source, asset.dest, asset.mode]))
		.filter(
			([, dest, mode]) =>
				(parseInt(String(mode ?? '0'), 8) & 0o111) !== 0 || /^\/?usr\/bin\//.test(dest)
		)
		.map(([source]) => source.replace(/^\.\//, ''));
	assert.deepEqual(executables, ['target/release/weblav']);
});

test(
	'.app の Contents/MacOS に入るのはトレイの weblav だけ',
	{ skip: process.platform !== 'darwin' && 'iconutil は macOS にしかない' },
	async (t) => {
		// 手元の版と配る版は、どちらも assembleApp で組み立てる (→ scripts/mac-app.mjs)。
		// mac-app.mjs は sharp を読むので、macOS のときだけ読む
		const { EXECUTABLE, assembleApp } = await import('./mac-app.mjs');
		const dir = mkdtempSync(join(tmpdir(), 'weblav-package-contents-'));
		t.after(() => rmSync(dir, { recursive: true, force: true }));
		const binary = join(dir, 'weblav');
		writeFileSync(binary, '');
		const appDir = join(dir, 'WebLAV.app');
		await assembleApp({ binary, appDir, version: '1.0.0', build: '1' });
		assert.deepEqual(readdirSync(join(appDir, 'Contents/MacOS')), [EXECUTABLE]);
	}
);
