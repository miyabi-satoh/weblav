import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { callWithLimit, SCREEN_STOPPED_CODE } from './macos-call.mjs';
import { runFiles } from './run-files.mjs';
import { waitFor } from './common.mjs';
import { ICON_GUID, ICON_NAME } from './windows-tray.mjs';

test('ファイルごとの結果と失敗時の出力を残し、失敗の次も実行する', async (t) => {
	const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'weblav-run-files-'));
	t.after(() => fs.rm(dir, { recursive: true, force: true }));
	const failed = path.join(dir, 'failed.test.mjs');
	const passed = path.join(dir, 'passed.test.mjs');
	await fs.writeFile(
		failed,
		"import test from 'node:test'; test('失敗', () => { throw new Error('failure'); });\n"
	);
	await fs.writeFile(passed, "import test from 'node:test'; test('成功', () => {});\n");
	const evidence = path.join(dir, 'failures');
	assert.equal(
		await runFiles({ files: [failed, passed], cwd: dir, failureDir: evidence, label: '確認' }),
		1
	);
	assert.match(
		await fs.readFile(path.join(evidence, 'failed', 'test-output.log'), 'utf8'),
		/failure/
	);
	await assert.rejects(fs.access(path.join(evidence, 'passed')));
});

test('画面が止まった終了コードで終わると、残りのファイルを流さずにそのコードを返す', async (t) => {
	const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'weblav-run-stop-'));
	t.after(() => fs.rm(dir, { recursive: true, force: true }));
	const stopped = path.join(dir, 'a-stopped.test.mjs');
	const next = path.join(dir, 'b-next.test.mjs');
	const marker = path.join(dir, 'next');
	await fs.writeFile(
		stopped,
		`import test from 'node:test'; test('止まる', () => process.exit(${SCREEN_STOPPED_CODE}));\n`
	);
	await fs.writeFile(
		next,
		`import fs from 'node:fs'; fs.writeFileSync(${JSON.stringify(marker)}, 'started');\n`
	);
	const code = await runFiles({
		files: [stopped, next],
		cwd: dir,
		failureDir: path.join(dir, 'failures'),
		label: '確認',
		stopCode: SCREEN_STOPPED_CODE
	});
	assert.equal(code, SCREEN_STOPPED_CODE);
	await assert.rejects(fs.access(marker));
});

test('戻らないコマンドは上限で止め、画面も答えないときだけ確認の全体を終わらせる', async () => {
	const hang = ['-e', 'setTimeout(() => {}, 60_000)'];
	for (const alive of [true, false]) {
		const gaveUp = [];
		await assert.rejects(
			callWithLimit(
				process.execPath,
				hang,
				{ timeout: 200 },
				{ answers: async () => alive, giveUp: (error) => gaveUp.push(error) }
			),
			/200ms たっても戻らない/
		);
		assert.equal(gaveUp.length, alive ? 0 : 1);
	}
});

test('時間切れのほかの失敗では、画面を確かめずにそのまま投げる', async () => {
	await assert.rejects(
		callWithLimit(
			process.execPath,
			['-e', 'process.exit(3)'],
			{},
			{ answers: () => assert.fail('画面を確かめない') }
		),
		{ code: 3 }
	);
});

test('失敗の記録を後片付けの前に残し、失敗した後片付けがあっても残りを実行する', async (t) => {
	const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'weblav-scenario-'));
	t.after(() => fs.rm(dir, { recursive: true, force: true }));
	const fixture = path.join(dir, 'sample.test.mjs');
	const moduleUrl = new URL('./scenario.mjs', import.meta.url).href;
	await fs.writeFile(
		fixture,
		`
import fs from 'node:fs/promises';
import { defineScenarios } from ${JSON.stringify(moduleUrl)};
const events = [];
const platform = {
  async preflight() { events.push('preflight'); },
  async launch() { events.push('launch'); return { pid: 1 }; },
  async stop() { events.push('stop'); await fs.writeFile(${JSON.stringify(path.join(dir, 'events.json'))}, JSON.stringify(events)); },
  async captureEvidence(dir, ctx) { events.push('capture'); await fs.writeFile(dir + '/error.txt', ctx.error.message); }
};
const { scenario } = defineScenarios(platform);
scenario('失敗する', async (ctx) => {
  await ctx.launch();
  ctx.defer(() => { events.push('first'); });
  ctx.defer(() => { events.push('second'); throw new Error('cleanup'); });
  throw new Error('original');
});


`
	);
	const env = { ...process.env, E2E_FAILURE_DIR: path.join(dir, 'failures') };
	delete env.NODE_TEST_CONTEXT;
	const result = spawnSync(process.execPath, ['--test', fixture], {
		encoding: 'utf8',
		env
	});
	assert.equal(result.status, 1);
	assert.match(result.stdout, /original/);
	assert.equal(
		await fs.readFile(path.join(dir, 'failures', 'sample', '失敗する', 'error.txt'), 'utf8'),
		'original'
	);
	assert.deepEqual(JSON.parse(await fs.readFile(path.join(dir, 'events.json'), 'utf8')), [
		'preflight',
		'launch',
		'capture',
		'second',
		'first',
		'stop'
	]);
});

