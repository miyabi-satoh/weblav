import os from 'node:os';
import { sleep, waitFor } from './common.mjs';
import { DPI_AWARE_MEMBERS, runPowerShell } from './powershell.mjs';

// システムトレイ (通知領域) のアイコンとメニューを操作する。
//
// アイコンは UI Automation で押す (`Invoke`)。tray-icon は既定で左クリックでメニューを出す。アイコンをタスクバーに常設で出すかどうかは実行ファイルごとの設定なので、
// 常設で出ていることも、「非表示のアイコン」の中に入っていることもある。後者は、
// 「非表示のアイコンを表示する」を押してフライアウトを開くまで UI Automation の木にも出てこないので、
// まずタスクバーを見て、いなければ開いてから探す。どちらを通ったかは `openTrayMenu` が `where` で返す。
//
// 出るメニューは Win32 のポップアップメニュー (クラス `#32768`) で、UI Automation には項目が出ない。
// メニューのウィンドウに `MN_GETHMENU` を送って `HMENU` を取り、項目の文字列と状態、
// 画面での位置 (`GetMenuItemRect`) を読む。項目を押すのは、その位置を本物のマウスでクリックする。
// キーボード (↓・Enter) でも選べるが、使えなくなっている項目 (問題の知らせ) は矢印で飛ばされないため、
// 数え方が項目の並びに左右される。位置を読んで押す方が、並びが変わっても効く。
//
// ここのスクリプトは、立ち上げたままの PowerShell (`powershell.mjs` の runPowerShell) の中で
// スクリプトブロックとして動く。`exit` を書くとホストごと終わってしまうので、`return` で返すこと

/** トレイのアイコンの名前 (ツールチップ。src/tray/mod.rs の TRAY_TOOLTIP。揃っていることは foundation.test.mjs が見る) */
export const ICON_NAME = 'WebLAV';
/** トレイのアイコンを見分ける GUID (src/tray/mod.rs の TRAY_ICON_GUID。揃っていることは foundation.test.mjs が見る) */
export const ICON_GUID = 'f5151fce-d3bc-457a-bb6b-3f873015be9b';

/**
 * UI Automation にトレイのアイコンが出ないタスクバー (Windows 10) か。ICON_RECT_TYPE の FIX の経路は、これが真のときだけ使う。
 *
 * FIX: Windows 11 で GUID の経路に落とすと、「非表示のアイコン」の中のアイコンにも Shell_NotifyIconGetRect が S_OK と
 * 「非表示のアイコンを表示する」の位置を返し、そこを押してしまう (VM の win11-26h2)。フライアウトがまだ閉じていて
 * UI Automation の木にアイコンが出ていない最初の周に起き、押したことになってメニューを待ち、出ないまま落ちていた。
 * Windows 11 では UI Automation で見つからなければ見つからないとして、openTrayMenu にフライアウトを開かせて探し直させる。
 * OS の版で分けるのは、UI Automation に出ないことを実行時に見分ける手がかりが、見つからないこと以外にないため
 */
const TASKBAR_WITHOUT_UIA =
	process.platform === 'win32' && Number(os.release().split('.')[2]) < 22000;

const UIA_PRELUDE = `
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$ErrorActionPreference = 'Stop'
$root = [System.Windows.Automation.AutomationElement]::RootElement
$children = [System.Windows.Automation.TreeScope]::Children
$descendants = [System.Windows.Automation.TreeScope]::Descendants

function Find-Window([string]$className) {
    $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ClassNameProperty, $className)
    $root.FindFirst($children, $cond)
}

# 通知領域のアイコンは AutomationId が NotifyItemIcon。名前はツールチップ
function Find-Icons($window, [string]$name) {
    if ($null -eq $window) { return }
    $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'NotifyItemIcon')
    @($window.FindAll($descendants, $cond)) |
        Where-Object { $_.Current.Name -eq $name }
}

function Find-Icon($window, [string]$name) { Find-Icons $window $name | Select-Object -First 1 }

# 時計や音量など、アプリのアイコンでないタスクバーのボタン
function Find-TrayButtons($window) {
    if ($null -eq $window) { return }
    $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'SystemTrayIcon')
    $window.FindAll($descendants, $cond)
}

# 「非表示のアイコンを表示する」(英語版は Show Hidden Icons) のボタン。
# 通知領域のアイコンと同じ SystemTray.NormalButton で、AutomationId も時計や音量と同じ SystemTrayIcon なので、
# 名前で見分けるしかない
function Select-Chevron($buttons) {
    $buttons |
        Where-Object { $_.Current.Name -like '*非表示のアイコン*' -or $_.Current.Name -like '*Hidden icons*' } |
        Select-Object -First 1
}

function Find-Chevron($window) { Select-Chevron @(Find-TrayButtons $window) }

function Invoke-Element($element) {
    $element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
}
`;

// 「非表示のアイコン」の入れ物。Windows 11 は XAML の島、Windows 10 は NotifyIconOverflowWindow
const OVERFLOW_CLASSES = ['TopLevelWindowForOverflowXamlIsland', 'NotifyIconOverflowWindow'];
/** PowerShell の配列に書く並び */
const OVERFLOW_CLASS_LIST = OVERFLOW_CLASSES.map((c) => `'${c}'`).join(', ');

