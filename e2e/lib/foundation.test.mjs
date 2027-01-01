import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import fsSync from 'node:fs';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { callWithLimit, SCREEN_STOPPED_CODE } from './macos-call.mjs';
import { hangRecorder } from './macos-hang.mjs';
import { runFiles } from './run-files.mjs';
import { cleanUp, Unreadable, waitFor } from './common.mjs';
import { ICON_GUID, ICON_NAME } from './windows-tray.mjs';

/** テストが終わると消える一時フォルダー */
async function tempDir(t, prefix) {
	const dir = await fs.mkdtemp(path.join(os.tmpdir(), prefix));
	t.after(() => fs.rm(dir, { recursive: true, force: true }));
	return dir;
}

/** 別に起こす node の環境変数。NODE_TEST_CONTEXT が残ると、起こした先がこのテストの子として動く */
function childEnv(extra = {}) {
	const env = { ...process.env, ...extra };
	delete env.NODE_TEST_CONTEXT;
	return env;
}

test('ファイルごとの結果と失敗時の出力を残し、失敗の次も実行する', async (t) => {
	const dir = await tempDir(t, 'weblav-run-files-');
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
	const dir = await tempDir(t, 'weblav-run-flaky-');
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
	const dir = await tempDir(t, 'weblav-run-crashed-');
	const files = ['crashed', 'plain', 'unknown'].map((name) => path.join(dir, `${name}.test.mjs`));
	for (const file of files) await fs.writeFile(file, 'process.exit(1);\n');
	const evidence = path.join(dir, 'failures');
	// crashed の1回目で1件あり、plain の間は無く、unknown では数えられない
	const counts = [1, 0, 0];
	const crashesSince = async () => {
		if (counts.length === 0) throw new Error('読めない');
		return counts.shift();
	};
	const options = { files, cwd: dir, failureDir: evidence, label: '確認', crashesSince };
	assert.equal(await runFiles(options), 1);
	assert.deepEqual((await fs.readdir(evidence)).sort(), [
		'crashed',
		'plain',
		'plain-2',
		'plain-3',
		'unknown'
	]);
});

test('通ったテストの途中で WebLAV が落ちたら全体を失敗にし、続くファイルのせいにしない', async (t) => {
	const dir = await tempDir(t, 'weblav-run-crashed-passing-');
	const crashedAt = path.join(dir, 'crashed-at');
	const [passing, plain] = ['passing', 'plain'].map((name) => path.join(dir, `${name}.test.mjs`));
	await fs.writeFile(
		passing,
		`import fs from 'node:fs'; import test from 'node:test'; test('通る', () => fs.writeFileSync(${JSON.stringify(crashedAt)}, String(Date.now())));\n`
	);
	await fs.writeFile(plain, 'process.exit(1);\n');
	const crashesSince = async (since) =>
		Number(await fs.readFile(crashedAt, 'utf8')) >= since ? 1 : 0;
	const evidence = path.join(dir, 'failures');
	const options = { cwd: dir, failureDir: evidence, label: '確認', crashesSince };
	assert.equal(await runFiles({ ...options, files: [passing] }), 1);
	assert.deepEqual(await fs.readdir(evidence), []);
	assert.equal(await runFiles({ ...options, files: [passing, plain] }), 1);
	assert.deepEqual((await fs.readdir(evidence)).sort(), ['plain', 'plain-2', 'plain-3']);
});

test('最後に WebLAV が落ちたかを調べられなければ、テストが通っても全体を失敗にする', async (t) => {
	const dir = await tempDir(t, 'weblav-run-crash-unknown-');
	const passing = path.join(dir, 'passing.test.mjs');
	await fs.writeFile(passing, "import test from 'node:test'; test('通る', () => {});\n");
	const errors = [];
	t.mock.method(console, 'error', (line) => errors.push(line));
	const code = await runFiles({
		files: [passing],
		cwd: dir,
		failureDir: path.join(dir, 'failures'),
		label: '確認',
		crashesSince: async () => {
			throw new Error('読めない');
		}
	});
	t.mock.restoreAll();
	assert.equal(code, 1);
	assert.match(errors.at(-1), /落ちていないことを確かめられない/);
});

