import path from 'node:path';

// MSIX 版の確認 (`msix/*.test.mjs`) を、どこで流すか (→ e2e/README.md「MSIX 版の確認」)。
// 画面・マウス・フォーカスを使うものは、Hyper-V の VM の中で流す (`just msix-check-vm`)。ホストの入力を奪わないため。
// 手元に残すのは、VM では流せないものだけ。

/**
 * VM の中で流す (msix-vm-run.mjs が VM に写し、VM の中の msix-run.mjs が流す)。流すのはこの順で、指定の順によらない。
 * package は tray の後に置く。package は前の版 (別のフォルダー) を先に起動し、Windows はトレイのアイコンの GUID を、最初に登録した
 * 実行ファイルのパスに結び付ける。試しの署名のパッケージでは、パスが変わると登録を引き継がない (同じ会社の Authenticode の署名の
 * ときだけ引き継ぐ。NOTIFYICONDATA の guidItem の Troubleshooting)。tray が後だと、新しい版のアイコンが GUID なしで登録され、GUID で引く確認 (アイコンの数など) が落ちる。
 * wack はその後に置く。トレイを使わず、package の残した状態に左右されない。
 */
export const VM_TESTS = ['folders', 'mdns', 'offline', 'tray', 'window', 'package', 'wack'];

/**
 * 手元で流すもの (`just msix-check`)。NAS は LAN の実物の NAS を使い、ファイアウォールの規則で止めるのに UAC の確かめの窓を出す
 * (VM の中の窓は押せない)
 */
export const HOST_TESTS = ['nas'];

/** VM の中で WACK を流す、昇格したタスクの名前と、VM_CHECKS_OUT に書くファイル (msix-vm/prepare.ps1 が登録する) */
export const WACK_TASK = 'weblav-wack';
export const WACK_REPORT = 'wack-report.xml';
export const WACK_EXIT_FILE = 'wack-exit.txt';

/** 流し手 (vm-checks の vm.ps1 run) が VM の中の確認に渡す環境変数があれば、VM の中 */
export const inVm = () => Boolean(process.env.VM_CHECKS_OUT);

/** テストの名前 (`tray`・`tray.test.mjs`・そのパス) を、拡張子の無いファイル名にする */
export const testName = (name) => path.basename(name).replace(/\.test\.mjs$|\.mjs$/, '');

/**
 * 入口 (`just msix-check`・`just msix-check-vm`) の引数を分ける。`build` は `--no-build` が無いか、`names` はフラグのほかの引数。
 * 知らないフラグがあれば `unknownFlag` を呼ぶ (打ち間違えたフラグを黙って捨てると、作り直しから全部を流してしまうため)。
 * `unknownFlag` は、使い方を知らせて終わらせる
 */
export function parseCheckArgs(args, unknownFlag) {
	let build = true;
	const names = [];
	for (const arg of args) {
		if (arg === '--no-build') build = false;
		else if (arg.startsWith('--')) unknownFlag();
		else names.push(arg);
	}
	return { build, names };
}