// フライアウトが開いているかを読む。閉じてもウィンドウ自体は残る (実測で、開いているときは
// visible=True、閉じると visible=False になり、ウィンドウは消えない) ので、見えているかどうかで見る。
//
// 2つのクラスをまとめて見ているのは、実測で並存しなかったため (Windows 11 build 26200 では
// NotifyIconOverflowWindow のウィンドウは1つも無く、XAML の島だけがある)。
//
// 閉じられなかったときのために、そのときの状態を採れるようにしてある (`Describe`)。
// 見えているかだけでは説明の付かない落ち方をしたときに、推測ではなく実測から始められるようにする
const OVERFLOW_TYPE = `
Add-Type @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class E2ETrayOverflow {
    delegate bool EnumProc(IntPtr hWnd, IntPtr param);
    [StructLayout(LayoutKind.Sequential)] struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc callback, IntPtr param);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr hWnd, StringBuilder buffer, int max);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    // DWMWA_CLOAKED = 14。XAML の島は、隠れていても IsWindowVisible が真のまま
    // DWM で隠されていることがあるので、説明が付かないときのために一緒に採る
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr hWnd, int attr, out int value, int size);

    static string ClassOf(IntPtr hWnd) {
        var name = new StringBuilder(64);
        GetClassNameW(hWnd, name, 64);
        return name.ToString();
    }

    static List<IntPtr> OverflowWindows() {
        var found = new List<IntPtr>();
        EnumWindows((hWnd, param) => {
            var cls = ClassOf(hWnd);
            if (${OVERFLOW_CLASSES.map((c) => `cls == "${c}"`).join(' || ')}) found.Add(hWnd);
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static bool IsOpen() {
        foreach (IntPtr hWnd in OverflowWindows()) { if (IsWindowVisible(hWnd)) return true; }
        return false;
    }

    public static string Describe() {
        var lines = new List<string>();
        foreach (IntPtr hWnd in OverflowWindows()) {
            // 読めなかった値を 0 のまま出すと、本物の 0 と見分けが付かない。
            // ここは推測ではなく実測から始めるために置いたものなので、読めなかったことも残す
            int cloaked;
            int hr = DwmGetWindowAttribute(hWnd, 14, out cloaked, 4);
            string cloakedText = hr == 0 ? cloaked.ToString() : String.Format("読めず(hr=0x{0:X8})", hr);
            RECT r;
            string rectText = GetWindowRect(hWnd, out r)
                ? String.Format("{0},{1},{2},{3}", r.Left, r.Top, r.Right, r.Bottom)
                : "読めず";
            lines.Add(String.Format("{0} hwnd={1} visible={2} cloaked={3} rect={4}",
                ClassOf(hWnd), hWnd.ToInt64(), IsWindowVisible(hWnd), cloakedText, rectText));
        }
        if (lines.Count == 0) lines.Add("フライアウトのウィンドウは1つも無い");
        IntPtr fg = GetForegroundWindow();
        uint pid;
        GetWindowThreadProcessId(fg, out pid);
        lines.Add(String.Format("前面のウィンドウ: hwnd={0} class={1} pid={2}", fg.ToInt64(), ClassOf(fg), pid));
        return String.Join(" / ", lines.ToArray());
    }
}
"@
`;

const MENU_TYPE = `
Add-Type @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class E2ETray {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    delegate bool EnumProc(IntPtr hWnd, IntPtr param);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc callback, IntPtr param);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr hWnd, StringBuilder buffer, int max);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] public static extern int GetMenuItemCount(IntPtr menu);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetMenuStringW(IntPtr menu, uint item, StringBuilder buffer, int max, uint flags);
    [DllImport("user32.dll")] public static extern uint GetMenuState(IntPtr menu, uint item, uint flags);
    [DllImport("user32.dll")] public static extern bool GetMenuItemRect(IntPtr hWnd, IntPtr menu, uint item, out RECT rect);
${DPI_AWARE_MEMBERS}

    // FindWindow ではメニューのウィンドウを拾えないことがあるので、全部数えて持ち主のプロセスで絞る。
    // ほかのアプリが同時にメニューを出していても取り違えない。
    // 「どのプロセスでも可」は用意しない (絞り込みが黙って外れると、取り違えに気づけなくなる)
    public static List<string> MenuWindows(uint wantedPid) {
        var found = new List<string>();
        EnumWindows((hWnd, param) => {
            var name = new StringBuilder(64);
            GetClassNameW(hWnd, name, 64);
            if (name.ToString() == "#32768" && IsWindowVisible(hWnd)) {
                uint pid;
                GetWindowThreadProcessId(hWnd, out pid);
                if (pid == wantedPid) found.Add(hWnd.ToInt64().ToString());
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }
}
"@
[E2ETray]::BeDpiAware()
`;

// 本物のマウスとキーの入力。メニューの項目は位置を押し、メニューは Esc で閉じる
const INPUT_TYPE = `
Add-Type @"
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
public static class E2EInput {
    [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit)] struct INPUTUNION { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
    [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public INPUTUNION u; }
    [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint count, INPUT[] inputs, int size);
    [DllImport("user32.dll", SetLastError = true)] static extern bool SetCursorPos(int x, int y);
${DPI_AWARE_MEMBERS}

    static void Send(INPUT[] inputs) {
        if (SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(INPUT))) != inputs.Length) throw new Win32Exception(Marshal.GetLastWin32Error());
    }

    // 画面の点 (物理ピクセル。GetMenuItemRect と同じ) を左クリックする
    public static void Click(int x, int y) {
        BeDpiAware();
        if (!SetCursorPos(x, y)) throw new Win32Exception(Marshal.GetLastWin32Error());
        INPUT down = new INPUT(); down.type = 0; down.u.mi.dwFlags = 0x0002;
        INPUT up = new INPUT(); up.type = 0; up.u.mi.dwFlags = 0x0004;
        Send(new INPUT[] { down, up });
    }

    // Ctrl を押しながら、仮想キーコードのキーを押す
    public static void Control(ushort key) {
        INPUT[] inputs = new INPUT[4];
        ushort[] keys = { 0x11, key, key, 0x11 };
        for (int i = 0; i < 4; i++) { inputs[i].type = 1; inputs[i].u.ki.wVk = keys[i]; inputs[i].u.ki.dwFlags = i < 2 ? 0u : 0x0002u; }
        Send(inputs);
    }

    public static void Escape() {
        INPUT down = new INPUT(); down.type = 1; down.u.ki.wVk = 0x1B;
        INPUT up = new INPUT(); up.type = 1; up.u.ki.wVk = 0x1B; up.u.ki.dwFlags = 0x0002;
        Send(new INPUT[] { down, up });
    }
}
"@
`;