test('アプリのログに panic が残った回は流し直さない', async (t) => {
	const dir = await tempDir(t, 'weblav-run-panic-');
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

test('通ったシナリオの間にアプリの一部が panic で落ちていたら、ログを残して全体を失敗にする', async (t) => {
	const dir = await tempDir(t, 'weblav-run-panic-passing-');
	const evidence = path.join(dir, 'failures');
	const logs = path.join(dir, 'logs');
	const file = path.join(dir, 'panic.test.mjs');
	await fs.writeFile(
		file,
		`
import fs from 'node:fs/promises';
import { defineScenarios } from ${JSON.stringify(new URL('./scenario.mjs', import.meta.url).href)};
const logs = ${JSON.stringify(logs)};
let launched = 0;
const platform = {
  async preflight() {},
  // 新しいデータでの起動は、前のログを消す
  async launch() {
    await fs.rm(logs, { recursive: true, force: true });
    await fs.mkdir(logs, { recursive: true });
    await fs.writeFile(logs + '/weblav.log', launched++ === 0 ? 'ERROR a panic occurred' : 'INFO started');
    return {};
  },
  async stop() {},
  logDirs: () => [logs],
  async captureEvidence() {}
};
const { scenario } = defineScenarios(platform);
scenario('起動し直す', async (ctx) => { await ctx.launch(); await ctx.launch(); });
`
	);
	const options = { cwd: dir, failureDir: evidence, label: '確認' };
	assert.equal(await runFiles({ ...options, files: [file] }), 1);
	// 通ったので、流し直さない
	assert.deepEqual(await fs.readdir(evidence), ['panic']);
	assert.match(
		await fs.readFile(
			path.join(evidence, 'panic', '起動し直す', 'panic-1', 'app-logs', 'weblav.log'),
			'utf8'
		),
		/a panic occurred/
	);
});

test('飛ばしたテストの数を結果に出し、失敗にはしない', async (t) => {
	const dir = await tempDir(t, 'weblav-run-skipped-');
	const file = path.join(dir, 'skipped.test.mjs');
	await fs.writeFile(
		file,
		"import test from 'node:test'; test('通る', () => {}); test('飛ばす', { skip: '無い' }, () => {});\n"
	);
	const lines = [];
	t.mock.method(console, 'log', (line) => lines.push(line));
	const code = await runFiles({
		files: [file],
		cwd: dir,
		failureDir: path.join(dir, 'failures'),
		label: '確認'
	});
	t.mock.restoreAll();
	assert.equal(code, 0);
	assert.ok(lines.includes(`  成功: ${file} (1 件は飛ばした)`), lines.join('\n'));
	assert.equal(lines.at(-1), '  飛ばしたテスト: 1 件');
});

test('流し直しても通らないファイルが続いたら、その後のファイルは流し直さない', async (t) => {
	const dir = await tempDir(t, 'weblav-run-broken-');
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
	const dir = await tempDir(t, 'weblav-run-stop-');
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

test('入れ子の後片付けで落ちた手順のエラーが、すべて文言に出る', async () => {
	const fail = (message) => () => {
		throw new Error(message);
	};
	await assert.rejects(
		cleanUp([fail('外の手順'), () => cleanUp([fail('中の手順1'), fail('中の手順2')])]),
		(error) => {
			assert.equal(error.errors.length, 3);
			for (const message of ['外の手順', '中の手順1', '中の手順2'])
				assert.ok(error.message.includes(message), error.message);
			return true;
		}
	);
});

test('失敗の記録を後片付けの前に残し、失敗した後片付けがあっても残りを実行する', async (t) => {
	const dir = await tempDir(t, 'weblav-scenario-');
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
	const env = childEnv({ E2E_FAILURE_DIR: path.join(dir, 'failures') });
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
	const dir = await tempDir(t, 'weblav-interrupt-');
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
	const child = spawn(process.execPath, [host], { env: childEnv(), stdio: 'ignore' });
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
	const dir = await tempDir(t, 'weblav-scenario-stop-');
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
	const child = spawn(process.execPath, ['--test', '--test-isolation=none', fixture], {
		env: childEnv(),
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

test('waitFor は、読めなかった間は待ち続け、ほかのエラーはすぐに投げる', async () => {
	let reads = 0;
	const value = await waitFor(
		() => {
			reads += 1;
			if (reads < 3) throw new Unreadable('AXWindows (-25211)');
			return reads;
		},
		Boolean,
		{ interval: 1 }
	);
	assert.equal(value, 3);

	await assert.rejects(
		waitFor(
			() => {
				throw new Unreadable('AXWindows (-25211)');
			},
			Boolean,
			{ label: '待つもの', timeout: 20, interval: 1 }
		),
		/待つもの.*AXWindows \(-25211\)/
	);

	let failures = 0;
	await assert.rejects(
		waitFor(
			() => {
				failures += 1;
				throw new Error('壊れている');
			},
			Boolean,
			{ interval: 1 }
		),
		/壊れている/
	);
	assert.equal(failures, 1);
});

test('応えない間のスタックは、待っても応えなかったときにテストごとに1回だけ取り、写すまで待つ', async (t) => {
	const calls = [];
	const recorder = hangRecorder((pid, dir) => {
		calls.push({ pid, dir });
		t.after(() => fs.rm(dir, { recursive: true, force: true }));
		const write = `setTimeout(() => fs.writeFileSync(process.argv[1] + '/app.txt', 'stack'), 300)`;
		return [process.execPath, ['-e', write, dir]];
	});
	const to = path.join(await tempDir(t, 'weblav-hang-copy-'), 'hang');
	await recorder.copyTo(to);
	recorder.notice(1, 'AX を読めない: AXWindows (-25204, 999ms)');
	recorder.notice(1, 'AX を読めない: AXWindows (-25211, 6000ms)');
	recorder.notice(undefined, 'AX を読めない: AXWindows (-25204, 6000ms)');
	recorder.pause();
	recorder.notice(1, 'AX を読めない: AXExtrasMenuBar (-25204, 6000ms)');
	recorder.resume();
	assert.equal(calls.length, 0);

	recorder.notice(1, 'AX を読めない: AXWindows (-25204, 6000ms)');
	recorder.notice(1, 'AX を読めない: AXWindows (-25204, 6000ms)');
	assert.deepEqual(
		calls.map(({ pid }) => pid),
		[1]
	);
	await recorder.copyTo(to);
	assert.equal(await fs.readFile(path.join(to, 'app.txt'), 'utf8'), 'stack');

	recorder.reset();
	recorder.notice(2, 'AX を読めない: AXWindows (-25204, 6000ms)');
	assert.equal(calls.length, 2);
});

test('応えない間のスタックを取り終えなければ、上限で待つのをやめ、書けた分を写す', async (t) => {
	const recorder = hangRecorder(
		(pid, dir) => {
			t.after(() => fs.rm(dir, { recursive: true, force: true }));
			fsSync.writeFileSync(path.join(dir, 'app.txt'), 'part');
			return [process.execPath, ['-e', 'setTimeout(() => {}, 5000)']];
		},
		{ copyLimit: 100 }
	);
	const to = path.join(await tempDir(t, 'weblav-hang-copy-'), 'hang');
	recorder.notice(1, 'AX を読めない: AXWindows (-25204, 6000ms)');
	await assert.rejects(recorder.copyTo(to), /100ms たっても終わらない/);
	assert.equal(await fs.readFile(path.join(to, 'app.txt'), 'utf8'), 'part');
});

test('応えない間のスタックを取るコマンドが失敗したら、写すときに伝える', async (t) => {
	const recorder = hangRecorder((pid, dir) => {
		t.after(() => fs.rm(dir, { recursive: true, force: true }));
		return [process.execPath, ['-e', 'process.exit(3)']];
	});
	const to = path.join(await tempDir(t, 'weblav-hang-copy-'), 'hang');
	recorder.notice(1, 'AX を読めない: AXWindows (-25204, 6000ms)');
	await assert.rejects(recorder.copyTo(to), /取れない \(3\)/);
	assert.match(await fs.readFile(path.join(to, 'started.txt'), 'utf8'), /AXWindows \(-25204/);
});

test('待ちは、期限の前に読み始めた遅い1回が古い値を返しても、読み直した値で決める', async () => {
	// 1回目は、読み始めた時点の値 (まだ変わっていない) を、期限を過ぎてから返す
	let reads = 0;
	const read = async () => {
		reads += 1;
		if (reads > 1) return true;
		await new Promise((resolve) => setTimeout(resolve, 80));
		return false;
	};
	assert.equal(await waitFor(read, Boolean, { timeout: 40, interval: 5 }), true);
	assert.equal(reads, 2);
});

test('待ちは、期限の後に読み始めても満たされなければ、最後の値と読んだ回数を添えて落とす', async () => {
	await assert.rejects(
		waitFor(async () => false, Boolean, { label: '変わる', timeout: 30, interval: 5 }),
		/^Error: 変わる: 30ms たっても満たされない \(最後の値: false。\d+ms で\d+回読み、最も長い1回は \d+ms\)$/
	);
});
