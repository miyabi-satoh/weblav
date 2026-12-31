import path from 'node:path';

// MSIX 版の確認 (`msix/*.test.mjs`) を、どこで流すか (→ e2e/README.md「MSIX 版の確認」)。
// 画面・マウス・フォーカスを使うものは、Hyper-V の VM の中で流す (`just msix-check-vm`)。ホストの入力を奪わないため。
// 手元に残すのは、VM では流せないものだけ。

/**
 * VM の中で流す (msix-vm-run.mjs が VM に写し、VM の中の msix-run.mjs が流す)。流すのはこの順で、指定の順によらない。
 * package は最後に置く。package は前の版 (別のフォルダー) を先に起動し、Windows はトレイのアイコンの GUID を、最初に登録した
 * 実行ファイルのパスに結び付ける。試しの署名のパッケージでは、パスが変わると登録を引き継がない (同じ会社の Authenticode の署名の
 * ときだけ引き継ぐ。NOTIFYICONDATA の guidItem の Troubleshooting)。tray が後だと、新しい版のアイコンが GUID なしで登録され、GUID で引く確認 (アイコンの数など) が落ちる
 */
export const VM_TESTS = ['folders', 'mdns', 'offline', 'tray', 'window', 'package'];

/**
 * 手元で流すもの (`just msix-check`) と、それが使う MSIX を作る just のレシピ (`--no-build` で、古くないかを見る印の名前。
 * lib/build-freshness.mjs)。流すのもこの順 (UAC の確かめの窓を、
 * 数分かかる wack の後に出さないよう、nas を先にする)。
 * WACK は管理者の権限が要り UAC の確かめの窓を出す (VM の中の窓は押せない)。
 * NAS は LAN の実物の NAS を使い、ファイアウォールの規則で止めるのに UAC の確かめの窓を出す。
 * wack が見る配る形の MSIX (dist/) は `just msix-check-build` では作らないので、レシピを分ける
 */
export const HOST_BUILDS = { nas: 'msix-check-build', wack: 'msix-check' };
export const HOST_TESTS = Object.keys(HOST_BUILDS);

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
