// MSIX 版の確認 (`just msix-check-vm`・`just msix-check`) の土台。確かめ用のパッケージ (amiiby.WebLAV.E2E) を入れ、トレイ・ログイン時の起動・
// ファイアウォール・フォルダー選択の窓・ごみ箱を、配る形のまま動かして OS の側で読む (→ e2e/README.md「MSIX 版の確認」)。
//
// 確かめ用のパッケージは、常用の版 (amiiby.WebLAV) と名前と表示名だけが違う (scripts/msix.mjs の `--e2e`)。
// データ・ログイン時の起動・ファイアウォールの規則はパッケージごとに分かれるので、常用の版のものには触れない。
// トレイのアイコンの名前 (ツールチップ) は同じなので、回している間は常用の版を止める (msix-run.mjs)。
import { execFile, spawn } from 'node:child_process';
import fs from 'node:fs/promises';
import path from 'node:path';
import { promisify } from 'node:util';
import { CHECK_PACKAGE_NAME, checkMsixFile } from './check-apps.mjs';
import {
	PORT,
	fileExists,
	evidenceWriter,
	readLogs,
	writeTestConfig,
	readAddrFile,
	waitAddr,
	waitApi,
	sleep,
	waitFor,
	withTimeout
} from './common.mjs';
import {
	DPI_AWARE_MEMBERS,
	killPowerShell,
	powerShellArgs,
	runElevated,
	runPowerShell
} from './powershell.mjs';
import { runInherited } from './vm-runner.mjs';
import { closeTrayOverflow } from './windows-tray.mjs';

export {
	cleanUp,
	entryNames,
	fileExists,
	occupyConfiguredPort,
	PORT,
	relaunch,
	runSql,
	sleep,
	waitFor
} from './common.mjs';

const repoRoot = path.resolve(import.meta.dirname, '..', '..');
/** 共有にするフォルダーと、管理者の PowerShell とやり取りするファイルの置き場 */
const WORK_ROOT = path.join(repoRoot, 'target', 'e2e-msix');

/** installer/msix/AppxManifest.xml の Application の Id と StartupTask の TaskId */
const APPLICATION_ID = 'WebLAV';
const STARTUP_TASK_ID = 'WebLAV';

/** `node scripts/msix.mjs --e2e --revision=<n>` が作る MSIX。更新を確かめるため、版の4つ目だけが違うものを2つ作る */
export function msixPath(revision) {
	return path.join(repoRoot, checkMsixFile(revision));
}
export const OLD_REVISION = 1;
export const NEW_REVISION = 2;

/** 確かめ用のパッケージを、古い版と新しい版の2つ作る。落ちたらそこで止め、その終了コードを返す */
export async function buildTestPackages() {
	for (const revision of [OLD_REVISION, NEW_REVISION]) {
		const code = await runInherited('node', [
			'scripts/msix.mjs',
			'--e2e',
			`--revision=${revision}`
		]);
		if (code !== 0) return code;
	}
	return 0;
}

/**
 * 入っているパッケージ。入っていなければ null
 *
 * @returns {Promise<{ familyName: string, installLocation: string, version: string } | null>}
 */
export async function readPackage(name = CHECK_PACKAGE_NAME) {
	const stdout = await runPowerShell(
		`
$p = Get-AppxPackage -Name $args[0] | Select-Object -First 1
if ($null -eq $p) { return 'null' }
ConvertTo-Json -Compress -InputObject @{ familyName = $p.PackageFamilyName; installLocation = $p.InstallLocation; version = [string]$p.Version }
`,
		[name]
	);
	return JSON.parse(stdout.trim());
}

/** MSIX を入れる。入っている版より新しければ、データを残したまま更新する (動いていれば止める) */
export async function addPackage(msix) {
	const startedAt = new Date().toISOString();
	// 残っていたフォルダー・ファイル・プロセスは、失敗した後には消えていることがあるので、入れる前のものも読んでおく
	const before = await packageDataFiles();
	const processesBefore = before.folders.length > 0 ? startReadingProcesses() : [];
	try {
		await runPowerShell('Add-AppxPackage -Path $args[0] -ForceApplicationShutdown', [msix]);
	} catch (error) {
		// 落ちた記録 (platform.captureEvidence) が、残っていたものを読むのに使う
		error.packageInstall = {
			msix,
			startedAt,
			failedAt: new Date().toISOString(),
			before: { ...before, processes: await processesBefore }
		};
		throw error;
	}
	return readPackage();
}

/**
 * 確かめ用のパッケージごとの場所に残っているフォルダーとファイルと、読めなかったフォルダー。入れ損なったときはパッケージから
 * 場所を引けないので、ファミリー名の頭 (パッケージの名前) で探す。消えかけのフォルダーは読めないことがあるので、1つずつ読む。
 * ファイルが無くても、だれかが作業フォルダーにしているフォルダーが残ると前のデータを消せない (0x80073D05) ので、フォルダーも返す
 */
async function packageDataFiles() {
	const folders = [];
	const files = [];
	const errors = [];
	const walk = async (dir, accept = () => true) => {
		let entries;
		try {
			entries = await fs.readdir(dir, { withFileTypes: true });
		} catch (error) {
			errors.push(`${dir}: ${error.message}`);
			return;
		}
		for (const entry of entries.filter(accept)) {
			const file = path.join(dir, entry.name);
			if (entry.isDirectory()) {
				folders.push(file);
				await walk(file);
			} else files.push(file);
		}
	};
	await walk(path.join(process.env.LOCALAPPDATA, 'Packages'), (entry) =>
		entry.name.startsWith(`${CHECK_PACKAGE_NAME}_`)
	);
	return { folders, files, errors };
}

// WebLAV と WebView2 のプロセス。WebView2 のコマンドラインには、パッケージごとの場所に回される前のパスが出ることがあるので、
// 場所の名前では絞らない
const PROCESSES_SCRIPT = `
$found = @(Get-CimInstance Win32_Process | Where-Object { $_.Name -eq 'msedgewebview2.exe' -or $_.CommandLine -match 'weblav' -or $_.ExecutablePath -match 'weblav' } | ForEach-Object {
    [ordered]@{ pid = $_.ProcessId; parent = $_.ParentProcessId; name = $_.Name; started = $(if ($_.CreationDate) { $_.CreationDate.ToString('o') }); commandLine = $_.CommandLine }
})
ConvertTo-Json -Compress -InputObject $found
`;

