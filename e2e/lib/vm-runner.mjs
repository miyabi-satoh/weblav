// VM の中で確認を流す入口が共有する土台 (流し手の場所・記録の置き場)。Hyper-V の入口 (msix-vm-run.mjs・store-vm-run.mjs) は
// runInVm も使う。VM の起動・鍵・チェックポイントへの戻し・ファイルの出し入れは、vm-checks の流し手 (vm.ps1・vm.sh の run) がする。
// VM を起動する処理はここに写さない (鍵とチェックポイントの扱いが写した先でずれるため)。
import { spawn } from 'node:child_process';
import { createWriteStream } from 'node:fs';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { Readable } from 'node:stream';
import { pipeline } from 'node:stream/promises';

const repoRoot = path.resolve(import.meta.dirname, '..', '..');

/** vm-checks の流し手のスクリプト (scripts/<osDir>/<file>)。無ければ投げる */
export async function vmChecksRunner(osDir, file) {
	const home =
		process.env.VM_CHECKS_HOME ?? path.join(os.homedir(), '.claude', 'skills', 'vm-checks');
	const runner = path.join(home, 'scripts', osDir, file);
	await fs.access(runner).catch(() => {
		throw new Error(
			`vm-checks の流し手がありません: ${runner} (VM_CHECKS_HOME で場所を変えられます)`
		);
	});
	return runner;
}

/** `e2e/` の中の、手元で作られて VM に写さないもの (依存・撮った画面・失敗の記録) */
export const LOCAL_ONLY_DIRS = ['node_modules', 'screenshots', 'failures'];

/** Windows の流し手のスクリプト。無ければ投げる */
export const windowsRunner = () => vmChecksRunner('windows', 'vm.ps1');

/** `url` を `file` に落とす。もうあれば何もしない。止まったまま待ち続けないよう、落とし終えるまでを `timeout` ミリ秒で打ち切る */
export async function downloadOnce(url, file, timeout) {
	if (await fs.stat(file).catch(() => null)) return;
	await fs.mkdir(path.dirname(file), { recursive: true });
	console.log(`落とします: ${url}`);
	const response = await fetch(url, { signal: AbortSignal.timeout(timeout) });
	if (!response.ok) throw new Error(`落とせません (${response.status}): ${url}`);
	// 途中で切れたものを、落とし終えたものと取り違えないよう、別の名前で書いてから移す
	try {
		await pipeline(Readable.fromWeb(response.body), createWriteStream(`${file}.part`));
	} catch (error) {
		await fs.rm(`${file}.part`, { force: true });
		throw error;
	}
	await fs.rename(`${file}.part`, file);
}

/** リポジトリで、出力をこちらの端末に流してコマンドを走らせ、終了コードを返す (シグナルで止まったら 1) */
export function runInherited(command, args, options = {}) {
	return new Promise((resolve, reject) => {
		const child = spawn(command, args, { cwd: repoRoot, stdio: 'inherit', ...options });
		child.once('error', reject);
		child.once('exit', (code) => resolve(code ?? 1));
	});
}

/** 記録の置き場。VM と回ごとに分ける (target/<root>/<VM>/<日時>-<label>) */
export async function runOutDir(vm, label, root = 'vm-checks') {
	const stamp = new Date()
		.toLocaleString('sv-SE', { hour12: false })
		.replaceAll(/[-:]/g, '')
		.replace(' ', '-');
	const out = path.join(repoRoot, 'target', root, vm, `${stamp}-${label}`);
	await fs.mkdir(out, { recursive: true });
	return out;
}

/**
 * 流し手で、VM の中のログインしたユーザーの画面 (-Interactive) で `guestScript` を流し、終了コードを返す。
 * `variant` を渡すと、きれいな状態でなく vm-checks の variants のその名前のチェックポイントから流す。
 * VM の中の出力は終わってから持ち帰るので、そのときに流す
 */
export async function runInVm({
	vm,
	guestScript,
	adminScript,
	files = [],
	out,
	minutes,
	guestArgs = [],
	variant
}) {
	const runner = await windowsRunner();
	const args = ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', runner, 'run', vm];
	args.push('-GuestScript', guestScript);
	if (adminScript) args.push('-AdminScript', adminScript);
	if (files.length > 0) args.push('-Files', ...files);
	if (variant) args.push('-Variant', variant);
	args.push('-Interactive', '-Out', out, '-Minutes', String(minutes));
	// -GuestArgs は残りの引数をすべて取るので、最後に書く
	if (guestArgs.length > 0) args.push('-GuestArgs', ...guestArgs);
	const code = await runInherited('pwsh', args);
	const output = await fs.readFile(path.join(out, 'output.txt'), 'utf8').catch(() => null);
	if (output !== null) process.stdout.write(output);
	return code;
}
