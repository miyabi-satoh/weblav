import test from 'node:test';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { cleanUp } from './common.mjs';

const defaultFailureDir = fileURLToPath(new URL('../failures/', import.meta.url));

function callerFile() {
	const original = Error.prepareStackTrace;
	try {
		Error.prepareStackTrace = (_, frames) => frames;
		const frames = new Error().stack;
		const frame = frames.find((entry) => {
			const file = entry.getFileName();
			return file && file !== import.meta.url && !file.endsWith('/scenario.mjs');
		});
		const file = frame?.getFileName();
		return file?.startsWith('file:') ? fileURLToPath(file) : file;
	} finally {
		Error.prepareStackTrace = original;
	}
}

export function defineScenarios(platform) {
	function scenario(title, options, fn) {
		if (typeof options === 'function') [fn, options] = [options, {}];
		const file = callerFile();
		if (!file) throw new Error('シナリオのファイル名を取得できません');
		const base = path.basename(file).replace(/\.test\.mjs$/, '');
		const safeTitle = title.replace(/[\\/\x00-\x1f<>:"|?*]/g, '_').replace(/^\.+$/, '_');
		return test(title, options, async (t) => {
			const apps = [];
			const dirs = [];
			const deferred = [];
			const notes = [];
			const ctx = {
				t,
				running: undefined,
				apps,
				notes,
				async work(name) {
					const safeName = String(name).replace(/[^\w-]/g, '_');
					const dir = await fs.mkdtemp(
						path.join(await fs.realpath(os.tmpdir()), `weblav-e2e-${safeName}-`)
					);
					dirs.push(dir);
					return dir;
				},
				defer(step) {
					deferred.push(step);
				},
				async launch(launchOptions) {
					const running = await platform.launch(launchOptions);
					apps.push(running);
					ctx.running = running;
					return running;
				},
				note(text) {
					notes.push(String(text));
				}
			};
			let failure;
			let captured = false;
			const capture = async (error) => {
				if (captured) return;
				captured = true;
				ctx.error = error;
				const dir = path.join(process.env.E2E_FAILURE_DIR || defaultFailureDir, base, safeTitle);
				try {
					await fs.mkdir(dir, { recursive: true });
					await platform.captureEvidence(dir, ctx);
				} catch (captureError) {
					console.error('失敗時の記録を残せません:', captureError);
				}
			};
			try {
				try {
					ctx.startState = await platform.preflight({ title });
				} catch (error) {
					throw new Error(`事前条件を満たせません: ${error.message}`, { cause: error });
				}
				await fn(ctx);
			} catch (error) {
				failure = error;
				await capture(error);
			} finally {
				try {
					await cleanUp(
						[
							...deferred.reverse(),
							...apps.reverse().map((running) => () => platform.stop(running)),
							...dirs.reverse().map((dir) => () => fs.rm(dir, { recursive: true, force: true }))
						].map((step) => async () => {
							try {
								await step();
							} catch (error) {
								await capture(error);
								throw error;
							}
						})
					);
				} catch (cleanupError) {
					if (!failure) throw cleanupError;
					console.error('後片付けに失敗しました:', cleanupError);
				}
			}
			if (failure) throw failure;
		});
	}
	return { scenario };
}