/**
 * プロセスの一覧を、入れるのと並べて読み始める。先に読み終えるのを待つと、その間に残っていたプロセスが終わって、
 * 失敗の起き方が変わるため (立ち上げたままの PowerShell は1つずつ流すので、別に起動する)。読めなければ、その理由を返す
 */
function startReadingProcesses() {
	return promisify(execFile)('powershell', powerShellArgs(PROCESSES_SCRIPT), {
		windowsHide: true,
		timeout: 30_000,
		maxBuffer: 16 * 1024 * 1024
	})
		.then(({ stdout }) => JSON.parse(stdout))
		.catch((error) => ({ error: error.message }));
}

/**
 * `files` のうち、だれかが開いているもの (共有なしで開けないもの) と、開いているプロセス。前のデータを消せない (0x80073D05) のは、
 * だれかがファイルを開いているときなので読む。プロセスは再起動マネージャー (Restart Manager) に聞く
 */
async function lockedFiles(files) {
	const stdout = await runPowerShell(
		`
Add-Type @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class E2EFileUsers {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] public struct INFO {
        public int Pid; public uint StartLow; public uint StartHigh;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string App;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string Service;
        public int Type; public uint Status; public uint Session; [MarshalAs(UnmanagedType.Bool)] public bool Restartable;
    }
    [DllImport("rstrtmgr.dll", CharSet = CharSet.Unicode)] static extern int RmStartSession(out uint session, int flags, StringBuilder key);
    [DllImport("rstrtmgr.dll")] static extern int RmEndSession(uint session);
    [DllImport("rstrtmgr.dll", CharSet = CharSet.Unicode)] static extern int RmRegisterResources(uint session, uint files, string[] names, uint apps, IntPtr appList, uint services, IntPtr serviceList);
    [DllImport("rstrtmgr.dll", CharSet = CharSet.Unicode)] static extern int RmGetList(uint session, out uint needed, ref uint count, [In, Out] INFO[] list, out uint reasons);

    static void Check(int code, string name) { if (code != 0) throw new Exception(name + ": " + code); }

    // file を開いているプロセス。1つずつ「番号 名前」
    public static string[] Of(string file) {
        uint session;
        Check(RmStartSession(out session, 0, new StringBuilder(33)), "RmStartSession");
        try {
            Check(RmRegisterResources(session, 1, new[] { file }, 0, IntPtr.Zero, 0, IntPtr.Zero), "RmRegisterResources");
            var list = new INFO[64];
            uint needed, reasons, count = 64;
            Check(RmGetList(session, out needed, ref count, list, out reasons), "RmGetList");
            var users = new List<string>();
            for (int i = 0; i < count; i++) users.Add(list[i].Pid + " " + list[i].App);
            return users.ToArray();
        } finally { RmEndSession(session); }
    }
}
"@
$found = @(foreach ($file in ($args[0] | ConvertFrom-Json)) {
    try { [IO.File]::Open($file, 'Open', 'Read', 'None').Dispose() } catch {
        $entry = [ordered]@{ file = $file; error = $_.Exception.GetBaseException().Message; users = @() }
        try { $entry.users = @([E2EFileUsers]::Of($file)) } catch { $entry.usersError = $_.Exception.GetBaseException().Message }
        $entry
    }
})
ConvertTo-Json -Depth 3 -Compress -InputObject $found
`,
		[JSON.stringify(files)]
	);
	return JSON.parse(stdout);
}

/** 入れ損なったときの、OS の配置のログ。`error` の文言にある番号 (ActivityId) のものを読み、無ければ最後の配置のものを読む */
function packageLog(error) {
	const activity = /ActivityId\]?\s+([0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})/i.exec(
		error.message
	);
	return runPowerShell(
		`
$log = if ($args[0]) { Get-AppxLog -ActivityId $args[0] } else { Get-AppxLog }
$log | ForEach-Object { $_.TimeCreated.ToString('o') + ' ' + $_.Id + ' ' + $_.Message }
`,
		[activity?.[1] ?? '']
	);
}

/**
 * WebLAV が終わった後に残っている WebView2 のプロセスの番号。動いている WebLAV (手元で確かめるときの常用の版) の下のものは入れない。
 * WebView2 は、自分を起動したアプリの exe の名前をコマンドラインに持つ
 */
async function leftoverWebViews() {
	const stdout = await runPowerShell(`
$all = @(Get-CimInstance Win32_Process -Filter "Name = 'msedgewebview2.exe' OR Name = 'weblav.exe'")
$inUse = @($all | Where-Object Name -eq 'weblav.exe' | ForEach-Object { $_.ProcessId })
do {
    $before = $inUse.Count
    $inUse += @($all | Where-Object { $_.ProcessId -notin $inUse -and $_.ParentProcessId -in $inUse } | ForEach-Object { $_.ProcessId })
} while ($inUse.Count -gt $before)
ConvertTo-Json -Compress -InputObject @($all | Where-Object { $_.ProcessId -notin $inUse -and $_.CommandLine -match 'weblav' } | ForEach-Object { $_.ProcessId })
`);
	return JSON.parse(stdout);
}

/** 待っても終わらなかった WebView2 の番号 */
const givenUpWebViews = new Set();

/**
 * 残っている WebView2 が終わるのを待ってから、確かめ用のパッケージを外す。入っていなければ、待つだけで何も外さない。
 *
 * FIX: WebLAV が終わっても、WebView2 のプロセスは少し後まで残り、データのファイルを開いている (混んだ機械では30秒を超えることがある)。
 * その間に外して入れ直すと、Windows が前のデータを消せずに 0x80073D05 で失敗するので、終わるのを待ってから外す。
 * 待っても終わらなければ、警告を出して外すところまで進み (後片付けで、確かめ用のパッケージを PC に残さないため)、
 * そのプロセスは次から待たない (シナリオのたびに待って、VM の確認の時間の上限に届かないようにするため)
 */
export async function removePackage() {
	try {
		const deadline = Date.now() + 60_000;
		for (;;) {
			// 1回読むのに何秒もかかることがあるので、期限を過ぎてから読み始めた値で決める (common.mjs の `waitFor` と同じ)
			const pastDeadline = Date.now() >= deadline;
			const left = (await leftoverWebViews()).filter((pid) => !givenUpWebViews.has(pid));
			if (left.length === 0) break;
			if (pastDeadline) {
				console.warn(`⚠ WebLAV の WebView2 のプロセスが60秒たっても終わらない: ${left.join(', ')}`);
				for (const pid of left) givenUpWebViews.add(pid);
				break;
			}
			await sleep(200);
		}
	} finally {
		await runPowerShell('Get-AppxPackage -Name $args[0] | Remove-AppxPackage', [
			CHECK_PACKAGE_NAME
		]);
	}
}

