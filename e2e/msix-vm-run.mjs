// `just msix-check-vm <VM> [--no-build] [テスト名...]` の入口。MSIX 版の確認のうち、画面・マウス・フォーカスを使うもの
// (lib/msix-places.mjs の VM_TESTS) を、Hyper-V の VM の中で流す (→ e2e/README.md「MSIX 版の確認」)。
//
// VM の起動・鍵・チェックポイントへの戻し・ファイルの出し入れは、vm-checks の流し手 (vm.ps1 run) がする。
// ここでは、確かめ用のパッケージ (scripts/msix.mjs の `--e2e`) を作り、VM に写すもの (e2e/・MSIX・node.exe・試しの署名の
// 公開鍵) を、リポジトリと同じ並びで target/vm-checks/stage-msix/ に置いて渡す。VM の中では、ログインしたユーザーの画面で
// msix-run.mjs を `--no-build` で流す (msix-vm/guest.ps1)。記録は target/vm-checks/<VM>/<日時>-msix-check/ に持ち帰る。
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs/promises';
import path from 'node:path';
import { NEW_REVISION, OLD_REVISION, msixPath } from './lib/windows.mjs';
import { VM_TESTS, testName } from './lib/msix-places.mjs';
import { runInVm, runOutDir, windowsRunner } from './lib/vm-runner.mjs';

const log = (message) => console.log(`[msix-check-vm] ${message}`);
const fail = (message, code = 1) => {
	console.error(`[msix-check-vm] ${message}`);
	process.exit(code);
};

if (process.platform !== 'win32') fail('Windows で回してください');

const e2eDir = import.meta.dirname;
const repoRoot = path.resolve(e2eDir, '..');
// scripts/msix.mjs の TEST_PUBLISHER と揃える
const TEST_PUBLISHER = 'CN=WebLAV Test';

let build = true;
const positional = [];
for (const arg of process.argv.slice(2)) {
	if (arg === '--no-build') build = false;
	else if (arg.startsWith('--'))
		fail('使い方: just msix-check-vm <VM> [--no-build] [テスト名...]', 2);
	else positional.push(arg);
}
const [vm, ...names] = positional;
if (!vm) fail('使い方: just msix-check-vm <VM> [--no-build] [テスト名...]', 2);
const tests = names.length > 0 ? names.map(testName) : VM_TESTS;
const outside = tests.filter((name) => !VM_TESTS.includes(name));
if (outside.length > 0)
	fail(`VM の中で流せるのは ${VM_TESTS.join('・')} です: ${outside.join('・')}`, 2);

// ビルドの前に、流し手があるかを見る
await windowsRunner().catch((error) => fail(error.message));

function run(command, args) {
	return new Promise((resolve, reject) => {
		const child = spawn(command, args, { cwd: repoRoot, stdio: 'inherit' });
		child.once('error', reject);
		child.once('exit', (code) => resolve(code ?? 1));
	});
}

// リポジトリからのパス。VM の中でも同じ並びに置く
const msixFiles = [OLD_REVISION, NEW_REVISION].map((revision) =>
	path.relative(repoRoot, msixPath(revision))
);
if (build) {
	// 配る形の MSIX (dist/) は WACK だけが使うので、ここでは作らない
	if ((await run('just', ['build'])) !== 0) fail('ビルドに失敗しました');
	for (const revision of [OLD_REVISION, NEW_REVISION]) {
		if ((await run('node', ['scripts/msix.mjs', '--e2e', `--revision=${revision}`])) !== 0)
			fail('確かめ用の MSIX を作れませんでした');
	}
}
for (const file of msixFiles) {
	await fs
		.access(path.join(repoRoot, file))
		.catch(() => fail(`ありません: ${file}${build ? '' : ' (--no-build を外して作ってください)'}`));
}

// VM に写すものを、リポジトリと同じ並び (e2e・target) で置く。VM の中の確認は、e2e/ の上をリポジトリとみなして読むため
const stage = path.join(repoRoot, 'target', 'vm-checks', 'stage-msix');
await fs.rm(stage, { recursive: true, force: true });
await fs.cp(e2eDir, path.join(stage, 'e2e'), {
	recursive: true,
	// 手元で作られるもの (失敗の記録・撮った画面) は写さない
	filter: (source) => {
		const rel = path.relative(e2eDir, source).split(path.sep)[0];
		return rel !== 'failures' && rel !== 'screenshots' && rel !== 'node_modules';
	}
});
for (const file of msixFiles) {
	await fs.mkdir(path.join(stage, path.dirname(file)), { recursive: true });
	await fs.copyFile(path.join(repoRoot, file), path.join(stage, file));
}
// VM には Node が無いので、手元の node.exe (1つのファイルで動く) を写す
await fs.mkdir(path.join(stage, 'node'));
await fs.copyFile(process.execPath, path.join(stage, 'node', 'node.exe'));
// 試しの署名の証明書は公開鍵だけを写し、VM の中で LocalMachine\TrustedPeople に入れる (msix-vm/prepare.ps1)
const cer = path.join(stage, 'test-cert.cer');
try {
	execFileSync(
		'powershell',
		[
			'-NoProfile',
			'-Command',
			`$c = Get-ChildItem Cert:\\CurrentUser\\My | Where-Object Subject -eq $env:WEBLAV_PUBLISHER | Sort-Object NotAfter -Descending | Select-Object -First 1
if (-not $c) { exit 3 }
Export-Certificate -Cert $c -FilePath $env:WEBLAV_CER | Out-Null`
		],
		{ env: { ...process.env, WEBLAV_PUBLISHER: TEST_PUBLISHER, WEBLAV_CER: cer }, stdio: 'inherit' }
	);
} catch (error) {
	fail(
		error.status === 3
			? `試しの署名の証明書がありません (${TEST_PUBLISHER})。installer/msix/new-test-cert.ps1 で作ってください`
			: `試しの署名の証明書を書き出せません: ${error.message}`
	);
}

const out = await runOutDir(vm, 'msix-check');
const files = (await fs.readdir(stage)).map((name) => path.join(stage, name));
log(`${vm} で流します: ${tests.join('・')}`);
const code = await runInVm({
	vm,
	guestScript: path.join(e2eDir, 'msix-vm', 'guest.ps1'),
	adminScript: path.join(e2eDir, 'msix-vm', 'prepare.ps1'),
	files,
	out,
	minutes: 90,
	guestArgs: tests
});
log(`記録: ${out}`);
process.exit(code);
