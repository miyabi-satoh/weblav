// MSIX 版の確認 (`just msix-check`) の土台。確かめ用のパッケージ (amiiby.WebLAV.E2E) を入れ、トレイ・ログイン時の起動・
// ファイアウォール・フォルダー選択の窓・ごみ箱を、配る形のまま動かして OS の側で読む (→ e2e/README.md「MSIX 版の確認」)。
//
// 確かめ用のパッケージは、常用の版 (amiiby.WebLAV) と名前と表示名だけが違う (scripts/msix.mjs の `--e2e`)。
// データ・ログイン時の起動・ファイアウォールの規則はパッケージごとに分かれるので、常用の版のものには触れない。
// トレイのアイコンの名前 (ツールチップ) は同じなので、回している間は常用の版を止める (msix-run.mjs)。
import { spawn } from 'node:child_process';
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { Api, waitFor } from './common.mjs';
import { killPowerShell, runPowerShell } from './powershell.mjs';
import { closeTrayOverflow } from './windows-tray.mjs';

export { Api, PASSWORD, assertMissing, cleanUp, entryNames, sleep, waitFor } from './common.mjs';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');

/** scripts/msix.mjs の E2E_NAME と揃える */
export const PACKAGE_NAME = 'amiiby.WebLAV.E2E';
/** 常用の版。回している間は止め、終わったら起動し直す */
export const DAILY_PACKAGE_NAME = 'amiiby.WebLAV';
/** installer/msix/AppxManifest.xml の Application の Id と StartupTask の TaskId */
const APPLICATION_ID = 'WebLAV';
const STARTUP_TASK_ID = 'WebLAV';
/** 常用のもの (既定 8370) とぶつからない番号 */
export const PORT = 18370;

/** `node scripts/msix.mjs --e2e --revision=<n>` が作る MSIX。更新を確かめるため、版の4つ目だけが違うものを2つ作る */
export function msixPath(revision) {
	return path.join(repoRoot, 'target', 'msix-e2e', `weblav-e2e-${revision}.msix`);
}
export const OLD_REVISION = 1;
export const NEW_REVISION = 2;

/**
 * 入っているパッケージ。入っていなければ null
 *
 * @returns {Promise<{ familyName: string, installLocation: string, version: string } | null>}
 */
export async function readPackage(name = PACKAGE_NAME) {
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
	await runPowerShell('Add-AppxPackage -Path $args[0] -ForceApplicationShutdown', [msix]);
	return readPackage();
}