/** 前のテストが残したものを外してから、今の版を入れる */
async function installFresh() {
	await stopAll();
	await removePackage();
	return addPackage(msixPath(NEW_REVISION));
}

/** パッケージごとの場所 (`%LOCALAPPDATA%\Packages\<ファミリー名>`)。外すとまるごと消える */
export function packageDataDir(pkg) {
	return path.join(process.env.LOCALAPPDATA, 'Packages', pkg.familyName);
}

/**
 * 設定とデータの置き場。`%APPDATA%`・`%LOCALAPPDATA%` に書いたものは、パッケージごとの場所の LocalCache に回される
 * (docs/distribution.md「MSIX (Windows)」の「設定とデータの置き場所」。`ProjectDirs` の amiiby\weblav の下)
 */
export function appDirs(pkg) {
	const cache = path.join(packageDataDir(pkg), 'LocalCache');
	return {
		config: path.join(cache, 'Roaming', 'amiiby', 'weblav', 'config'),
		data: path.join(cache, 'Local', 'amiiby', 'weblav', 'data')
	};
}

/** 回されなかったときに書かれる場所。パッケージの中からは、ここに何もできないはず */
export const UNREDIRECTED_DIRS = [
	path.join(process.env.APPDATA ?? '', 'amiiby', 'weblav'),
	path.join(process.env.LOCALAPPDATA ?? '', 'amiiby', 'weblav')
];

/** パッケージの中の weblav.exe */
export function executable(pkg) {
	return path.join(pkg.installLocation, 'weblav.exe');
}

/** 動いている weblav.exe のうち、`pkg` の中のもののプロセス番号 */
export async function packagePids(pkg) {
	const stdout = await runPowerShell(
		`$exe = $args[0]
ConvertTo-Json -Compress -InputObject @(Get-Process -Name weblav -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe } | ForEach-Object { $_.Id })`,
		[executable(pkg)]
	);
	return JSON.parse(stdout.trim() || '[]');
}

/** スタートメニューから開くのと同じ起動 */
export async function openApp(pkg) {
	await runPowerShell('Start-Process ("shell:AppsFolder\\" + $args[0])', [
		`${pkg.familyName}!${APPLICATION_ID}`
	]);
}

/**
 * 確かめ用の WebLAV を起動し、応答できるまで待つ。`fresh` ならデータを消してから始める。
 * `firstRun` なら、利用者が初めて開くときと同じく、設定ファイルを書かずに起動する (ポートも既定のまま)。
 * 返すのは、動いているもの (パッケージ・プロセス番号・実際のポート・API)
 */
async function launch(
	pkg,
	{ fresh = true, port = PORT, openWindowOnLaunch = false, firstRun = false } = {}
) {
	await stopAll();
	const dirs = appDirs(pkg);
	if (fresh) await fs.rm(dirs.data, { recursive: true, force: true });
	// LocalCache の Local と Roaming は、ふつうは初めて起動したときに OS が作る。入れた直後に外から Roaming の下だけを
	// 作ると、Local が作られず、データが回されずに実際の %LOCALAPPDATA% に書かれた (Windows 11 の実機で確かめた)。両方を作っておく
	await fs.mkdir(path.dirname(path.dirname(path.dirname(dirs.data))), { recursive: true });
	await fs.mkdir(dirs.config, { recursive: true });
	if (!firstRun) await writeTestConfig(dirs.config, port, openWindowOnLaunch);
	await fs.rm(path.join(dirs.data, 'weblav.addr'), { force: true });
	// パッケージに入れない版 (開発中の exe) が前に書いたものと見分けるため、起動の前からあるものを除いて見る
	const existedBefore = new Set();
	for (const dir of UNREDIRECTED_DIRS) if (await fileExists(dir)) existedBefore.add(dir);
	await openApp(pkg);
	const actualPort = await waitAddr(async () => {
		for (const dir of UNREDIRECTED_DIRS)
			if (!existedBefore.has(dir) && (await fileExists(dir)))
				throw new Error(`データがパッケージごとの場所に回されず、${dir} に書かれた`);
		return readAddrFile(dirs.data);
	});
	const [pid] = await waitFor(
		() => packagePids(pkg),
		(pids) => pids.length === 1,
		{ label: '確かめ用の weblav.exe が1つ動く' }
	);
	return waitReady(pkg, pid, actualPort);
}

/** 待ち受けている `port` で API が応えるまで待ち、動いているものを返す */
async function waitReady(pkg, pid, port) {
	const api = await waitApi(port, { database: path.join(appDirs(pkg).data, 'weblav.db') });
	return { pkg, pid, port, api };
}

/** `running` が終わり、起動し直した WebLAV が、同じパッケージの中で応答するまで待つ */
export async function waitRestarted({ pkg, pid: before }) {
	const [pid] = await waitFor(
		() => packagePids(pkg),
		(pids) => pids.length === 1 && pids[0] !== before,
		{ label: '前のプロセスが終わり、新しいプロセスが動く', timeout: 30_000 }
	);
	const port = await waitAddr(() => readAddrFile(appDirs(pkg).data));
	return waitReady(pkg, pid, port);
}

/** 重ねて起動した2つ目が終わり、`running` だけが動いているまで待つ */
export function waitSecondExit(running) {
	return waitFor(
		() => packagePids(running.pkg),
		(pids) => pids.length === 1 && pids[0] === running.pid,
		{ label: '2つ目が終わり、動いているほうは残る' }
	);
}

/** パッケージ `pkg` の weblav.exe が1つも無くなるまで待つ */
export function waitPackageExit(pkg, { timeout } = {}) {
	return waitFor(
		() => packagePids(pkg),
		(pids) => pids.length === 0,
		{ label: '終了', timeout }
	);
}

/** 確かめ用の weblav.exe を全部止め、終わるまで待つ */
export async function stopAll(name = CHECK_PACKAGE_NAME) {
	const pkg = await readPackage(name);
	if (!pkg) return;
	await stopPids(await packagePids(pkg), pkg);
}

async function stopPids(pids, pkg) {
	if (pids.length === 0) return;
	await runPowerShell(
		'foreach ($id in $args) { Stop-Process -Id ([int]$id) -Force -ErrorAction SilentlyContinue }',
		pids.map(String)
	);
	await waitFor(
		() => packagePids(pkg),
		(left) => left.every((pid) => !pids.includes(pid)),
		{ label: 'weblav.exe が終わる' }
	);
}

