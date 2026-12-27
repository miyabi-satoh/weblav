import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { callWithLimit, SCREEN_STOPPED_CODE } from './macos-call.mjs';
import { jxaRunner } from './macos-jxa-host.mjs';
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
	// 流し直した回の記録も、別の名前で残る
	for (const name of ['failed-2', 'failed-3'])
		await fs.access(path.join(evidence, name, 'test-output.log'));
	await assert.rejects(fs.access(path.join(evidence, 'failed-4')));
});

test('落ちたファイルを流し直して通ると、成功にして、落ちた回の記録と警告を残す', async (t) => {
	const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'weblav-run-flaky-'));
	t.after(() => fs.rm(dir, { recursive: true, force: true }));
	const marker = path.join(dir, 'ran');
	const flaky = path.join(dir, 'flaky.test.mjs');
	await fs.writeFile(
		flaky,
		`import fs from 'node:fs'; import test from 'node:test'; test('1回だけ落ちる', () => { if (fs.existsSync(${JSON.stringify(marker)})) return; fs.writeFileSync(${JSON.stringify(marker)}, ''); throw new Error('first'); });\n`
	);
	const evidence = path.join(dir, 'failures');
	const lines = [];
	t.mock.method(console, 'log', (line) => lines.push(line));
	const code = await runFiles({ files: [flaky], cwd: dir, failureDir: evidence, label: '確認' });
	t.mock.restoreAll();
	assert.equal(code, 0);
	assert.match(lines.at(-1), /^⚠ Flaky test: .*flaky\.test\.mjs/);
	assert.match(await fs.readFile(path.join(evidence, 'flaky', 'test-output.log'), 'utf8'), /first/);
	await assert.rejects(fs.access(path.join(evidence, 'flaky-2')));
});

test('WebLAV が落ちた回と、落ちたかを調べられない回は流し直さない', async (t) => {
	const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'weblav-run-crashed-'));
	t.after(() => fs.rm(dir, { recursive: true, force: true }));
	const files = ['crashed', 'plain', 'unknown'].map((name) => path.join(dir, `${name}.test.mjs`));
	for (const file of files) await fs.writeFile(file, 'process.exit(1);\n');
	const evidence = path.join(dir, 'failures');
	// crashed の1回目で1件増え、plain の間は増えず、unknown では数えられない
	const counts = [1, 1, 1];
	const countCrashes = async () => {
		if (counts.length === 0) throw new Error('読めない');
		return counts.shift();
	};
	const options = { files, cwd: dir, failureDir: evidence, label: '確認', countCrashes };
	assert.equal(await runFiles(options), 1);
	assert.deepEqual((await fs.readdir(evidence)).sort(), [
		'crashed',
		'plain',
		'plain-2',
		'plain-3',
		'unknown'
	]);
});

test('アプリのログに panic が残った回は流し直さない', async (t) => {
	const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'weblav-run-panic-'));
	t.after(() => fs.rm(dir, { recursive: true, force: true }));
	const evidence = path.join(dir, 'failures');
	const file = path.join(dir, 'panic.test.mjs');
	const logs = path.join(evidence, 'panic', 'シナリオ', 'app-logs');
	await fs.writeFile(
		file,
		`import fs from 'node:fs';
fs.mkdirSync(${JSON.stringify(logs)}, { recursive: true });
fs.writeFileSync(${JSON.stringify(path.join(logs, 'weblav.log'))}, 'ERROR a panic occurred');
process.exit(1);
`
	);
	const code = await runFiles({ files: [file], cwd: dir, failureDir: evidence, label: '確認' });
	assert.equal(code, 1);
	assert.deepEqual(await fs.readdir(evidence), ['panic']);
});