// FIX: Windows 10 のタスクバーの通知領域 (ToolbarWindow32) は、UI Automation にアイコンが出ない (VM の win10-22h2 で、
// 通知領域の中の要素は名前のない Pane だけだった)。アイコンの位置は、GUID で Shell_NotifyIconGetRect から取る。
// 返すのは「HRESULT 左 上 右 下」(物理ピクセル)。S_OK (0) は見えている、S_FALSE (1) は「非表示のアイコン」の中に隠れている、
// それ以外 (E_FAIL など) は GUID では登録されていない
const ICON_RECT_TYPE = `
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class E2ETrayRect {
    [StructLayout(LayoutKind.Sequential)] struct NOTIFYICONIDENTIFIER { public uint cbSize; public IntPtr hWnd; public uint uID; public Guid guidItem; }
    [StructLayout(LayoutKind.Sequential)] struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [DllImport("shell32.dll")] static extern int Shell_NotifyIconGetRect(ref NOTIFYICONIDENTIFIER id, out RECT rect);
${DPI_AWARE_MEMBERS}
    public static string Locate(string guid) {
        BeDpiAware();
        NOTIFYICONIDENTIFIER id = new NOTIFYICONIDENTIFIER();
        id.cbSize = (uint)Marshal.SizeOf(typeof(NOTIFYICONIDENTIFIER));
        id.guidItem = new Guid(guid);
        RECT r;
        int hr = Shell_NotifyIconGetRect(ref id, out r);
        return hr + " " + r.Left + " " + r.Top + " " + r.Right + " " + r.Bottom;
    }

    // GUID なしで登録したアイコンは、持ち主の窓 (tray-icon が作る tray_icon_app) と番号で引く。番号は tray-icon が 1 から振る
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, string name);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    public static string LocateByWindow(int[] pids) {
        BeDpiAware();
        for (IntPtr hWnd = IntPtr.Zero; (hWnd = FindWindowExW(IntPtr.Zero, hWnd, "tray_icon_app", null)) != IntPtr.Zero;) {
            uint pid;
            GetWindowThreadProcessId(hWnd, out pid);
            if (Array.IndexOf(pids, (int)pid) < 0) continue;
            for (uint number = 1; number <= 8; number++) {
                NOTIFYICONIDENTIFIER id = new NOTIFYICONIDENTIFIER();
                id.cbSize = (uint)Marshal.SizeOf(typeof(NOTIFYICONIDENTIFIER));
                id.hWnd = hWnd;
                id.uID = number;
                RECT r;
                if (Shell_NotifyIconGetRect(ref id, out r) == 0) return r.Left + " " + r.Top + " " + r.Right + " " + r.Bottom;
            }
        }
        return "";
    }
}
"@
`;

/**
 * GUID で引いたアイコンの状態。`visible` (見えていて、`rect` に位置がある)・`hidden` (「非表示のアイコン」の中)・
 * `missing` (GUID では登録されていない。GUID なしのものは locateTrayIconWithoutGuid で引く) のどれか
 */
async function locateTrayIcon() {
	const value = (
		await runPowerShell(
			`${ICON_RECT_TYPE}
[E2ETrayRect]::Locate($args[0])`,
			[ICON_GUID]
		)
	).trim();
	const [hr, left, top, right, bottom] = value.split(' ').map(Number);
	if (!Number.isInteger(hr)) throw new Error(`トレイのアイコンの位置を読めませんでした: ${value}`);
	if (hr === 0) return { state: 'visible', rect: { left, top, right, bottom } };
	return { state: hr === 1 ? 'hidden' : 'missing' };
}

/**
 * 動いている WebLAV が GUID なしで登録した、見えているアイコンの位置 (物理ピクセル)。なければ `null`。
 * Windows 10 は、MSIX の更新の後に GUID での登録を断る (src/tray/mod.rs の tray_guid_accepted)。終わったアプリが残した
 * アイコンは、持ち主の窓がないので引かない
 */
async function locateTrayIconWithoutGuid() {
	const value = (
		await runPowerShell(`${ICON_RECT_TYPE}
[E2ETrayRect]::LocateByWindow([int[]]@(Get-Process -Name weblav -ErrorAction SilentlyContinue | ForEach-Object { $_.Id }))`)
	).trim();
	if (!value) return null;
	const [left, top, right, bottom] = value.split(' ').map(Number);
	return { left, top, right, bottom };
}