/** 確かめ用の WebLAV を止める。もう終わっていれば何もしない (番号がほかのプロセスに使い回されていても止めない) */
export async function quit(running) {
	if (!running) return;
	if (!(await packagePids(running.pkg)).includes(running.pid)) return;
	await stopPids([running.pid], running.pkg);
}

/** ログのファイルをつないだもの (起動のたびに増えるので、数えて比べる) */
export function readLog(pkg) {
	return readLogs(path.join(appDirs(pkg).data, 'logs'));
}

// StartupTask の状態は、パッケージのデータの下のレジストリに置かれる。
// 値は Windows.ApplicationModel.StartupTaskState と同じ (0: Disabled、1: DisabledByUser、2: Enabled)
function startupTaskKey(pkg) {
	return `HKCU:\\Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\SystemAppData\\${pkg.familyName}\\${STARTUP_TASK_ID}`;
}

export const STARTUP_TASK_STATE = Object.freeze({ disabled: 0, disabledByUser: 1, enabled: 2 });

/** StartupTask の状態。まだ一度も読み書きされていなければ null */
export async function readStartupTaskState(pkg) {
	const stdout = await runPowerShell(
		`
$item = Get-ItemProperty -LiteralPath $args[0] -ErrorAction SilentlyContinue
if ($null -eq $item -or $null -eq $item.State) { return 'null' }
[string]$item.State
`,
		[startupTaskKey(pkg)]
	);
	return JSON.parse(stdout.trim());
}

/**
 * StartupTask の状態を書き換える。「設定」のスタートアップ アプリで止めた状態 (DisabledByUser) を作るのに使う
 * (State を 1 にすると DisabledByUser として読まれる)
 */
export async function writeStartupTaskState(pkg, state) {
	await runPowerShell(
		`
if (-not (Test-Path -LiteralPath $args[0])) { New-Item -Path $args[0] -Force | Out-Null }
Set-ItemProperty -LiteralPath $args[0] -Name State -Value ([int]$args[1]) -Type DWord
`,
		[startupTaskKey(pkg), String(state)]
	);
}

/** OS の表示言語 (`GetUserDefaultUILanguage`。トレイが文言を決めるのと同じ。→ src/tray/mod.rs の tray_locale) */
export async function uiLanguageId() {
	const stdout = await runPowerShell(`
Add-Type @"
using System.Runtime.InteropServices;
public static class E2ELanguage {
    [DllImport("kernel32.dll")] public static extern ushort GetUserDefaultUILanguage();
}
"@
[string][E2ELanguage]::GetUserDefaultUILanguage()
`);
	return Number(stdout.trim());
}

/** `exe` を指すファイアウォールの規則 (向き・許可か・プロファイル) */
export async function firewallRules(exe) {
	const stdout = await runPowerShell(
		`
# FIX: Windows 10 では、昇格していないと Get-NetFirewallRule・Get-NetFirewallApplicationFilter が「Access is denied」になる
# (VM の win10-22h2 で確かめた)。ファイアウォールの COM の API (HNetCfg.FwPolicy2) は昇格せずに読めるので、こちらで読む。
# 値は Get-NetFirewallRule と同じ文字列に揃える (NET_FW_RULE_DIRECTION・NET_FW_ACTION・NET_FW_PROFILE_TYPE2)
$exe = $args[0]
$rules = @((New-Object -ComObject HNetCfg.FwPolicy2).Rules | Where-Object { $_.ApplicationName -eq $exe } | ForEach-Object {
    $bits = [int]$_.Profiles
    $profiles = @(@{ 1 = 'Domain'; 2 = 'Private'; 4 = 'Public' }.GetEnumerator() | Sort-Object Name | Where-Object { $bits -band $_.Name } | ForEach-Object Value)
    @{ name = $_.Name
       direction = @{ 1 = 'Inbound'; 2 = 'Outbound' }[[int]$_.Direction]
       action = @{ 0 = 'Block'; 1 = 'Allow' }[[int]$_.Action]
       profile = $profiles -join ', '
       enabled = [string]$_.Enabled }
})
ConvertTo-Json -Compress -InputObject $rules
`,
		[exe]
	);
	return JSON.parse(stdout.trim() || '[]');
}

const WINDOW_TYPE = `
Add-Type @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class E2EWindows {
    delegate bool EnumProc(IntPtr hWnd, IntPtr param);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X; public int Y; }
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc callback, IntPtr param);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr hWnd, StringBuilder buffer, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr hWnd, StringBuilder buffer, int max);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(POINT point);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr hWnd, IntPtr after, int x, int y, int width, int height, uint flags);
    [DllImport("user32.dll")] static extern bool IsZoomed(IntPtr hWnd);
    [DllImport("user32.dll", SetLastError = true)] static extern bool SystemParametersInfoW(uint action, uint param, ref RECT rect, uint flags);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr hWnd, uint flags);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
${DPI_AWARE_MEMBERS}

    static string Text(IntPtr hWnd, bool cls) {
        var buffer = new StringBuilder(256);
        if (cls) GetClassNameW(hWnd, buffer, 256); else GetWindowTextW(hWnd, buffer, 256);
        return buffer.ToString();
    }

    // 見えているトップレベルの窓。1行に「ハンドル\\tプロセス番号\\tクラス\\t題」
    public static List<string> Visible() {
        var found = new List<string>();
        EnumWindows((hWnd, param) => {
            if (IsWindowVisible(hWnd)) {
                uint pid;
                GetWindowThreadProcessId(hWnd, out pid);
                found.Add(hWnd.ToInt64() + "\\t" + pid + "\\t" + Text(hWnd, true) + "\\t" + Text(hWnd, false));
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    // 物理ピクセルの場所と大きさに変える。SWP_NOZORDER | SWP_NOACTIVATE
    public static void Place(IntPtr hWnd, int x, int y, int width, int height) {
        BeDpiAware();
        if (!SetWindowPos(hWnd, IntPtr.Zero, x, y, width, height, 0x0014)) throw new Exception("SetWindowPos");
    }

    // 主ディスプレイの作業領域の上端を変え、前の上端を返す。SPI_GETWORKAREA は 0x0030、SPI_SETWORKAREA は 0x002F
    public static int WorkAreaTop(int top) {
        BeDpiAware();
        RECT r = new RECT();
        if (!SystemParametersInfoW(0x0030, 0, ref r, 0)) throw new Exception("SPI_GETWORKAREA");
        int before = r.Top;
        r.Top = top;
        if (!SystemParametersInfoW(0x002F, 0, ref r, 0)) throw new Exception("SPI_SETWORKAREA");
        return before;
    }

    // 「左 上 幅 高さ 最大化しているか」
    public static string Frame(IntPtr hWnd) {
        BeDpiAware();
        RECT r;
        if (!GetWindowRect(hWnd, out r)) throw new Exception("GetWindowRect");
        return r.Left + " " + r.Top + " " + (r.Right - r.Left) + " " + (r.Bottom - r.Top) + " " + (IsZoomed(hWnd) ? 1 : 0);
    }

    // 窓の真ん中に見えているのが、その窓 (か、その中の窓) か。ほかの窓の後ろに隠れていれば偽
    public static bool OnTop(IntPtr hWnd) {
        BeDpiAware();
        RECT r;
        if (!GetWindowRect(hWnd, out r)) return false;
        var center = new POINT { X = (r.Left + r.Right) / 2, Y = (r.Top + r.Bottom) / 2 };
        // GA_ROOT = 2
        return GetAncestor(WindowFromPoint(center), 2) == hWnd;
    }
}
"@
`;