test('中断すると実行中のテストも止まり、次のファイルを起動しない', async (t) => {
	if (process.platform === 'win32') return t.skip('POSIX のプロセスグループを確認する');
	const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'weblav-interrupt-'));
	t.after(() => fs.rm(dir, { recursive: true, force: true }));
	const first = path.join(dir, 'first.test.mjs');
	const second = path.join(dir, 'second.test.mjs');
	const marker = path.join(dir, 'started');
	const nextMarker = path.join(dir, 'next');
	await fs.writeFile(
		first,
		`import test from 'node:test'; import fs from 'node:fs'; test('待つ', async () => { fs.writeFileSync(${JSON.stringify(marker)}, String(process.pid)); await new Promise(resolve => setTimeout(resolve, 60_000)); });`
	);
	await fs.writeFile(
		second,
		`import fs from 'node:fs'; fs.writeFileSync(${JSON.stringify(nextMarker)}, 'started');`
	);
	const host = path.join(dir, 'host.mjs');
	const moduleUrl = new URL('./run-files.mjs', import.meta.url).href;
	await fs.writeFile(
		host,
		`import { runFiles } from ${JSON.stringify(moduleUrl)}; process.exitCode = await runFiles({ files: ${JSON.stringify([first, second])}, cwd: ${JSON.stringify(dir)}, failureDir: ${JSON.stringify(path.join(dir, 'failures'))}, label: 'test' });`
	);
	const env = { ...process.env };
	delete env.NODE_TEST_CONTEXT;
	const child = spawn(process.execPath, [host], { env, stdio: 'ignore' });
	t.after(() => child.kill('SIGKILL'));
	const done = new Promise((resolve) => child.once('close', (code) => resolve(code)));
	const pid = Number(
		await waitFor(() => fs.readFile(marker, 'utf8').catch(() => ''), Boolean, {
			label: 'テストが始まる'
		})
	);
	child.kill('SIGINT');
	assert.equal(await done, 130);
	await assert.rejects(fs.access(nextMarker));
	assert.throws(() => process.kill(pid, 0), { code: 'ESRCH' });
});

test('実行中に止めると、シナリオの後片付けを流してから終わる', async (t) => {
	if (process.platform === 'win32') return t.skip('POSIX の合図を確認する');
	const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'weblav-scenario-stop-'));
	t.after(() => fs.rm(dir, { recursive: true, force: true }));
	const started = path.join(dir, 'started');
	const events = path.join(dir, 'events.json');
	const fixture = path.join(dir, 'stop.test.mjs');
	await fs.writeFile(
		fixture,
		`
import fs from 'node:fs';
import { defineScenarios } from ${JSON.stringify(new URL('./scenario.mjs', import.meta.url).href)};
const events = [];
const save = () => fs.writeFileSync(${JSON.stringify(events)}, JSON.stringify(events));
const platform = {
  async preflight() {},
  async launch() { return { pid: 1 }; },
  async stop() { events.push('stop'); save(); },
  async captureEvidence() {}
};
const { scenario } = defineScenarios(platform);
scenario('待つ', async (ctx) => {
  await ctx.launch();
  ctx.defer(() => { events.push('deferred'); save(); });
  ctx.deferAfterStop(() => { events.push('after stop'); save(); });
  fs.writeFileSync(${JSON.stringify(started)}, 'started');
  await new Promise((resolve) => setTimeout(resolve, 60_000));
});
`
	);
	const env = { ...process.env };
	delete env.NODE_TEST_CONTEXT;
	const child = spawn(process.execPath, ['--test', '--test-isolation=none', fixture], {
		env,
		stdio: 'ignore'
	});
	t.after(() => child.kill('SIGKILL'));
	const done = new Promise((resolve) => child.once('close', (code) => resolve(code)));
	await waitFor(() => fs.readFile(started, 'utf8').catch(() => ''), Boolean, {
		label: 'シナリオが始まる'
	});
	child.kill('SIGINT');
	assert.equal(await done, 130);
	assert.deepEqual(JSON.parse(await fs.readFile(events, 'utf8')), [
		'deferred',
		'stop',
		'after stop'
	]);
});

// Windows のトレイの確認は、アイコンを名前 (ツールチップ。UI Automation の名前) と GUID で探す。アプリの側だけ変えると、
// Windows 10 は GUID で見つけて通るので、Windows 11 で流すまでずれに気づかない
test('Windows のトレイの確認が探すアイコンの名前と GUID が、アプリの値と揃っている', async () => {
	const source = await fs.readFile(new URL('../../src/tray/mod.rs', import.meta.url), 'utf8');
	const tooltip = source.match(/const TRAY_TOOLTIP: &str = "([^"]*)";/)?.[1];
	const guid = source.match(/const TRAY_ICON_GUID: u128 = 0x([0-9a-f_]+);/)?.[1];
	assert.ok(
		tooltip !== undefined && guid !== undefined,
		'src/tray/mod.rs に TRAY_TOOLTIP と TRAY_ICON_GUID が見つかりません'
	);
	assert.equal(ICON_NAME, tooltip);
	assert.equal(ICON_GUID, guid.replaceAll('_', '-'));
});
