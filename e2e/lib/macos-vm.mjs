// macOS の VM の中で流す入口 (macos-vm-run.mjs・macos-capture-run.mjs) の土台。VM の起動・鍵・複製・片付けは、
// vm-checks の流し手 (vm.sh run) がする。流し手は、起こした VM の名前を環境変数で渡して、入口と同じスクリプトを --in-vm で呼ぶ。
import { execFile, spawn, spawnSync } from 'node:child_process';
import { createWriteStream } from 'node:fs';
import fs from 'node:fs/promises';
import path from 'node:path';
import { promisify } from 'node:util';
import { assertBuildIsCurrent } from './build-freshness.mjs';
import { LOCAL_ONLY_DIRS, vmChecksRunner } from './vm-runner.mjs';

const execFileAsync = promisify(execFile);
const repoRoot = path.resolve(import.meta.dirname, '..', '..');
export const VMS = ['macos-27', 'macos-26'];
/** VM の中のホーム。公開の画像の既定のユーザー */
export const GUEST_HOME = '/Users/admin';
/** 確かめ用の写真と動画。VM には ffmpeg が無いので、ホストで作って送る */
const MEDIA = 'target/e2e-media';

/** ホストのコマンドを流し、落ちたら投げる */
function hostRun(command, args, env = {}) {
	const result = spawnSync(command, args, {
		cwd: repoRoot,
		stdio: 'inherit',
		env: { ...process.env, ...env }
	});
	if (result.error) throw result.error;
	if (result.status !== 0) throw new Error(`${command} ${args[0]} が落ちました (${result.status})`);
}

async function makeMedia() {
	const dir = path.join(repoRoot, MEDIA);
	await fs.mkdir(dir, { recursive: true });
	const picture = ['-f', 'lavfi', '-i', 'testsrc=size=320x240:rate=10'];
	for (const [name, args] of [
		['photo.png', [...picture, '-frames:v', '1']],
		[
			'clip.mp4',
			[
				...picture,
				...['-f', 'lavfi', '-i', 'sine=frequency=440', '-t', '30'],
				...['-pix_fmt', 'yuv420p', '-c:v', 'libx264', '-c:a', 'aac']
			]
		]
	]) {
		const file = path.join(dir, name);
		if (await fs.stat(file).catch(() => null)) continue;
		// 途中で止めたときに、書きかけを次の回が使わないよう、別の名前で作ってから置く
		const partial = path.join(dir, `partial-${name}`);
		try {
			await execFileAsync('ffmpeg', ['-v', 'error', '-y', ...args, partial]);
		} catch (error) {
			if (error.code === 'ENOENT')
				throw new Error('ffmpeg がありません。brew install ffmpeg で入れてください');
			throw error;
		}
		await fs.rename(partial, file);
	}
}

/**
 * アプリを `recipe` (just のレシピ) で用意し、テストと一緒に1つの tar に固めてから、VM を起こして `script` を --in-vm で流させる。返すのは終了コード。
 * ビルドを VM より先に済ませるのは、メモリを分け合って両方が遅くなるのを避けるため
 */
export async function runOnHost({ vm, build, recipe, app, staging, minutes, out, script, args }) {
	const runner = await vmChecksRunner('macos', 'vm.sh');
	if (build) {
		hostRun('just', [recipe]);
	} else {
		await assertBuildIsCurrent(recipe);
	}
	await fs.access(path.join(repoRoot, app)).catch(() => {
		throw new Error(`${app} がありません。--no-build を外して作ってください`);
	});
	await makeMedia();
	await fs.mkdir(out, { recursive: true });
	const archive = path.join(out, 'weblav.tar');
	try {
		const excludes = LOCAL_ONLY_DIRS.map((dir) => `--exclude=e2e/${dir}`);
		hostRun('tar', ['-cf', archive, ...excludes, 'e2e', MEDIA, app], { COPYFILE_DISABLE: '1' });
		const child = spawn(
			'bash',
			[
				runner,
				'run',
				vm,
				...(staging ? ['--staging'] : []),
				...['--minutes', String(minutes), '--out', out],
				...['--', process.execPath, script, '--in-vm', archive, ...args]
			],
			{ cwd: repoRoot, stdio: 'inherit' }
		);
		// 中断したら、流し手が VM を片付けるのを待つ。Ctrl-C は流し手にも届いているので、送り直さない
		process.on('SIGINT', () => {});
		process.on('SIGTERM', () => child.kill('SIGTERM'));
		return await new Promise((resolve, reject) => {
			child.on('error', reject);
			child.on('exit', (code) => resolve(code ?? 1));
		});
	} finally {
		// 大きいので記録に残さない
		await fs.rm(archive, { force: true });
	}
}