/** 見えているトップレベルの窓の一覧 */
export async function visibleWindows() {
	const stdout = await runPowerShell(
		`${WINDOW_TYPE}\nConvertTo-Json -Compress -InputObject @([E2EWindows]::Visible())`
	);
	return JSON.parse(stdout.trim() || '[]').map((line) => {
		const [hwnd, pid, className, title] = line.split('\t');
		return { hwnd, pid: Number(pid), className, title };
	});
}

/** 窓の真ん中に、その窓が見えているか (ほかの窓より前に出ているか) */
export async function isOnTop(hwnd) {
	const stdout = await runPowerShell(
		`${WINDOW_TYPE}\n[E2EWindows]::OnTop([IntPtr][long]$args[0])`,
		[hwnd]
	);
	return stdout.trim() === 'True';
}

/** 窓の場所と大きさ (物理ピクセル) と、最大化しているか */
export async function windowFrame(hwnd) {
	const stdout = await runPowerShell(
		`${WINDOW_TYPE}\n[E2EWindows]::Frame([IntPtr][long]$args[0])`,
		[hwnd]
	);
	const [x, y, width, height, maximized] = stdout.trim().split(' ').map(Number);
	return { x, y, width, height, maximized: maximized === 1 };
}

/** 作業領域の上端を変え、前の上端を返す。タスクバーが上にあるときと同じく、作業領域が画面の上端から始まらない形にする */
export async function setWorkAreaTop(top) {
	const stdout = await runPowerShell(`${WINDOW_TYPE}\n[E2EWindows]::WorkAreaTop([int]$args[0])`, [
		String(top)
	]);
	return Number(stdout.trim());
}

export async function placeWindow(hwnd, { x, y, width, height }) {
	await runPowerShell(
		`${WINDOW_TYPE}\n[E2EWindows]::Place([IntPtr][long]$args[0], [int]$args[1], [int]$args[2], [int]$args[3], [int]$args[4])`,
		[hwnd, ...[x, y, width, height].map(String)]
	);
}

/** 最大化する (SC_MAXIMIZE) か、元の大きさに戻す (SC_RESTORE) */
export async function maximizeWindow(hwnd, maximized) {
	await runPowerShell(
		`${WINDOW_TYPE}\n[void][E2EWindows]::PostMessageW([IntPtr][long]$args[0], 0x0112, [IntPtr][int]$args[1], [IntPtr]::Zero)`,
		[hwnd, String(maximized ? 0xf030 : 0xf120)]
	);
}

/** 窓に WM_CLOSE を送る */
export async function closeWindow(hwnd) {
	await runPowerShell(
		`${WINDOW_TYPE}\n[void][E2EWindows]::PostMessageW([IntPtr][long]$args[0], 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)`,
		[hwnd]
	);
}

/** `pid` のフォルダー選択の窓 (コモン ダイアログのクラス `#32770`)。出ていなければ null */
async function folderDialog(pid) {
	const windows = await visibleWindows();
	return windows.find((w) => w.pid === pid && w.className === '#32770') ?? null;
}

/** フォルダー選択の窓が出るまで待ち、その窓を返す */
export function waitDialog(running) {
	return waitFor(() => folderDialog(running.pid), Boolean, { label: 'フォルダー選択の窓が出る' });
}

/** WebLAV のウィンドウ */
export async function appWindows(pid) {
	return (await visibleWindows()).filter((w) => w.pid === pid && w.className === 'Window Class');
}

/** WebLAV のウィンドウが `count` 個になるまで待ち、その一覧を返す */
export const waitWindows = (running, count, { label, timeout = 20_000 } = {}) =>
	waitFor(
		() => appWindows(running.pid),
		(windows) => windows.length === count,
		{ label: label ?? `ウィンドウが${count}つになる`, timeout }
	);

/** WebLAV が出した、確かめやお知らせの窓 (MessageBox)。出ていなければ null */
export const messageBox = folderDialog;

/** 確かめの窓に「OK」か「キャンセル」で答える (IDOK は 1、IDCANCEL は 2) */
export async function answerMessage(hwnd, ok) {
	await runPowerShell(
		`${WINDOW_TYPE}\n[void][E2EWindows]::PostMessageW([IntPtr][long]$args[0], 0x0111, [IntPtr][int]$args[1], [IntPtr]::Zero)`,
		[hwnd, ok ? '1' : '2']
	);
}

/**
 * フォルダー選択の窓で、場所の欄に `folder` を入れて「フォルダーの選択」を押す。キーは打たず、窓のメッセージで
 * 欄に値を入れてボタンを押す (欄は 1152、ボタンは IDOK の 1。コモン ダイアログの決まった番号)。
 * 窓が出た直後は欄がまだ無いので、できるまで待つ
 */
export async function chooseInDialog(hwnd, folder) {
	await waitFor(
		async () =>
			(
				await runPowerShell(
					`
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class E2EDialog {
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr dialog, int id);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessageW(IntPtr hWnd, uint msg, IntPtr wParam, string lParam);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
}
"@
$dialog = [IntPtr][long]$args[0]
$edit = [E2EDialog]::GetDlgItem($dialog, 1152)
$ok = [E2EDialog]::GetDlgItem($dialog, 1)
if ($edit -eq [IntPtr]::Zero -or $ok -eq [IntPtr]::Zero) { return 'not-ready' }
# WM_SETTEXT = 0x000C、BM_CLICK = 0x00F5。押すのは PostMessage にして、窓が閉じるまで待たない
[void][E2EDialog]::SendMessageW($edit, 0x000C, [IntPtr]::Zero, $args[1])
[void][E2EDialog]::PostMessageW($ok, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
return 'pressed'
`,
					[hwnd, folder]
				)
			).trim(),
		(result) => result === 'pressed',
		{ label: 'フォルダー選択の窓の場所の欄ができる' }
	);
}

