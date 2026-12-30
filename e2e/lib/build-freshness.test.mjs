import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { assertBuildIsCurrent, finishBuild, needsRebuild, startBuild } from './build-freshness.mjs';

// 手元の git の設定に左右されず、呼び出し元のリポジトリにも触れないようにする
for (const name of Object.keys(process.env)) if (name.startsWith('GIT_')) delete process.env[name];
process.env.GIT_CONFIG_GLOBAL = '/dev/null'; // Windows でも git がこの名前を読み替える
process.env.GIT_CONFIG_NOSYSTEM = '1';

const RECIPE = 'macos-check-build';
const BEFORE = new Date('2026-01-01T00:00:00Z');
const STARTED = new Date('2026-01-01T01:00:00Z');
const AFTER = new Date('2026-01-01T02:00:00Z');

/** `src/main.rs` を追跡しているリポジトリ。`write` は、更新時刻を決めてファイルを書く */
async function repository(t) {
	const root = await fs.mkdtemp(path.join(os.tmpdir(), 'weblav-build-freshness-'));
	t.after(() => fs.rm(root, { recursive: true, force: true, maxRetries: 5 }));
	const write = async (file, time) => {
		const full = path.join(root, file);
		await fs.mkdir(path.dirname(full), { recursive: true });
		await fs.writeFile(full, file === '.gitignore' ? 'target/\n' : '');
		await fs.utimes(full, time, time);
	};
	await write('.gitignore', BEFORE);
	await write('src/main.rs', BEFORE);
	execFileSync('git', ['init', '--quiet'], { cwd: root });
	execFileSync('git', ['add', '--all'], { cwd: root });
	return { root, write };
}

test('アプリに入るファイルだけを、作り直しが要るものに数える', () => {
	for (const file of [
		'src/main.rs',
		'frontend/src/routes/+page.svelte',
		'frontend/messages/ja.json',
		'docs/manual/ja/02-setup.md',
		'frontend/src/lib/axes-ai-prompt/ja.md',
		'Cargo.lock',
		'installer/msix/AppxManifest.xml',
		'e2e/lib/check-apps.mjs'
	])
		assert.equal(needsRebuild(file), true, file);
	for (const file of [
		'e2e/lib/common.mjs',
		'frontend/e2e/browse.e2e.ts',
		'frontend/src/lib/href.spec.ts',
		'tests/api/main.rs',
		'docs/testing.md',
		'justfile',
		'openapi.json',
		'frontend/src/lib/api/schema.d.ts'
	])
		assert.equal(needsRebuild(file), false, file);
});

/** STARTED に始めたビルド。`during` は、始めてから終わるまでの間に流す */
async function build(root, during = async () => {}) {
	await startBuild(RECIPE, root);
	await fs.utimes(path.join(root, `target/build-stamps/${RECIPE}.started`), STARTED, STARTED);
	await during();
	await finishBuild(RECIPE, root);
}

test('ビルドの後に、アプリに入らないファイルだけを変えたときは通す', async (t) => {
	const { root, write } = await repository(t);
	await build(root);
	await write('e2e/lib/common.mjs', AFTER);
	await assertBuildIsCurrent(RECIPE, root);
});

test('ビルドの途中と後に変えた・足したファイルを知らせて止める', async (t) => {
	const { root, write } = await repository(t);
	await build(root, () => write('src/main.rs', AFTER));
	await assert.rejects(assertBuildIsCurrent(RECIPE, root), /src\/main\.rs が変わっています/);

	await write('src/main.rs', BEFORE);
	await assertBuildIsCurrent(RECIPE, root);
	await write('src/added.rs', BEFORE);
	await assert.rejects(assertBuildIsCurrent(RECIPE, root), /src\/added\.rs が変わっています/);
});

test('ビルドの後に消したファイルと、名前を変えたファイルで止め、作り直せば通す', async (t) => {
	const { root, write } = await repository(t);
	await write('src/old.rs', BEFORE);
	await build(root);
	await fs.rm(path.join(root, 'src/main.rs'));
	await assert.rejects(assertBuildIsCurrent(RECIPE, root), /src\/main\.rs が消えています/);
	await build(root);
	await assertBuildIsCurrent(RECIPE, root);

	await fs.rename(path.join(root, 'src/old.rs'), path.join(root, 'src/new.rs'));
	await assert.rejects(assertBuildIsCurrent(RECIPE, root), /src\/old\.rs が消えています/);
	await build(root);
	await assertBuildIsCurrent(RECIPE, root);
});

test('ビルドが無いか、作り直しの途中で落ちていれば止める', async (t) => {
	const { root } = await repository(t);
	await assert.rejects(assertBuildIsCurrent(RECIPE, root), /記録がありません/);
	await build(root);
	await startBuild(RECIPE, root);
	await assert.rejects(assertBuildIsCurrent(RECIPE, root), /記録がありません/);
});