// 強制終了したアプリのアイコンは、マウスが上を通るまで通知領域に残る (Explorer がアプリの窓に尋ねて、いないと分かってから消す)。
// 残ったものは同じ GUID で位置が引けてしまい、押しても何も出ない (VM の win10-22h2 で、前のテストが止めた WebLAV のもので起きた)。
// 通知領域の上をカーソルでなぞって消す。返すのは、なぞった幅 (通知領域が見つからなければ 0)
const SWEEP_TYPE = `
Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Threading;
public static class E2ETraySweep {
    [StructLayout(LayoutKind.Sequential)] struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowW(string cls, string name);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, string name);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
${DPI_AWARE_MEMBERS}
    public static bool Ready() {
        IntPtr tray = FindWindowW("Shell_TrayWnd", null);
        return tray != IntPtr.Zero && FindWindowExW(tray, IntPtr.Zero, "TrayNotifyWnd", null) != IntPtr.Zero;
    }

    public static int Sweep() {
        BeDpiAware();
        IntPtr notify = FindWindowExW(FindWindowW("Shell_TrayWnd", null), IntPtr.Zero, "TrayNotifyWnd", null);
        RECT r;
        if (notify == IntPtr.Zero || !GetWindowRect(notify, out r)) return 0;
        int y = (r.Top + r.Bottom) / 2;
        for (int x = r.Left; x < r.Right; x += 4) { SetCursorPos(x, y); Thread.Sleep(5); }
        // 通知領域から外す (ツールチップを残さない)
        SetCursorPos(r.Left - 200, r.Top - 200);
        return r.Right - r.Left;
    }
}
"@
`;

/**
 * 強制終了したアプリが残したトレイのアイコンを消す。アプリが動いていないときに呼ぶ。
 * なぞった後も GUID で引けるなら、まだ動いているものがいるので投げる
 */
export async function clearTrayGhosts() {
	if ((await locateTrayIcon()).state === 'missing') return;
	const width = Number(
		(
			await runPowerShell(`${SWEEP_TYPE}
[string][E2ETraySweep]::Sweep()`)
		).trim()
	);
	if (!(width > 0)) {
		// 通知領域 (TrayNotifyWnd) の無いタスクバーではなぞれない。残ったまま進むと、押しても何も出ずに遠い所で落ちる
		throw new Error('残ったトレイのアイコンがあるのに、通知領域が見つからずに消せません');
	}
	await waitFor(
		() => locateTrayIcon(),
		(icon) => icon.state === 'missing',
		{ label: '残ったトレイのアイコンが消える', timeout: 5000 }
	);
}

/**
 * Windows 10 が覚えた、GUID と実行ファイルのパスの結び付きを忘れさせる。Windows 11 は断らないので、何もしない。
 * エクスプローラーは正常に終わるときに結び付きを保存するので、強制終了する。残っていたアイコンも消える
 */
export async function forgetTrayGuid() {
	if (!TASKBAR_WITHOUT_UIA) return;
	await runPowerShell(`${SWEEP_TYPE}
$old = @(Get-Process -Name explorer -ErrorAction SilentlyContinue)
$old | Stop-Process -Force
$old | Wait-Process -Timeout 30 -ErrorAction SilentlyContinue
$deadline = (Get-Date).AddSeconds(60)
while (-not [E2ETraySweep]::Ready()) {
    if ((Get-Date) -ge $deadline) { throw 'エクスプローラーを起動し直した後、通知領域ができません' }
    Start-Sleep -Milliseconds 500
}
# 通知領域に、常駐のアイコンが並び終えるまで少し待つ
Start-Sleep -Seconds 3`);
}

/** Windows 10 で、アイコンが GUID で登録されるまで待つ。更新の後に断られる前提がそろったことを見る */
export async function waitTrayGuidRegistered() {
	if (!TASKBAR_WITHOUT_UIA) return;
	await waitFor(locateTrayIcon, (icon) => icon.state === 'visible', {
		label: 'トレイのアイコンが GUID で登録される',
		timeout: 20_000
	});
}

/** 閉じたあと、閉じたままであることを `duration` の間見続ける */
async function expectStays(read, expected, { label, duration = 1000 }) {
	const deadline = Date.now() + duration;
	for (;;) {
		const pastDeadline = Date.now() >= deadline;
		const actual = await read();
		if (actual !== expected) {
			throw new Error(
				`${label}: ${JSON.stringify(expected)} のままのはずが ${JSON.stringify(actual)} になりました`
			);
		}
		if (pastDeadline) return;
		await sleep(100);
	}
}

/** `MN_GETHMENU`。メニューのウィンドウから `HMENU` を取る */
const MN_GETHMENU = '0x01E1';
/** `GetMenuString` などに渡す `MF_BYPOSITION` */
const MF_BYPOSITION = '0x0400';

/** 画面での位置 `rect` (物理ピクセル) の真ん中を、本物のマウスで押す */
async function clickCenter(rect) {
	await runPowerShell(
		`${INPUT_TYPE}
[E2EInput]::Click([int]$args[0], [int]$args[1])`,
		[Math.round((rect.left + rect.right) / 2), Math.round((rect.top + rect.bottom) / 2)]
	);
}

/** 最後に本物のマウスで押したアイコンの位置 (左 上 右 下) と時刻。メニューが出なかったときに、押した後に動いたかを見る */
let lastIconClick = null;

/**
 * タスクバーと「非表示のアイコン」の中を見て、アイコンがあれば押す。
 * 押した場所 (`taskbar` か `overflow`) を返す。どちらにも無ければ `null`
 */