/** 出ているフォルダー選択の窓を閉じる (取り消し)。出ていなければ何もしない */
export async function cancelDialog(pid) {
	const dialog = await folderDialog(pid);
	if (!dialog) return;
	await closeWindow(dialog.hwnd);
	await waitFor(
		() => folderDialog(pid),
		(found) => found === null,
		{ label: 'フォルダー選択の窓が閉じる' }
	);
}

/** ごみ箱の中の名前 (表示の名前。拡張子を隠す設定だと拡張子が付かないので、確かめ用のファイルには拡張子を付けない) */
export async function recycleBinNames() {
	const stdout = await runPowerShell(`
$bin = (New-Object -ComObject Shell.Application).NameSpace(10)
ConvertTo-Json -Compress -InputObject @($bin.Items() | ForEach-Object { $_.Name })
`);
	return JSON.parse(stdout.trim() || '[]');
}

/**
 * ほかのアプリが開いているのと同じに、ファイルを共有なしで開いたままにする。返ってきた `release` で放す。
 * 別の PowerShell のプロセスで開く (立ち上げたままの PowerShell は呼ぶたびにスコープが替わり、開いたままにできない)
 */
export async function holdFileOpen(file) {
	const child = spawn(
		'powershell',
		[
			'-NoProfile',
			'-Command',
			"$f = [IO.File]::Open($env:WEBLAV_E2E_HOLD, 'Open', 'ReadWrite', 'None'); [Console]::Out.WriteLine('held'); [void][Console]::In.ReadLine(); $f.Close()"
		],
		{
			stdio: ['pipe', 'pipe', 'inherit'],
			windowsHide: true,
			env: { ...process.env, WEBLAV_E2E_HOLD: file }
		}
	);
	await new Promise((resolve, reject) => {
		child.stdout.once('data', resolve);
		child.once('error', reject);
		child.once('exit', (code) =>
			reject(new Error(`ファイルを開いたままにできませんでした (code=${code})`))
		);
	});
	return {
		release: () =>
			new Promise((resolve) => {
				child.once('exit', resolve);
				child.stdin.end('\n');
			})
	};
}

/**
 * 共有にするフォルダーを、毎回新しく作る。AppData の下 (`%TEMP%` も) には作らない。パッケージの中から AppData の下に
 * 書いたものはパッケージごとの場所に回され、外から見えないため。アプリを止めた後の後片付けで消す
 */
export async function workDir(ctx, name) {
	await fs.mkdir(WORK_ROOT, { recursive: true });
	const folder = await fs.mkdtemp(path.join(WORK_ROOT, `${name}-`));
	ctx.deferAfterStop(() => fs.rm(folder, { recursive: true, force: true }));
	return folder;
}

/** 共有にするフォルダー (中に `hello`) を作る */
export async function helloFolder(ctx, name) {
	const folder = await workDir(ctx, name);
	await fs.writeFile(path.join(folder, 'hello'), 'hello');
	return folder;
}

/**
 * 共有の登録のパスを、DB で書き換える。止めている間に呼ぶ。登録の口は、今つながるフォルダーしか受け付けないので、
 * 返事をしない NAS の共有を作るのに使う
 */
export async function setRootPath(pkg, rootId, rootPath) {
	const { DatabaseSync } = await import('node:sqlite');
	const db = new DatabaseSync(path.join(appDirs(pkg).data, 'weblav.db'));
	try {
		db.prepare('UPDATE roots SET path = ? WHERE id = ?').run(rootPath, rootId);
	} finally {
		db.close();
	}
}

/**
 * `net use` で張った SMB の共有 (`\\<ホスト>\<共有>`) への接続を切る。
 * UNC で開いただけの接続は `net use` から切れず、接続の一覧 (`Get-SmbConnection`) は管理者でないと読めないので、
 * 確かめの始めに `connectSmb` で張っておく
 */
export async function disconnectSmb(root) {
	await runPowerShell("$ErrorActionPreference = 'Continue'; net use $args[0] /delete /y *> $null", [
		root
	]);
}

/** `net use` で SMB の共有に接続を張る。以後の UNC の読み書きは、この接続を通る */
export async function connectSmb(root) {
	await runPowerShell('net use $args[0] /persistent:no | Out-Null', [root]);
}

/** SMB を止める規則を、外し忘れても外すまでの分。確かめ (NAS が戻るのを待つまで1分半ほど) が終わるより長くする */
const SMB_BLOCK_MINUTES = 3;

/**
 * この PC から共有 `root` (`\\<ホスト>\<共有>`) のホストへの SMB (TCP 445・139) を、ファイアウォールの送信の規則で止める。返ってきた `release` で外す。
 * 規則を足すには管理者の権限が要るので、UAC の確かめの窓を出して、管理者の PowerShell で足して外す。
 * 外し忘れても、管理者の PowerShell が `SMB_BLOCK_MINUTES` 分で外す。
 * 止めると、つなぐのはすぐに失敗する (電源を切った NAS のように、返事を待たされはしない)
 */
