// `just msix-check` の入口。MSIX を作り、MSIX 版の確認 (`msix/*.test.mjs`) を1ファイルずつ順に回す。
// 手元で流すのは lib/msix-places.mjs の HOST_TESTS だけ。VM_TESTS は msix-vm-run.mjs (`just msix-check-vm`) が VM に写し、
// VM の中でこの入口を `--no-build` で流す。
//
// `just msix` で配る形の MSIX (dist/weblav-v<版>.msix。WACK で見る) を作り、同じ exe から確かめ用のパッケージを
// 2つの版で作る (scripts/msix.mjs の `--e2e`)。`--no-build` を付けると、作らずに前に作ったもので回す (古ければ始めずに止まる)。
// 引数でテストファイルを選べる。`tray` のように名前だけなら `msix/tray.test.mjs`。落ちたテストの材料は `failures/windows/` に残す
// (→ docs/testing.md「OS ごとの確認の作り」)。
//
// 回している間は常用の WebLAV を止める。トレイのアイコンの名前が同じで、確かめ用のものと見分けられないため。
// 終わっても起動し直さない。起動は使う人がする (回している間に窓のフォーカスを奪わないため)。
import { spawn } from 'node:child_process';
import path from 'node:path';
import { assertBuildIsCurrent, finishBuild, startBuild } from './lib/build-freshness.mjs';
import { DAILY_PACKAGE_NAME } from './lib/check-apps.mjs';
import { sleep } from './lib/common.mjs';
import {
	HOST_BUILDS,
	HOST_TESTS,
	VM_TESTS,
	inVm,
	parseCheckArgs,
	testName
} from './lib/msix-places.mjs';
import { runInherited } from './lib/vm-runner.mjs';

if (process.platform !== 'win32') {
	console.error('[msix-check] Windows で回してください');
	process.exit(1);
}

const e2eDir = import.meta.dirname;
const {
	crashEvents,
	assertUnlocked,
	buildTestPackages,
	packagePids,
	readPackage,
	removePackage,
	stopAll,
	cleanUp
} = await import('./lib/windows.mjs');
const { powerShellArgs, stopPowerShell } = await import('./lib/powershell.mjs');
const { runFiles } = await import('./lib/run-files.mjs');

const { build, names } = parseCheckArgs(process.argv.slice(2), () => {
	console.error('使い方: just msix-check [--no-build] [テスト名...]');
	process.exit(2);
});
// 手元では HOST_TESTS だけ、VM の中では VM_TESTS だけを流す (lib/msix-places.mjs)。もう一方のものを選んだら止める
const here = inVm() ? VM_TESTS : HOST_TESTS;
const elsewhere = names.filter((name) => !here.includes(testName(name)));
if (elsewhere.length > 0) {
	const unknown = elsewhere.filter(
		(name) => ![...VM_TESTS, ...HOST_TESTS].includes(testName(name))
	);
	console.error(
		unknown.length > 0
			? `[msix-check] 知らないテストです: ${unknown.join('・')}`
			: inVm()
				? `[msix-check] VM の中で流せるのは ${here.join('・')} です: ${elsewhere.join('・')}`
				: `[msix-check] 手元で流すのは ${here.join('・')} です。${elsewhere.join('・')} は just msix-check-vm <VM> で VM の中で流してください`
	);
	process.exit(2);
}
const msixDir = path.join(e2eDir, 'msix');
// 指定の順によらず、here の順に流す (VM_TESTS の順の理由)。testFiles は名前の順に並べ直すので使わない
const selected = new Set(names.map(testName));
const tests = names.length > 0 ? here.filter((name) => selected.has(name)) : here;
const files = tests.map((name) => path.join(msixDir, `${name}.test.mjs`));

// VM の中には git の作業フォルダーが無いので見ない。VM に写す前に msix-vm-run.mjs が見ている
if (!build && !inVm()) {
	try {
		// 両方を使うときに、両方を作る `just msix-check` (wack) のほうを先に知らせるよう、後ろから見る
		for (const name of tests.toReversed()) await assertBuildIsCurrent(HOST_BUILDS[name]);
	} catch (error) {
		console.error(`[msix-check] ${error.message}`);
		process.exit(1);
	}
}

// 子の終わりを待って後片付けをするため、Ctrl+C では終わらない (同じコンソールのテストのプロセスにも届き、そちらはシナリオの
// 後片付けを流してから止まる)。runFiles が待つ間はそちらの受け手もあるが、後片付けの間の2度目の Ctrl+C でも終わらないよう置く
process.on('SIGINT', () => {});

/** 回している間に画面が消えると、トレイのメニューが出ずに落ちる。終わるまで画面を点けたままにする */
function keepDisplayOn() {
	const child = spawn(
		'powershell',
		powerShellArgs(`Add-Type -Namespace E2E -Name Power -MemberDefinition '[DllImport("kernel32.dll")] public static extern uint SetThreadExecutionState(uint flags);'
# ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
[void][E2E.Power]::SetThreadExecutionState([uint32]2147483651)
[void][Console]::In.ReadLine()`),
		{ stdio: ['pipe', 'ignore', 'inherit'], windowsHide: true }
	);
	return () => child.stdin.end('\n');
}

let code = 1;
let dailyStopped = false;
const release = keepDisplayOn();
try {
	await assertUnlocked();
	if (build) {
		// 作るものごとに印を置く (HOST_BUILDS)。確かめ用のパッケージは `just msix-check-build` と同じものなので、同じ印にする
		const recipes = Object.values(HOST_BUILDS);
		for (const recipe of recipes) await startBuild(recipe);
		code = await runInherited('just', ['msix']);
		if (code === 0) code = await buildTestPackages();
		if (code !== 0) throw new Error('MSIX を作れませんでした');
		for (const recipe of recipes) await finishBuild(recipe);
	}
	const daily = await readPackage(DAILY_PACKAGE_NAME);
	if (daily !== null && (await packagePids(daily)).length > 0) {
		console.log('[msix-check] 常用の WebLAV を止めます (終わっても起動し直しません)');
		// 止める途中で落ちても、一部は止まっているので終わりに知らせる
		dailyStopped = true;
		await stopAll(DAILY_PACKAGE_NAME);
	}
	// 確かめ用の WebLAV は同じパッケージを入れ替えるので、ファイルを並べて回さない (runFiles は1つずつ流す)
	code = await runFiles({
		files,
		cwd: e2eDir,
		failureDir: path.join(e2eDir, 'failures', 'windows'),
		label: 'msix-check',
		crashesSince: async (since) => {
			// OS は、落ちてから少し後にイベントログへ書く
			await sleep(3000);
			const events = await crashEvents(new Date(since).toISOString());
			// 1回落ちると Windows Error Reporting の記録も遅れて残り、Application Hang は落ちた記録でないので、数えない
			return events.filter(({ provider }) => provider === 'Application Error').length;
		}
	});
} catch (error) {
	code = 1;
	console.error(`[msix-check] ${error.message}`);
} finally {
	// 1つが落ちても残りを試し、落ちたら確認が通っていても失敗で終える
	await cleanUp([() => stopAll(), () => removePackage()]).catch((error) => {
		code = code || 1;
		for (const failure of error.errors)
			console.error(`[msix-check] 後片付けが落ちました: ${failure.message}`);
	});
	release();
	await stopPowerShell();
	// 始めに出した知らせは流れて見えなくなるので、終わりにもう一度出す
	if (dailyStopped)
		console.log('[msix-check] 常用の WebLAV は止めたままです。使うときは起動してください');
}
process.exit(code);