async function invokeTrayIcon() {
	lastIconClick = null;
	const stdout = await runPowerShell(
		`${UIA_PRELUDE}
$name = $args[0]
$icon = Find-Icon (Find-Window 'Shell_TrayWnd') $name
if ($null -ne $icon) { Invoke-Element $icon; return 'taskbar' }
foreach ($class in @(${OVERFLOW_CLASS_LIST})) {
    $icon = Find-Icon (Find-Window $class) $name
    if ($null -ne $icon) { Invoke-Element $icon; return 'overflow' }
}
return ''
`,
		[ICON_NAME]
	);
	const found = stdout.trim();
	if (found) return found;
	// UI Automation に出ないタスクバー (Windows 10) では、GUID で引いた位置を本物のマウスで押す (ICON_RECT_TYPE の FIX)。
	// 先に GUID で引くのは、更新で終わった前の版のアイコンが残っていれば、それを押して落ちるようにするため。
	// 「非表示のアイコン」の中に隠れているときは押せないので、見つからないとする
	if (!TASKBAR_WITHOUT_UIA) return null;
	// 起動の直後はほかのアイコンが増減してずれるので、位置を読んだら同じ呼び出しの中ですぐ押す。呼び出しを分けると、
	// 混んだ VM では間が空いて隣を押す (VM の win10-22h2 で、10秒余りの間に1個分ずれた)
	const clicked = (
		await runPowerShell(
			`${ICON_RECT_TYPE}
${INPUT_TYPE}
$hr, $rect = [E2ETrayRect]::Locate($args[0]) -split ' ', 2
if ($hr -eq '1') { return '' }
if ($hr -ne '0') { $rect = [E2ETrayRect]::LocateByWindow([int[]]@(Get-Process -Name weblav -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })) }
if (-not $rect) { return '' }
$left, $top, $right, $bottom = [int[]]($rect -split ' ')
[E2EInput]::Click([int](($left + $right) / 2), [int](($top + $bottom) / 2))
return $rect`,
			[ICON_GUID]
		)
	).trim();
	if (!clicked) return null;
	lastIconClick = { rect: clicked, at: new Date().toISOString() };
	return 'taskbar';
}

/**
 * メニューが出なかったときの手がかり。押した位置と、いまのアイコンの位置・カーソルの位置を並べる。位置を読んでから押すまでに
 * アイコンがずれたか、押せたのにメニューが出なかったかは、画面の画像だけでは見分けられない
 */
async function describeIconClick() {
	if (!lastIconClick) return 'UI Automation で押した';
	const read = (action) => action().catch((error) => `読めなかった (${error.message})`);
	const byGuid = await read(locateTrayIcon);
	const withoutGuid = await read(locateTrayIconWithoutGuid);
	const cursor = await read(async () =>
		(
			await runPowerShell(`Add-Type -AssemblyName System.Windows.Forms
$p = [System.Windows.Forms.Cursor]::Position
return "$($p.X),$($p.Y)"`)
		).trim()
	);
	return `押したアイコン ${JSON.stringify(lastIconClick)}、いまの位置は GUID で ${JSON.stringify(byGuid)}・GUID なしで ${JSON.stringify(withoutGuid)}、カーソルは ${cursor}`;
}

/** タスクバーと、開いている「非表示のアイコン」の中にある、名前が `ICON_NAME` のアイコンの数 */
async function countVisibleTrayIcons() {
	const stdout = await runPowerShell(
		`${UIA_PRELUDE}
$name = $args[0]
$count = 0
foreach ($class in @('Shell_TrayWnd', ${OVERFLOW_CLASS_LIST})) {
    $count += @(Find-Icons (Find-Window $class) $name).Count
}
[string]$count
`,
		[ICON_NAME]
	);
	return Number(stdout.trim());
}

/**
 * トレイに出ている、名前が `ICON_NAME` のアイコンの数。タスクバーに常設のものと「非表示のアイコン」の中のものを合わせて数える。
 * 「非表示のアイコン」は、開くまで UI Automation の木に中身が出ないので、開いて数えてから閉じる
 * (はじめから開いていても閉じて終える)。アイコンを押さないので、メニューは出ない
 */
export async function countTrayIcons() {
	let count;
	if (!(await hasTrayOverflowChevron())) count = await countVisibleTrayIcons();
	else {
		await setTrayOverflowOpen(true);
		try {
			count = await countVisibleTrayIcons();
		} finally {
			await closeTrayOverflow();
		}
	}
	// UI Automation に出ないタスクバー (Windows 10) では、GUID で登録を引く (ICON_RECT_TYPE の FIX)。
	// 同じ GUID のアイコンは1つしか登録できないので、数は 0 か 1 になる。WebLAV が動いていなければ、
	// 引けても強制終了したものの残り (SWEEP_TYPE) なので数えない。GUID なしで登録したアイコンは数えない
	if (count > 0 || !TASKBAR_WITHOUT_UIA) return count;
	if ((await locateTrayIcon()).state === 'missing') return 0;
	const running = (
		await runPowerShell('[string]@(Get-Process -Name weblav -ErrorAction SilentlyContinue).Count')
	).trim();
	return Number(running) > 0 ? 1 : 0;
}

/**
 * 「非表示のアイコンを表示する」がタスクバーにあるか。
 * 隠れているアイコンが1つもない機には無い (Windows 10 の「常にすべてのアイコンを表示する」、
 * Windows 11 で隠れているアイコンが1つもないとき)
 */
async function hasTrayOverflowChevron() {
	const value = (
		await runPowerShell(`${UIA_PRELUDE}
if ($null -eq (Find-Chevron (Find-Window 'Shell_TrayWnd'))) { return 'no' }
return 'yes'`)
	).trim();
	if (value !== 'yes' && value !== 'no') {
		throw new Error(`「非表示のアイコンを表示する」があるかを読めませんでした: ${value}`);
	}
	return value === 'yes';
}

/**
 * トレイのアイコンを押してメニューを出し、出たメニューのウィンドウのハンドル (10 進の文字列) を返す。
 * アイコンが「非表示のアイコン」の中にあるときは、先にフライアウトを開いてから探す。
 *
 * `pid` は、メニューを出すアプリのプロセス ID。ほかのアプリのメニューを取り違えないために渡す
 */