export async function blockSmb(root) {
	// 規則の宛先は IP アドレスでしか書けないので、名前 (`\\nas\share`) なら引いておく
	const { lookup } = await import('node:dns/promises');
	const addresses = (await lookup(root.split('\\').filter(Boolean)[0], { all: true }))
		.map((entry) => entry.address)
		.join("','");
	await fs.mkdir(WORK_ROOT, { recursive: true });
	// 前の回の UAC の窓が遅れて押されても、この回の規則・印・記録に混ざらないよう、回ごとに名前を変える
	const run = `${Date.now()}-${process.pid}`;
	const releaseFlag = path.join(WORK_ROOT, `smb-block-${run}.release`);
	const log = path.join(WORK_ROOT, `smb-block-${run}.log`);
	const script = `
$ErrorActionPreference = 'Stop'
$name = 'WebLAV-E2E-SMB-block-${run}'
try {
    New-NetFirewallRule -Name $name -DisplayName $name -Direction Outbound -Action Block -Protocol TCP -RemotePort 445,139 -RemoteAddress @('${addresses}') | Out-Null
    'added' | Out-File -LiteralPath '${log}' -Append -Encoding ascii
    $deadline = (Get-Date).AddMinutes(${SMB_BLOCK_MINUTES})
    while (-not (Test-Path -LiteralPath '${releaseFlag}') -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 300 }
} finally {
    Remove-NetFirewallRule -Name $name -ErrorAction SilentlyContinue
    'removed' | Out-File -LiteralPath '${log}' -Append -Encoding ascii
}
`;
	await runElevated(script);
	const readLogText = () => fs.readFile(log, 'utf8').catch(() => '');
	// 遅れて「はい」が押されても規則を残さないよう、外す印を置いてから投げる
	let started;
	try {
		started = await waitFor(
			readLogText,
			(text) => text.includes('added') || text.includes('removed'),
			{
				label: 'SMB を止める規則が入る (UAC の確かめの窓で「はい」を押す)',
				timeout: 120_000,
				interval: 500
			}
		);
	} catch (error) {
		await fs.writeFile(releaseFlag, '').catch(() => {
			console.warn(
				`[msix-check] SMB を止める規則を外す印を置けませんでした (規則は${SMB_BLOCK_MINUTES}分で外れる)`
			);
		});
		throw error;
	}
	if (!started.includes('added'))
		throw new Error('SMB を止めるファイアウォールの規則を足せませんでした');
	const release = async () => {
		await fs.writeFile(releaseFlag, '');
		await waitFor(readLogText, (text) => text.includes('removed'), {
			label: 'SMB を止める規則が外れる',
			timeout: 30_000,
			interval: 300
		});
		await fs.rm(releaseFlag, { force: true });
		await fs.rm(log, { force: true });
	};
	try {
		await disconnectSmb(root);
	} catch (error) {
		await release();
		throw error;
	}
	return { release };
}

/**
 * ロックの間は前面が LogonUI になり、窓やメニューが前に出ないので、始める前に落とす。
 * 見るのは確認を回すセッションの LogonUI だけにする。RDP でつないでいる間は、コンソールのセッションが
 * ロック画面のまま LogonUI を持つが、確認を回す RDP のセッションはロックされていないため。
 */
export async function assertUnlocked() {
	const locked = (
		await runPowerShell(
			"$session = (Get-Process -Id $PID).SessionId; if (Get-Process -Name LogonUI -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -eq $session }) { 'locked' } else { 'unlocked' }"
		)
	).trim();
	if (locked === 'locked')
		throw new Error('画面がロックされています。ロックを解いてから回してください');
}

// 落ちたときの材料 (窓の一覧と前面の窓・画面) を読む型。座標を実際の画素で読むよう、DPI を見分ける側にしてから読む。
// E2EWindows と同じ名前の型を別の中身で定義し直せないので (powershell.mjs)、別の名前にする
const DESKTOP_TYPE = `
Add-Type @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class E2EDesktop {
    delegate bool EnumProc(IntPtr hWnd, IntPtr param);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc callback, IntPtr param);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr hWnd, StringBuilder buffer, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr hWnd, StringBuilder buffer, int max);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr hWnd);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
${DPI_AWARE_MEMBERS}
    [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr hWnd);
    [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr hWnd, IntPtr dc);
    [DllImport("gdi32.dll")] static extern bool BitBlt(IntPtr dest, int x, int y, int width, int height, IntPtr src, int srcX, int srcY, uint rop);

    // 画面の (x, y) から幅と高さの分を、dest に写す。SRCCOPY | CAPTUREBLT (重ねる窓も写す)
    public static bool CopyScreen(IntPtr dest, int x, int y, int width, int height) {
        var screen = GetDC(IntPtr.Zero);
        try { return BitBlt(dest, 0, 0, width, height, screen, x, y, 0x00CC0020 | 0x40000000); }
        finally { ReleaseDC(IntPtr.Zero, screen); }
    }

    static string Text(IntPtr hWnd, bool cls) {
        var buffer = new StringBuilder(256);
        if (cls) GetClassNameW(hWnd, buffer, 256); else GetWindowTextW(hWnd, buffer, 256);
        return buffer.ToString().Replace("\\t", " ");
    }

    // 見えているトップレベルの窓を、前にあるものから順に。1行に「ハンドル\\tプロセス番号\\tクラス\\t題\\t左\\t上\\t右\\t下\\tしまったか」
    public static List<string> Windows() {
        var found = new List<string>();
        EnumWindows((hWnd, param) => {
            if (IsWindowVisible(hWnd)) {
                uint pid;
                GetWindowThreadProcessId(hWnd, out pid);
                RECT r;
                GetWindowRect(hWnd, out r);
                found.Add(hWnd.ToInt64() + "\\t" + pid + "\\t" + Text(hWnd, true) + "\\t" + Text(hWnd, false) + "\\t" + r.Left + "\\t" + r.Top + "\\t" + r.Right + "\\t" + r.Bottom + "\\t" + (IsIconic(hWnd) ? "1" : "0"));
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static long Foreground() { return GetForegroundWindow().ToInt64(); }
}
"@
[E2EDesktop]::BeDpiAware()
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
`;

/** 見えているトップレベルの窓 (前から順に。プロセスの名前と位置つき)・前面の窓・ディスプレイ */
async function desktopState() {
	const stdout = await runPowerShell(`${DESKTOP_TYPE}
$tab = [string][char]9
$names = @{}
Get-Process | ForEach-Object { $names[[string]$_.Id] = $_.ProcessName }
$windows = @([E2EDesktop]::Windows() | ForEach-Object {
    $f = $_.Split($tab)
    [ordered]@{ hwnd = $f[0]; pid = [int]$f[1]; process = $names[$f[1]]; className = $f[2]; title = $f[3]; rect = [ordered]@{ left = [int]$f[4]; top = [int]$f[5]; right = [int]$f[6]; bottom = [int]$f[7] }; minimized = ($f[8] -eq '1') }
})
$displays = @([System.Windows.Forms.Screen]::AllScreens | ForEach-Object {
    [ordered]@{ name = $_.DeviceName; primary = $_.Primary; bounds = [ordered]@{ x = $_.Bounds.X; y = $_.Bounds.Y; width = $_.Bounds.Width; height = $_.Bounds.Height } }
})
ConvertTo-Json -Depth 5 -Compress -InputObject ([ordered]@{ foreground = [string][E2EDesktop]::Foreground(); windows = $windows; displays = $displays })
`);
	const state = JSON.parse(stdout.trim());
	const foreground = state.windows.find((w) => w.hwnd === state.foreground) ?? null;
	return { at: new Date().toISOString(), ...state, foreground: foreground ?? state.foreground };
}