test('流し直しても通らないファイルが続いたら、その後のファイルは流し直さない', async (t) => {
	const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'weblav-run-broken-'));
	t.after(() => fs.rm(dir, { recursive: true, force: true }));
	const files = ['a', 'b', 'c', 'd'].map((name) => path.join(dir, `${name}.test.mjs`));
	for (const file of files) await fs.writeFile(file, 'process.exit(1);\n');
	const evidence = path.join(dir, 'failures');
	assert.equal(await runFiles({ files, cwd: dir, failureDir: evidence, label: '確認' }), 1);
	assert.deepEqual((await fs.readdir(evidence)).sort(), [
		'a',
		'a-2',
		'a-3',
		'b',
		'b-2',
		'b-3',
		'c',
		'c-2',
		'c-3',
		'd'
	]);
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

// osascript の代わりに、同じ形でやり取りする Node のプロセスを使う
const FAKE_JXA = `
let buffered = '';
process.stdin.setEncoding('utf8').on('data', (chunk) => {
	buffered += chunk;
	for (let end = buffered.indexOf('\\n'); end >= 0; end = buffered.indexOf('\\n')) {
		const { body, args } = JSON.parse(buffered.slice(0, end));
		buffered = buffered.slice(end + 1);
		const reply = (value) => process.stdout.write(JSON.stringify(value) + '\\n');
		if (body === 'exit') process.exit(3);
		else if (body === 'fail') reply({ error: 'Error: ' + args.why });
		else if (body === 'wait') setTimeout(() => reply({ value: process.pid }), args.ms);
		else reply({ value: args.text ?? process.pid });
	}
});`;
const jxaOptions = (timeout) => ({ timeout, onTimeout: () => new Error('時間切れ') });

test('JXA の台本は同じプロセスで続けて流し、返事を待つ間の呼び出しは別のプロセスで流す', async () => {
	const run = jxaRunner(process.execPath, ['-e', FAKE_JXA]);
	const options = jxaOptions(10_000);
	const first = await run('pid', {}, options);
	assert.equal(await run('pid', {}, options), first);
	assert.equal(await run('text', { text: '日本語\n😀' }, options), '日本語\n😀');
	const waiting = run('wait', { ms: 500 }, options);
	assert.notEqual(await run('pid', {}, options), first);
	assert.equal(await waiting, first);
});

test('JXA の台本の失敗・時間切れ・プロセスの終了は、その呼び出しだけを落とす', async () => {
	const run = jxaRunner(process.execPath, ['-e', FAKE_JXA]);
	const options = jxaOptions(10_000);
	const first = await run('pid', {}, options);
	await assert.rejects(run('fail', { why: '理由' }, options), /理由/);
	assert.equal(await run('pid', {}, options), first);
	await assert.rejects(run('wait', { ms: 60_000 }, jxaOptions(200)), /時間切れ/);
	const second = await run('pid', {}, options);
	assert.notEqual(second, first);
	await assert.rejects(run('exit', {}, options), /code=3/);
	assert.notEqual(await run('pid', {}, options), second);
});

test('JXA のプロセスは、テストのプロセスが終わるのを妨げず、残らない', async () => {
	const script = `
import { jxaRunner } from ${JSON.stringify(new URL('./macos-jxa-host.mjs', import.meta.url).href)};
const run = jxaRunner(process.execPath, ['-e', ${JSON.stringify(FAKE_JXA)}]);
console.log(await run('pid', {}, { timeout: 10_000, onTimeout: () => new Error('時間切れ') }));
`;
	const result = spawnSync(process.execPath, ['--input-type=module', '-e', script], {
		encoding: 'utf8',
		timeout: 20_000
	});
	assert.equal(result.status, 0, result.stderr);
	const pid = Number(result.stdout.trim());
	assert.ok(pid > 0, result.stdout);
	await waitFor(
		() => {
			try {
				process.kill(pid, 0);
				return false;
			} catch (error) {
				return error.code === 'ESRCH';
			}
		},
		Boolean,
		{ label: 'JXA のプロセスが終わる' }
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
