import { spawn } from 'node:child_process';
import fs from 'node:fs/promises';
import path from 'node:path';
import { stripVTControlCharacters } from 'node:util';

function signalTree(child, force) {
	if (!child?.pid) return;
	if (process.platform === 'win32') {
		const killer = spawn('taskkill', ['/pid', String(child.pid), '/T', '/F'], { stdio: 'ignore' });
		killer.on('error', () => child.kill());
		killer.on('exit', (code) => {
			if (code !== 0) child.kill();
		});
		return;
	}
	try {
		process.kill(-child.pid, force ? 'SIGKILL' : 'SIGINT');
	} catch (error) {
		if (error.code !== 'ESRCH') console.error('テストを止められません:', error);
	}
}

export async function runFiles({ files, cwd, failureDir, label }) {
	failureDir = path.resolve(failureDir);
	await fs.rm(failureDir, { recursive: true, force: true });
	await fs.mkdir(failureDir, { recursive: true });
	let interrupted = false;
	let child;
	let timer;
	const interrupt = () => {
		if (interrupted) return;
		interrupted = true;
		if (!child) return;
		signalTree(child, false);
		timer = setTimeout(() => signalTree(child, true), 10_000);
	};
	const signals = ['SIGINT', 'SIGTERM', 'SIGHUP'];
	for (const signal of signals) process.on(signal, interrupt);
	const results = [];
	try {
		for (const file of files) {
			if (interrupted) break;
			const name = path.basename(file).replace(/\.test\.mjs$/, '');
			const dir = path.join(failureDir, name);
			await fs.mkdir(dir, { recursive: true });
			if (interrupted) break;
			const chunks = [];
			const env = { ...process.env, E2E_FAILURE_DIR: failureDir };
			delete env.NODE_TEST_CONTEXT;
			const code = await new Promise((resolve) => {
				child = spawn(
					process.execPath,
					['--test', '--test-concurrency=1', '--test-reporter=spec', file],
					{
						cwd,
						detached: process.platform !== 'win32',
						env,
						stdio: ['ignore', 'pipe', 'pipe']
					}
				);
				for (const [stream, destination] of [
					[child.stdout, process.stdout],
					[child.stderr, process.stderr]
				]) {
					stream.on('data', (chunk) => {
						destination.write(chunk);
						chunks.push(chunk);
					});
				}
				child.on('error', (error) => {
					const message = `${error.stack || error}\n`;
					process.stderr.write(message);
					chunks.push(Buffer.from(message));
				});
				child.on('close', (status) => resolve(status ?? 1));
				if (interrupted) interrupt();
			});
			if (interrupted) signalTree(child, true);
			clearTimeout(timer);
			child = undefined;
			const passed = code === 0 && !interrupted;
			results.push({ file, dir, passed });
			if (passed) {
				try {
					await fs.rmdir(dir);
				} catch (error) {
					if (error.code !== 'ENOTEMPTY' && error.code !== 'ENOENT') throw error;
				}
			} else {
				await fs.writeFile(
					path.join(dir, 'test-output.log'),
					stripVTControlCharacters(Buffer.concat(chunks).toString('utf8'))
				);
			}
		}
	} finally {
		clearTimeout(timer);
		for (const signal of signals) process.removeListener(signal, interrupt);
	}
	console.log(`[${label}] 結果:`);
	for (const result of results) {
		console.log(`  ${result.passed ? '成功' : '失敗'}: ${result.file}`);
		if (!result.passed) console.log(`    記録: ${result.dir}`);
	}
	return interrupted ? 130 : results.every((result) => result.passed) ? 0 : 1;
}
