// scripts/msix.mjs の引数の組み合わせの確認。パッケージを作る前に止まるので、どの OS でも実行できる。
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { join } from 'node:path';
import test from 'node:test';

for (const args of [
	['--store', '--install'],
	['--e2e', '--revision=1', '--install']
]) {
	test(`${args.join(' ')} は、入れられないので断る`, () => {
		// PATH を空にする。断らずに進んでも、外のコマンドを起動してパッケージを作ったり入れたりしないようにする
		const result = spawnSync(process.execPath, [join(import.meta.dirname, 'msix.mjs'), ...args], {
			encoding: 'utf8',
			env: { ...process.env, PATH: '', Path: '' }
		});
		assert.notEqual(result.status, 0);
		assert.match(result.stderr, /--install は --store・--e2e と一緒に使えません/);
	});
}