export async function openTrayMenu(pid) {
	const before = await listTrayMenuWindows(pid);
	if (before.length > 0) {
		throw new Error(`トレイのメニューを出す前に、すでにメニューが出ています: ${before.join(', ')}`);
	}
	// 起動の直後はまだ登録されていないことがあるので、出てくるまで待つ。
	// タスクバーに出るか「非表示のアイコン」の中に出るかは機ごとに違ううえ、登録が遅れて
	// タスクバーの側に出ることもあるので、毎周どちらも見る
	let where;
	/** 最後の周に見た「非表示のアイコンを表示する」の有無 (見つからなかったときの文言に使う) */
	let chevron;
	/** 読む側で落ちたときの誤り。タイムアウトと区別して、包まずにそのまま投げるために持つ */
	let failedWhileReading;
	try {
		where = await waitFor(
			async () => {
				try {
					const found = await invokeTrayIcon();
					if (found !== null) return found;
					// フライアウトはフォーカスを失うと自分で閉じるので、閉じていれば開け直す。
					// シェブロンを押すのは setTrayOverflowOpen だけで、開く側と閉じる側で作法が分かれない
					chevron = await hasTrayOverflowChevron();
					if (!chevron) return null;
					await setTrayOverflowOpen(true);
					// 開け直しに押し直しが要ると数秒かかる。次の周に回すと、その間に下の期限が
					// 切れて、中を一度も見ないまま落ちるので、開けた同じ周で探す
					return await invokeTrayIcon();
				} catch (error) {
					// 読む側の失敗 (開けられない、状態を読めない、シェブロンが消えた) は、
					// 下で「見つかりません」に包み替えない。包むと、本当の原因が cause にしか残らない
					failedWhileReading = error;
					throw error;
				}
			},
			(found) => found !== null,
			// 探す呼び出しがまれに 10 秒ほど戻らない (setTrayOverflowOpen の FIX) ので、その後でも探し直せる長さにする
			{ label: `トレイのアイコン「${ICON_NAME}」を押す`, timeout: 20_000 }
		);
	} catch (error) {
		if (error === failedWhileReading) throw error;
		const overflow = await isTrayOverflowOpen().then(
			(open) => (open ? '開いていた' : '閉じていた'),
			() => '読めなかった'
		);
		const byGuid = await locateTrayIcon().then(
			(icon) => icon.state,
			() => '読めなかった'
		);
		const withoutGuid = await locateTrayIconWithoutGuid().then(
			(rect) => (rect ? 'あった' : 'なかった'),
			() => '読めなかった'
		);
		throw new Error(
			`トレイのアイコン「${ICON_NAME}」が見つかりません (最後に見たとき、` +
				`「非表示のアイコンを表示する」は${chevron === undefined ? '見ていない' : chevron ? 'あった' : 'なかった'}、` +
				`「非表示のアイコン」は${overflow}、GUID で引いたアイコンは ${byGuid}、GUID なしのアイコンは${withoutGuid}。例えば、まだ登録されていない、Shell_TrayWnd を` +
				'読めていない、シェブロンの名前が日本語でも英語でもない、など)',
			{ cause: error }
		);
	}
	const handles = await waitFor(
		() => listTrayMenuWindows(pid),
		(found) => found.length > 0,
		{
			label: 'トレイのメニューの表示'
		}
	).catch(async (error) => {
		const clicked = await describeIconClick();
		throw new Error(`${error.message}。${clicked}`, { cause: error });
	});
	return { hwnd: handles[0], where };
}

/** 今出ている、`pid` のプロセスのメニューのウィンドウのハンドルの一覧 */
async function listTrayMenuWindows(pid) {
	// pid がないまま呼ぶと、どのプロセスのメニューでも拾ってしまう
	if (typeof pid !== 'number' || !Number.isInteger(pid) || pid <= 0) {
		throw new Error(`トレイのメニューを探すプロセス ID が要ります (受け取った値: ${pid})`);
	}
	const stdout = await runPowerShell(
		`${MENU_TYPE}\nConvertTo-Json -InputObject @([E2ETray]::MenuWindows([uint32]$args[0])) -Compress`,
		[String(pid)]
	);
	return JSON.parse(stdout.trim() || '[]');
}

/**
 * 出ているメニューの項目を読む。`text` は項目名、`accelerator` は右端に添えたキー (なければ空)、
 * `separator` は区切り線、`enabled` は選べるか、`checked` はチェックが付いているか。`rect` は画面での位置 (物理ピクセル)
 *
 * @returns {Promise<Array<{ text: string, accelerator: string, separator: boolean, checked: boolean, enabled: boolean, rect: { left: number, top: number, right: number, bottom: number } }>>}
 */
