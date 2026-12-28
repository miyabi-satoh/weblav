// cargo-retry.mjs を、決めた回数だけ失敗する偽の cargo で確かめる (`just test`)。

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { test } from 'node:test';

const SCRIPT = path.resolve(import.meta.dirname, 'cargo-retry.mjs');
const C1056 = "vswhom.cpp : fatal error C1056: 'a.o' の日時スタンプ フィールドを更新できません";

// 初めの failures 回は message を stderr に出して 101 で終わり、その後は成功する偽の cargo を流す
function run(t, { failures, message, extra = '' }) {
	const dir = mkdtempSync(path.join(tmpdir(), 'cargo-retry-'));
	t.after(() => rmSync(dir, { recursive: true, force: true }));
	const calls = path.join(dir, 'calls');
	const fake = path.join(dir, 'fake.mjs');
	writeFileSync(calls, '');
	writeFileSync(
		fake,
		`import { appendFileSync, readFileSync } from 'node:fs';
appendFileSync(${JSON.stringify(calls)}, process.argv.slice(2).join(' ') + '\\n');
const count = readFileSync(${JSON.stringify(calls)}, 'utf8').trim().split('\\n').length;
console.log('out' + count);
if (count <= ${failures}) { console.error(${JSON.stringify(message)}); process.exitCode = 101; }
${extra}`
	);
	const result = spawnSync(
		process.execPath,
		[SCRIPT, process.execPath, fake, 'build', '--release'],
		{ encoding: 'utf8', timeout: 30_000 }
	);
	return { ...result, calls: readFileSync(calls, 'utf8').trim().split('\n') };
}

test('C1056 で失敗したら、同じ引数でやり直し、成功したら警告を出す', (t) => {
	const result = run(t, { failures: 1, message: C1056 });
	assert.equal(result.status, 0, result.stderr);
	assert.deepEqual(result.calls, ['build --release', 'build --release']);
	assert.match(result.stderr, /⚠ Flaky test: .*1 回やり直して/);
	assert.equal(result.stdout, 'out1\nout2\n');
});

test('C1056 が続けば、2回やり直して cargo の終了コードで終わる', (t) => {
	const result = run(t, { failures: 9, message: C1056 });
	assert.equal(result.status, 101);
	assert.equal(result.calls.length, 3);
	assert.equal(result.stderr.split(C1056).length - 1, 3, result.stderr);
	assert.doesNotMatch(result.stderr, /⚠/);
});

test('ほかの失敗は、やり直さない', (t) => {
	const result = run(t, { failures: 1, message: 'error[E0308]: mismatched types' });
	assert.equal(result.status, 101);
	assert.equal(result.calls.length, 1);
	assert.match(result.stderr, /error\[E0308\]: mismatched types/);
});

test('成功すれば、1回だけ流して警告を出さない', (t) => {
	const result = run(t, { failures: 0, message: '' });
	assert.equal(result.status, 0);
	assert.equal(result.calls.length, 1);
	assert.equal(result.stderr, '');
});

test('stderr を持ったままのプロセスが残っても、cargo が終われば終わる', (t) => {
	const started = Date.now();
	const result = run(t, {
		failures: 0,
		message: '',
		extra: `const { spawn } = await import('node:child_process');
spawn(process.execPath, ['-e', 'setTimeout(() => {}, 15000)'], { stdio: ['ignore', 'ignore', 'inherit'], detached: true }).unref();`
	});
	assert.equal(result.status, 0, result.stderr);
	assert.ok(Date.now() - started < 10_000);
});
