// 配る形 (MSIX・.deb・.app) に入る実行ファイルが、トレイの weblav だけであることを確かめる。
// 開発・テスト用の weblav-cli (`--create-user --admin` で管理者を足せる) を配ると、
// 戻し方を知っているだけで管理者になれてしまうため (→ docs/distribution.md「コンソールの扱い」)。
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { EXES } from './msix.mjs';

test('MSIX に入れる exe はトレイの weblav.exe だけ', () => {
	assert.deepEqual(EXES, ['weblav.exe']);
});

test('.deb に入れるビルドの成果物はトレイの weblav だけ', () => {
	const cargo = readFileSync('Cargo.toml', 'utf8');
	// 節の中のビルドの成果物 (target/ の下) をすべて拾う。assets の書き方 (配列・表・引用符) によらず漏らさないため
	const section = /^\[package\.metadata\.deb\]\r?$([\s\S]*?)(?=^\[|(?![\s\S]))/m.exec(cargo);
	assert.ok(section, 'Cargo.toml に [package.metadata.deb] が無い');
	const body = section[1].replace(/^\s*#.*$/gm, '');
	const built = [...body.matchAll(/["'](target\/[^"']+)["']/g)].map((m) => m[1]);
	assert.deepEqual(built, ['target/release/weblav']);
});

test(
	'.app の Contents/MacOS に入るのはトレイの weblav だけ',
	{ skip: process.platform !== 'darwin' && 'iconutil は macOS にしかない' },
	async (t) => {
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

// .app の Contents/MacOS に入れるのは assembleApp だけ (上のテストが見る)。呼ぶ側が後から足すと、上のテストでは見えないため
test('.app の Contents/MacOS に書くのは mac-app.mjs だけ', () => {
	const writers = readdirSync('scripts')
		.filter((name) => name.endsWith('.mjs') && !name.endsWith('.test.mjs'))
		.filter((name) =>
			readFileSync(join('scripts', name), 'utf8').match(/Contents['"]?\s*[/,]\s*['"]?MacOS/)
		);
	assert.deepEqual(writers, ['mac-app.mjs']);
});