export async function readTrayMenu(menuHwnd) {
	const stdout = await runPowerShell(
		`${MENU_TYPE}
$menu = [IntPtr][long]$args[0]
$handle = [E2ETray]::SendMessageW($menu, ${MN_GETHMENU}, [IntPtr]::Zero, [IntPtr]::Zero)
if ($handle -eq [IntPtr]::Zero) { throw 'MN_GETHMENU でメニューを取れませんでした' }
# GetMenuItemCount は失敗すると -1 を返す。-1 でも 0 でもループが回らず $items が $null になり、
# 受け取る側で「メニューのハンドルを取れていない」ことを指さない落ち方になる
$count = [E2ETray]::GetMenuItemCount($handle)
if ($count -le 0) { throw "メニューの項目の数を読めませんでした (count=$count)" }
$items = for ($i = 0; $i -lt $count; $i++) {
    $buffer = New-Object System.Text.StringBuilder 512
    $length = [E2ETray]::GetMenuStringW($handle, [uint32]$i, $buffer, 512, ${MF_BYPOSITION})
    # GetMenuState は失敗すると (UINT)-1 を返す。そのままだと区切り線かつ選べない項目に見え、
    # 警告の項目を数えるところに幻の項目として現れる
    $state = [E2ETray]::GetMenuState($handle, [uint32]$i, ${MF_BYPOSITION})
    # Windows PowerShell 5.1 は 16 進のリテラルを桁数で決まる符号付きの型として読むので、
    # 0xFFFFFFFF と書くと Int32 の -1 になり、uint の $state とは決して一致しない
    if ($state -eq [uint32]::MaxValue) { throw "メニューの $i 番目の状態を読めませんでした" }
    $rect = New-Object E2ETray+RECT
    if (-not [E2ETray]::GetMenuItemRect($menu, $handle, [uint32]$i, [ref]$rect)) {
        throw "メニューの $i 番目の位置を読めませんでした"
    }
    # MF_SEPARATOR = 0x0800、MF_GRAYED = 0x0001、MF_DISABLED = 0x0002
    # MF_CHECKED = 0x0008
    $separator = ($state -band 0x0800) -ne 0
    $checked = ($state -band 0x0008) -ne 0
    # 区切り線は文字を持たないので 0 でよい。そうでないのに 0 なら読めていない
    # (空文字のまま返すと、区切り線と見分けが付かないまま警告の本文として扱われる)
    if (-not $separator -and $length -eq 0) { throw "メニューの $i 番目の文字列を読めませんでした" }
    [PSCustomObject]@{
        text = $buffer.ToString()
        separator = $separator
        checked = $checked
        enabled = ($state -band 0x0003) -eq 0
        rect = [PSCustomObject]@{ left = $rect.Left; top = $rect.Top; right = $rect.Right; bottom = $rect.Bottom }
    }
}
ConvertTo-Json -InputObject @($items) -Compress -Depth 4
`,
		[String(BigInt(menuHwnd))]
	);
	// 添えたキー (アクセラレーター) は、muda が項目の文字列の \t の後ろに付ける。項目名と分けて返す
	return JSON.parse(stdout.trim() || '[]').map((item) => {
		const [text, accelerator = ''] = item.text.split('\t');
		return { ...item, text, accelerator };
	});
}

/** 出ているメニューの、項目名 (添えたキーを除く) が `text` の項目を本物のマウスでクリックする */
async function clickTrayMenuItem(menuHwnd, text) {
	const items = await readTrayMenu(menuHwnd);
	const item = items.find((candidate) => candidate.text === text);
	if (!item) {
		const names = items.map((candidate) => (candidate.separator ? '(区切り)' : candidate.text));
		throw new Error(`トレイのメニューに「${text}」がありません (今ある項目: ${names.join(', ')})`);
	}
	if (!item.enabled) throw new Error(`トレイのメニューの「${text}」は選べません`);
	// 大きさのない矩形は、位置を読めていないということ。そのまま押すと画面の左上を本物のマウスで押してしまう
	if (item.rect.right <= item.rect.left || item.rect.bottom <= item.rect.top) {
		throw new Error(
			`トレイのメニューの「${text}」の位置を読めていません: ${JSON.stringify(item.rect)}`
		);
	}
	await clickCenter(item.rect);
}

/** トレイのメニューを出し、項目名が `text` の項目を押す */
export async function chooseTrayMenuItem(pid, text) {
	const { hwnd } = await openTrayMenu(pid);
	await clickTrayMenuItem(hwnd, text);
}

/** 「非表示のアイコン」のフライアウトが開いているか */
async function isTrayOverflowOpen() {
	const value = (
		await runPowerShell(`${OVERFLOW_TYPE}
[E2ETrayOverflow]::IsOpen()`)
	).trim();
	// True でも False でもないなら読めていない。そのまま false と見なすと、開いたままなのを
	// 「閉じている」と取り違えて、後始末をしないまま終わってしまう
	if (value !== 'True' && value !== 'False') {
		throw new Error(`「非表示のアイコン」が開いているかを読めませんでした: ${value}`);
	}
	return value === 'True';
}

/** 閉じられなかったときに、そのときの状態を文字列で採る。採れなければその旨を返す */
async function describeTrayOverflow() {
	try {
		return (
			await runPowerShell(`${OVERFLOW_TYPE}
[E2ETrayOverflow]::Describe()`)
		).trim();
	} catch (error) {
		return `状態を採れませんでした: ${error.message}`;
	}
}

/**
 * 「非表示のアイコンを表示する」を押す。押すたびに開閉が入れ替わる。
 * 押せたら `null`、見つからなければ、そのときタスクバーにあったボタンの名前を返す
 */
async function pressTrayOverflowChevron() {
	const stdout = await runPowerShell(`${UIA_PRELUDE}
$taskbar = Find-Window 'Shell_TrayWnd'
if ($null -eq $taskbar) { return 'タスクバーが無い' }
$buttons = @(Find-TrayButtons $taskbar)
$chevron = Select-Chevron $buttons
if ($null -ne $chevron) { Invoke-Element $chevron; return 'pressed' }
return 'ボタン: ' + (@($buttons | ForEach-Object { $_.Current.Name }) -join '・')
`);
	const result = stdout.trim();
	return result === 'pressed' ? null : result;
}