/**
 * デスクトップ全体 (すべてのディスプレイをつないだ範囲) を PNG に撮る。トレイのメニューのような重ねる窓も写るよう、
 * CAPTUREBLT を付けて写す (.NET Framework の CopyFromScreen は、CAPTUREBLT を組み合わせた値を断るので BitBlt を呼ぶ)
 */
async function captureDesktop(file) {
	await runPowerShell(
		`${DESKTOP_TYPE}
$b = [System.Windows.Forms.SystemInformation]::VirtualScreen
$bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
$g = [System.Drawing.Graphics]::FromImage($bmp)
try {
    $hdc = $g.GetHdc()
    try { $copied = [E2EDesktop]::CopyScreen($hdc, $b.Left, $b.Top, $b.Width, $b.Height) } finally { $g.ReleaseHdc($hdc) }
    if (-not $copied) { throw '画面を写せない (BitBlt が失敗した)' }
    $bmp.Save($args[0], [System.Drawing.Imaging.ImageFormat]::Png)
} finally {
    $g.Dispose()
    $bmp.Dispose()
}
`,
		[file]
	);
}

/** `since` (ISO の時刻) から後に、weblav.exe が落ちたときに OS が残した記録 (アプリケーションのイベントログ) */
export async function crashEvents(since) {
	const stdout = await runPowerShell(
		`
try {
    $found = @(Get-WinEvent -FilterHashtable @{ LogName = 'Application'; ProviderName = @('Application Error', 'Windows Error Reporting', 'Application Hang'); StartTime = [datetime]::Parse($args[0]) } -ErrorAction Stop)
} catch {
    # 1件も無いときもエラーになる
    if ($_.FullyQualifiedErrorId -notlike 'NoMatchingEventsFound*') { throw }
    $found = @()
}
$events = @($found |
    Where-Object { $_.Message -match 'weblav' } |
    ForEach-Object { [ordered]@{ time = $_.TimeCreated.ToString('o'); provider = $_.ProviderName; id = $_.Id; message = $_.Message } })
ConvertTo-Json -Depth 3 -Compress -InputObject $events
`,
		[since]
	);
	return JSON.parse(stdout.trim() || '[]');
}

/**
 * シナリオの枠 (scenario.mjs) が使う、Windows での起動・止め方・材料の取り方 (→ docs/testing.md「OS ごとの確認の作り」)。
 * テストごとに確かめ用のパッケージを入れ直すので、データ・StartupTask の状態・LocalCache も前のテストから引き継がない
 */
export const platform = {
	async preflight() {
		await stopAll();
		await assertUnlocked();
		// 前のテストが「非表示のアイコン」を開いたまま残していると、次のテストのトレイの操作が狂う
		await closeTrayOverflow();
		await removePackage();
		return desktopState();
	},
	/**
	 * `fresh` (既定) なら今の版を入れ直して起動する。`pkg` を渡すと、そのパッケージ (テストが入れた古い版など) を
	 * 新しいデータで起動する。`fresh: false` なら、入っているパッケージをデータを残したまま起動し直す
	 */
	async launch({ fresh = true, pkg, ...options } = {}) {
		if (!pkg) {
			if (fresh) pkg = await installFresh();
			else {
				pkg = await readPackage();
				if (!pkg) throw new Error('起動し直す確かめ用のパッケージが入っていない');
			}
		}
		return launch(pkg, { fresh, ...options });
	},
	stop: quit,
	stopLeftover: () => stopAll(),
	logDirs: ({ apps }) => [...new Set(apps.map(({ pkg }) => path.join(appDirs(pkg).data, 'logs')))],
	async captureEvidence(dir, ctx) {
		// 材料を取る処理が止まると後片付けまで止まるので、待つ長さを区切る。PowerShell の呼び出しは1つずつ順に流すので、
		// 止まったスクリプトが後の呼び出し (後片付けも) を塞がないよう、切れたら立ち上げたままの PowerShell を止める
		const { errors, attempt, json, writeWindows, copyIfExists, writeCommon, report } =
			evidenceWriter(dir, {
				wrap: (action, name) => withTimeout(action(), 30_000, name, killPowerShell)
			});
		// 残っていたプロセスは時間がたつと終わるので、ほかの材料より先に読む
		const install = ctx.error?.packageInstall;
		if (install) {
			// 1つ読めなくても、ほかは残す。プロセスから読む
			const after = { at: new Date().toISOString() };
			after.processes = await attempt('package-install: processes', async () =>
				JSON.parse(await runPowerShell(PROCESSES_SCRIPT))
			);
			Object.assign(after, await attempt('package-install: files', packageDataFiles));
			after.locked = await attempt('package-install: locked', () => lockedFiles(after.files ?? []));
			await attempt('package-install.json', () =>
				json('package-install.json', { ...install, after })
			);
			await attempt('package-install.log', async () =>
				fs.writeFile(path.join(dir, 'package-install.log'), await packageLog(ctx.error))
			);
		}
		// 外したパッケージのログは、データごと消えている
		const pkgs = new Map(ctx.apps.map((app) => [app.pkg.familyName, app.pkg]));
		// 応答する前に落ちた回は、ctx.apps にまだ入っていない
		const installed = await attempt('package', () => readPackage());
		if (installed) pkgs.set(installed.familyName, installed);
		for (const pkg of pkgs.values())
			await attempt('app-logs', () =>
				copyIfExists(path.join(appDirs(pkg).data, 'logs'), 'app-logs')
			);
		await attempt('screen.png', () => captureDesktop(path.join(dir, 'screen.png')));
		await writeWindows(desktopState);
		await attempt('processes.json', async () =>
			json(
				'processes.json',
				await Promise.all(
					ctx.apps.map(async (app) => ({
						pid: app.pid,
						port: app.port,
						version: app.pkg.version,
						alive: (await packagePids(app.pkg)).includes(app.pid)
					}))
				)
			)
		);
		if (ctx.startState?.at)
			await attempt('crashes.json', async () =>
				json('crashes.json', await crashEvents(ctx.startState.at))
			);
		await writeCommon(ctx);
		if (errors.length)
			await fs.writeFile(path.join(dir, 'evidence-error.txt'), errors.join('\n')).catch(() => {});
		report();
	}
};
