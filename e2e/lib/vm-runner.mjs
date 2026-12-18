// Hyper-V の VM の中で確認を流す入口 (msix-vm-run.mjs・store-vm-run.mjs) の土台。VM の起動・鍵・チェックポイントへの戻し・
// ファイルの出し入れは、vm-checks の流し手 (vm.ps1 run) がする。VM を起動する処理はここに写さない
// (鍵とチェックポイントの扱いが写した先でずれるため)。
import { spawn } from 'node:child_process';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';

const repoRoot = path.resolve(import.meta.dirname, '..', '..');

/** 流し手のスクリプト。無ければ投げる */
export async function windowsRunner() {
	const home =
		process.env.VM_CHECKS_HOME ?? path.join(os.homedir(), '.claude', 'skills', 'vm-checks');
	const runner = path.join(home, 'scripts', 'windows', 'vm.ps1');
	await fs.access(runner).catch(() => {
		throw new Error(
			`vm-checks の流し手がありません: ${runner} (VM_CHECKS_HOME で場所を変えられます)`
		);
	});
	return runner;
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
	const code = await new Promise((resolve, reject) => {
		const child = spawn('pwsh', args, { cwd: repoRoot, stdio: 'inherit' });
		child.once('error', reject);
		child.once('exit', (status) => resolve(status ?? 1));
	});
	const output = await fs.readFile(path.join(out, 'output.txt'), 'utf8').catch(() => null);
	if (output !== null) process.stdout.write(output);
	return code;
}