/**
 * 入口の引数を振り分けて、終了コードを決める。流し手が VM を起こした後の `--in-vm <tar> ...` なら `inVm(tar, 残り)`、
 * それ以外は `onHost(引数)` を流す。落ちたら `label` を添えて知らせる
 */
export async function runEntry(label, { inVm, onHost }) {
	const args = process.argv.slice(2);
	try {
		process.exitCode =
			args[0] === '--in-vm' ? await inVm(args[1], args.slice(2)) : await onHost(args);
	} catch (error) {
		console.error(`[${label}] ${error.message}`);
		process.exitCode = 1;
	}
}

/** 流し手が起こした VM への操作。落ちたら投げる */
export function guest() {
	const { VM_SH, VM_NAME, VM_OUT_DIR } = process.env;
	if (!VM_SH || !VM_NAME || !VM_OUT_DIR)
		throw new Error('--in-vm は vm-checks の流し手 (vm.sh run) から呼びます');
	const vm = (action, ...args) => hostRun('bash', [VM_SH, action, VM_NAME, ...args]);
	return {
		vm,
		/** VM の ~/weblav で bash の `script` を流す。`args` は `$@` */
		sh: (script, ...args) =>
			vm('exec', 'bash', '-c', `set -e; cd ~/weblav; ${script}`, 'bash', ...args),
		/** `sh` と同じ。出力を `file` にも残し、落ちても投げずに終了コードを返す */
		async shLogged(file, script, ...args) {
			const child = spawn(
				'bash',
				[
					VM_SH,
					'exec',
					VM_NAME,
					...['bash', '-c', `set -e; cd ~/weblav; ${script}`, 'bash'],
					...args
				],
				{ stdio: ['ignore', 'pipe', 'pipe'] }
			);
			const record = createWriteStream(path.join(VM_OUT_DIR, file));
			for (const [from, to] of [
				[child.stdout, process.stdout],
				[child.stderr, process.stderr]
			])
				from.on('data', (chunk) => {
					to.write(chunk);
					record.write(chunk);
				});
			const code = await new Promise((resolve, reject) => {
				child.on('error', reject);
				child.on('close', (code) => resolve(code ?? 1));
			});
			record.end();
			return code;
		},
		async unpack(archive, app) {
			vm('put', archive, `${GUEST_HOME}/weblav.tar`);
			vm(
				'exec',
				'bash',
				'-c',
				'mkdir -p ~/weblav && tar -xf ~/weblav.tar -C ~/weblav && rm ~/weblav.tar'
			);
			this.sh('codesign --verify --strict "$1"', app);
		},
		/** VM の `dir` (絶対パス) の中身を、記録の置き場に持ち帰る */
		async fetch(dir) {
			const tar = path.join(VM_OUT_DIR, 'records.tar');
			vm('exec', 'bash', '-c', 'tar -cf ~/records.tar -C "$1" .', 'bash', dir);
			vm('get', `${GUEST_HOME}/records.tar`, tar);
			hostRun('tar', ['-xf', tar, '-C', VM_OUT_DIR]);
			await fs.rm(tar);
		},
		screenshot() {
			try {
				vm('screenshot', path.join(VM_OUT_DIR, 'failure.png'));
			} catch (error) {
				console.error(`画面を撮れませんでした: ${error.message}`);
			}
		}
	};
}