/**
 * 「非表示のアイコン」のフライアウトを、開いた状態か閉じた状態にする。すでにそうなら何もしない。
 *
 * **シェブロンを押すのはここだけ**。押すたびに開閉が入れ替わるので、押す・読む・待つの作法が
 * 開く側と閉じる側で分かれていると、片方を直したときにもう片方へ穴が開く。
 *
 * 押した直後はまだ押す前の状態が読めるので、400ms 置いてから読む。ここを詰めると、開きかけを
 * 「まだ閉じている」と読んでもう一度押し、閉じてしまう。
 *
 * **1回押しただけでは変わらないことがある** (主に閉じる側)。
 * 何がそうさせるのかは掴めていないので、そうなるまで押し直す。
 *
 * FIX: フライアウトが開いていると読んだ直後に、タスクバー (Shell_TrayWnd) ごと UI Automation の木から見つからず、
 * 読み直すとフライアウトも閉じていることがある (VM の win11-26h2 で、約 200 回に 2 回)。探す呼び出しが 10 秒ほど
 * 戻らなかった回もある。見つからなくてもすぐには落とさず、状態を読み直す。期限は、その呼び出しの後でも押し直せる長さにする。見つからないまま期限が過ぎたら、そのとき見えていたボタンの名前を添えて落とす
 */
async function setTrayOverflowOpen(wanted) {
	let presses = 0;
	/** 最後に押そうとしたときにシェブロンが見つからなければ、そのとき見えていたもの */
	let missing = null;
	const pressThenRead = async () => {
		if ((await isTrayOverflowOpen()) === wanted) return wanted;
		// 2回目以降に入ったことは、掴めていない振る舞いの手掛かりになるので必ず残す。
		// 一度も出ないなら、押し直しは効いていない (直ったのは別の理由) ということ
		if (presses > 0) {
			console.warn(
				`[e2e] 「非表示のアイコン」が${wanted ? '開かない' : '閉じない'}ので、${presses + 1} 回目を押します`
			);
		}
		missing = await pressTrayOverflowChevron();
		if (missing === null) presses += 1;
		else {
			console.warn(
				`[e2e] 「非表示のアイコンを表示する」が見つからないので、開閉を読み直します (${missing})`
			);
		}
		await sleep(400);
		return isTrayOverflowOpen();
	};
	try {
		await waitFor(pressThenRead, (open) => open === wanted, {
			label: `「非表示のアイコン」が${wanted ? '開く' : '閉じる'}`,
			timeout: 20_000,
			interval: 300
		});
	} catch (error) {
		throw new Error(
			`「非表示のアイコン」を${wanted ? '開け' : '閉じられ'}ませんでした。` +
				(missing === null
					? ''
					: `最後に押そうとしたとき、「非表示のアイコンを表示する」が見つかりませんでした (${missing})。`) +
				`そのときの状態: ${await describeTrayOverflow()}`,
			{ cause: error }
		);
	}
}

/**
 * 「非表示のアイコン」のフライアウトが開いていれば閉じる。開いていなければ何もしない。
 *
 * アイコンが「非表示のアイコン」の中にあると `openTrayMenu` がフライアウトを開くが、これは Explorer 側の
 * ものなので、メニューを閉じても開いたまま残る。テストは通るが、機械の状態が元に戻らない。
 * キーではなく UI Automation で「非表示のアイコンを表示する」を押して閉じるので、どこにフォーカスがあっても効く。
 *
 * **読むのと押すのは同期していない**。読んでから押すまでに PowerShell の往復1回ぶんの隙があり、
 * その間にフライアウトが自分で閉じると、押した結果また開く。抜けた後に、閉じたままであることを
 * 確かめて塞ぐ (ここを見ないと、落ちたうえにフライアウトを開いたまま残すことになる)
 */
export async function closeTrayOverflow() {
	await setTrayOverflowOpen(false);
	try {
		await expectStays(isTrayOverflowOpen, false, {
			label: '「非表示のアイコン」が閉じたまま',
			duration: 600
		});
	} catch (error) {
		throw new Error(
			`「非表示のアイコン」が閉じた後にまた開きました。そのときの状態: ${await describeTrayOverflow()}`,
			{ cause: error }
		);
	}
}

/**
 * 出したままのメニューが残っていれば閉じる。残っていなければ何もしない。
 *
 * テストの後始末のための best-effort なので、閉じられなくても投げない。投げると、
 * 呼ぶ側の本当の失敗を上書きするうえ、続くフライアウトの後始末に進めず、開いたまま
 * 次のファイルへ持ち越す。`pid` が `null` (アプリが動いていない) のときも何もしない
 */
export async function closeLeftoverTrayMenu(pid) {
	try {
		if (pid == null) return;
		if ((await listTrayMenuWindows(pid)).length === 0) return;
		await closeTrayMenu(pid);
	} catch (error) {
		// 後始末なので次へ進むが、跡は残す。メニューが残ると、次のテストの openTrayMenu が
		// 「すでにメニューが出ています」で、原因から離れた場所で落ちるため
		console.warn(
			`[e2e] 残っていたトレイのメニューを閉じられませんでした: ${error instanceof Error ? error.message : error}`
		);
	}
}

/**
 * 出ているメニューを Esc で閉じ、閉じるまで待つ。
 * 押せない項目 (ポートの知らせ) が先頭にあるメニューでは、出た直後の Esc が効かずに残ることがあったので、閉じるまで送り直す
 */
export async function closeTrayMenu(pid) {
	await waitFor(
		async () => {
			if ((await listTrayMenuWindows(pid)).length === 0) return true;
			await runPowerShell(`${INPUT_TYPE}
[E2EInput]::Escape()`);
			await sleep(300);
			return (await listTrayMenuWindows(pid)).length === 0;
		},
		(closed) => closed,
		{ label: 'トレイのメニューが閉じる', interval: 500 }
	);
}

/** 前面のウィンドウに、Ctrl と `virtualKey` (仮想キーコード) を送る */
export async function pressControlKey(virtualKey) {
	await runPowerShell(`${INPUT_TYPE}\n[E2EInput]::Control([uint16]$args[0])`, [String(virtualKey)]);
}