/** 確かめ用のパッケージを外す。入っていなければ何もしない */
export async function removePackage() {
	await runPowerShell('Get-AppxPackage -Name $args[0] | Remove-AppxPackage', [PACKAGE_NAME]);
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
 * 返すのは、動いているもの (パッケージ・プロセス番号・実際のポート・API)
 */
export async function launch(pkg, { fresh = true, port = PORT } = {}) {
	await stopAll();
	const dirs = appDirs(pkg);
	if (fresh) await fs.rm(dirs.data, { recursive: true, force: true });
	// LocalCache の Local と Roaming は、ふつうは初めて起動したときに OS が作る。入れた直後に外から Roaming の下だけを
	// 作ると、Local が作られず、データが回されずに実際の %LOCALAPPDATA% に書かれた (Windows 11 の実機で確かめた)。両方を作っておく
	await fs.mkdir(path.dirname(path.dirname(path.dirname(dirs.data))), { recursive: true });
	await fs.mkdir(dirs.config, { recursive: true });
	await fs.writeFile(
		path.join(dirs.config, 'config.toml'),
		`[server]\nport = ${port}\n\n[tray]\nopen_setup_on_launch = false\n`
	);
	await fs.rm(path.join(dirs.data, 'weblav.addr'), { force: true });
	// パッケージに入れない版 (開発中の exe) が前に書いたものと見分けるため、起動の前からあるものを除いて見る
	const existedBefore = new Set();
	for (const dir of UNREDIRECTED_DIRS)
		if (await fs.stat(dir).catch(() => null)) existedBefore.add(dir);
	await openApp(pkg);
	const addr = await waitFor(
		async () => {
			for (const dir of UNREDIRECTED_DIRS)
				if (!existedBefore.has(dir) && (await fs.stat(dir).catch(() => null)))
					throw new Error(`データがパッケージごとの場所に回されず、${dir} に書かれた`);
			return fs.readFile(path.join(dirs.data, 'weblav.addr'), 'utf8').catch(() => null);
		},
		(text) => text !== null && text.includes(':'),
		{ label: 'WebLAV が起動してアドレスを書く', timeout: 30_000 }
	);
	const actualPort = Number(addr.trim().split(':').pop());
	const [pid] = await waitFor(
		() => packagePids(pkg),
		(pids) => pids.length === 1,
		{ label: '確かめ用の weblav.exe が1つ動く' }
	);
	const api = new Api(actualPort);
	await waitFor(
		() => api.status('GET', '/setup/status').catch(() => 0),
		(code) => code > 0,
		{ label: 'API が応える' }
	);
	return { pkg, pid, port: actualPort, api };
}

/** 確かめ用の weblav.exe を全部止め、終わるまで待つ */
export async function stopAll(name = PACKAGE_NAME) {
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
export async function readLog(pkg) {
	const dir = path.join(appDirs(pkg).data, 'logs');
	try {
		const names = await fs.readdir(dir);
		const texts = await Promise.all(names.map((name) => fs.readFile(path.join(dir, name), 'utf8')));
		return texts.join('');
	} catch {
		return '';
	}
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
$rules = @(Get-NetFirewallApplicationFilter -Program $args[0] -ErrorAction SilentlyContinue | Get-NetFirewallRule | ForEach-Object {
    @{ name = $_.Name; direction = [string]$_.Direction; action = [string]$_.Action; profile = [string]$_.Profile; enabled = [string]$_.Enabled }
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
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr hWnd, uint flags);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] static extern bool SetProcessDPIAware();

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

    // 窓の真ん中に見えているのが、その窓 (か、その中の窓) か。ほかの窓の後ろに隠れていれば偽
    public static bool OnTop(IntPtr hWnd) {
        if (!SetProcessDpiAwarenessContext(new IntPtr(-4))) SetProcessDPIAware();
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

/** 窓に WM_CLOSE を送る */
export async function closeWindow(hwnd) {
	await runPowerShell(
		`${WINDOW_TYPE}\n[void][E2EWindows]::PostMessageW([IntPtr][long]$args[0], 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)`,
		[hwnd]
	);
}

/** `pid` のフォルダー選択の窓 (コモン ダイアログのクラス `#32770`)。出ていなければ null */
export async function folderDialog(pid) {
	const windows = await visibleWindows();
	return windows.find((w) => w.pid === pid && w.className === '#32770') ?? null;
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

/**
 * フォルダー選択の窓で `folder` を選んで共有に足す。返すのは足した共有。
 * 窓を出させる要求は窓が閉じるまで返らないので、待つ間に窓を操作する
 */
export async function pickAndAddRoot(running, folder) {
	const picked = running.api.pick();
	const dialog = await waitFor(() => folderDialog(running.pid), Boolean, {
		label: 'フォルダー選択の窓が出る'
	});
	await chooseInDialog(dialog.hwnd, folder);
	const chosen = await picked;
	return running.api.addRoot(chosen);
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

/** 待ち受けているだけのサーバーで、ポートを先に取る */
export function occupyPort(port) {
	return new Promise((resolve, reject) => {
		const child = spawn(process.execPath, [
			'-e',
			`require('node:net').createServer().listen(${port}, '0.0.0.0', () => console.log('ready'))`
		]);
		child.stdout.once('data', () => resolve(child));
		child.once('error', reject);
		child.once('exit', (code) =>
			reject(new Error(`ポート ${port} を先に取れませんでした (code=${code})`))
		);
	});
}

/**
 * 共有にするフォルダーを、毎回新しく作る。AppData の下 (`%TEMP%` も) には作らない。パッケージの中から AppData の下に
 * 書いたものはパッケージごとの場所に回され、外から見えないため
 */
export async function workDir(name) {
	const base = path.join(repoRoot, 'target', 'e2e-msix');
	await fs.mkdir(base, { recursive: true });
	return fs.mkdtemp(path.join(base, `${name}-`));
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

const recordDir = path.join(repoRoot, 'target', 'e2e-msix');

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
	await fs.mkdir(recordDir, { recursive: true });
	// 前の回の UAC の窓が遅れて押されても、この回の規則・印・記録に混ざらないよう、回ごとに名前を変える
	const run = `${Date.now()}-${process.pid}`;
	const releaseFlag = path.join(recordDir, `smb-block-${run}.release`);
	const log = path.join(recordDir, `smb-block-${run}.log`);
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
	await runPowerShell(
		`
$encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($args[0]))
Start-Process -FilePath powershell -ArgumentList @('-NoProfile', '-EncodedCommand', $encoded) -Verb RunAs -WindowStyle Hidden
`,
		[script]
	);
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
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr hWnd);
    [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr hWnd, IntPtr dc);
    [DllImport("gdi32.dll")] static extern bool BitBlt(IntPtr dest, int x, int y, int width, int height, IntPtr src, int srcX, int srcY, uint rop);

    // 画面の (x, y) から幅と高さの分を、dest に写す。SRCCOPY | CAPTUREBLT (重ねる窓も写す)
    public static bool CopyScreen(IntPtr dest, int x, int y, int width, int height) {
        var screen = GetDC(IntPtr.Zero);
        try { return BitBlt(dest, 0, 0, width, height, screen, x, y, 0x00CC0020 | 0x40000000); }
        finally { ReleaseDC(IntPtr.Zero, screen); }
    }

    public static void DpiAware() {
        // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = -4。すでに決まっていれば偽を返すだけ
        if (!SetProcessDpiAwarenessContext(new IntPtr(-4))) SetProcessDPIAware();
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
[E2EDesktop]::DpiAware()
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
`;

/** 見えているトップレベルの窓 (前から順に。プロセスの名前と位置つき)・前面の窓・ディスプレイ */
export async function desktopState() {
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
export async function captureDesktop(file) {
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
async function crashEvents(since) {
	const stdout = await runPowerShell(
		`
$events = @(Get-WinEvent -FilterHashtable @{ LogName = 'Application'; ProviderName = @('Application Error', 'Windows Error Reporting', 'Application Hang'); StartTime = [datetime]::Parse($args[0]) } -ErrorAction SilentlyContinue |
    Where-Object { $_.Message -match 'weblav' } |
    ForEach-Object { [ordered]@{ time = $_.TimeCreated.ToString('o'); provider = $_.ProviderName; id = $_.Id; message = $_.Message } })
ConvertTo-Json -Depth 3 -Compress -InputObject $events
`,
		[since]
	);
	return JSON.parse(stdout.trim() || '[]');
}

/**
 * 材料を取る処理が止まると後片付けまで止まるので、待つ長さを区切る。PowerShell の呼び出しは1つずつ順に流すので、
 * 止まったスクリプトが後の呼び出し (後片付けも) を塞がないよう、切れたら立ち上げたままの PowerShell を止める
 */
function withTimeout(promise, ms, label) {
	let timer;
	return Promise.race([
		promise,
		new Promise((_, reject) => {
			timer = setTimeout(() => {
				killPowerShell();
				reject(new Error(`${label}: ${ms}ms で終わらない`));
			}, ms);
		})
	]).finally(() => clearTimeout(timer));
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
	async launch({ fresh = true, pkg, port } = {}) {
		if (!pkg) {
			if (fresh) pkg = await installFresh();
			else {
				pkg = await readPackage();
				if (!pkg) throw new Error('起動し直す確かめ用のパッケージが入っていない');
			}
		}
		return launch(pkg, { fresh, ...(port === undefined ? {} : { port }) });
	},
	stop: quit,
	stopLeftover: () => stopAll(),
	async captureEvidence(dir, ctx) {
		const errors = [];
		const attempt = async (name, action) => {
			try {
				return await withTimeout(action(), 30_000, name);
			} catch (error) {
				errors.push(`${name}: ${error.stack || error}`);
				return null;
			}
		};
		const json = (name, value) =>
			fs.writeFile(path.join(dir, name), `${JSON.stringify(value, null, 2)}\n`);
		// 起動する前に落ちたときは、ログがまだ無い。外したパッケージのログは、データごと消えている
		const pkgs = new Map(ctx.apps.map((app) => [app.pkg.familyName, app.pkg]));
		for (const pkg of pkgs.values())
			await attempt('app-logs', () =>
				fs
					.cp(path.join(appDirs(pkg).data, 'logs'), path.join(dir, 'app-logs'), {
						recursive: true
					})
					.catch((error) => {
						if (error.code !== 'ENOENT') throw error;
					})
			);
		await attempt('screen.png', () => captureDesktop(path.join(dir, 'screen.png')));
		const state = await attempt('windows', desktopState);
		await attempt('windows.json', () => json('windows.json', state ?? { error: errors.at(-1) }));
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
		await attempt('start-state.json', () => json('start-state.json', ctx.startState ?? null));
		await attempt('notes.txt', () =>
			fs.writeFile(path.join(dir, 'notes.txt'), ctx.notes.join('\n'))
		);
		await attempt('error.txt', () =>
			fs.writeFile(path.join(dir, 'error.txt'), String(ctx.error?.stack || ctx.error))
		);
		if (errors.length) {
			await fs.writeFile(path.join(dir, 'evidence-error.txt'), errors.join('\n')).catch(() => {});
			console.error('失敗時の記録の一部を残せません:', errors.join('\n'));
		}
	}
};
