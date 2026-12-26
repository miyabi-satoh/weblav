// VM の中の共有 (prepare.sh) に初めてつなぎ、OS の出す確認とパスワードの窓に答えて、キーチェーンに保存させる。
// 2回目は窓なしでつながることまで確かめる。パスワードは、公開の画像の既定のもの
const app = Application.currentApplication();
app.includeStandardAdditions = true;
const se = Application('System Events');
const url = 'smb://admin@localhost:10445/weblav-e2e';
const CONNECT = /^(接続|Connect)$/;

/** 窓を出すプロセスは、つなぎ始めてから起動する。まだ無ければ空 */
function authWindows() {
	try {
		return se.processes.byName('NetAuthAgent').windows();
	} catch {
		return [];
	}
}

function elements(window) {
	try {
		return window.entireContents();
	} catch {
		return [];
	}
}

function find(role, name) {
	return authWindows()
		.flatMap((item) => elements(item))
		.find((element) => {
			try {
				return (
					(element.role() === role || element.subrole() === role) &&
					(!name || name.test(element.name()))
				);
			} catch {
				return false;
			}
		});
}

function waitFor(test, seconds, label) {
	for (let i = 0; i < seconds * 10; i++) {
		const value = test();
		if (value) return value;
		delay(0.1);
	}
	throw new Error(`${label} が現れません`);
}

function mount() {
	app.doShellScript(`osascript -e 'mount volume "${url}"' >/tmp/weblav-mount.log 2>&1 &`);
}

function mounted() {
	try {
		app.doShellScript("mount | grep -F '/Volumes/weblav-e2e '");
		return true;
	} catch {
		return false;
	}
}

mount();
waitFor(() => find('AXButton', CONNECT), 30, 'サーバーの確認').click();
// 候補の吹き出しが別の窓として出て窓の番号がずれるので、要素は使う直前に取り直す。吹き出しが出る間は窓の中を読めない
// ことがあるので、取り直すときも待つ。パスワード欄には、初めからカーソルがある
waitFor(() => find('AXSecureTextField'), 30, 'パスワード欄');
const save = waitFor(() => find('AXCheckBox'), 30, '保存のチェックボックス');
if (!save.value()) save.click();
se.processes.byName('NetAuthAgent').frontmost = true;
delay(0.5);
se.keystroke('admin');
delay(0.5);
if (!waitFor(() => find('AXSecureTextField'), 30, 'パスワード欄').value())
	throw new Error('パスワードを打てませんでした');
waitFor(() => find('AXButton', CONNECT), 30, '接続のボタン').click();
waitFor(mounted, 30, 'SMB 共有');
app.doShellScript('diskutil unmount /Volumes/weblav-e2e');
mount();
waitFor(
	() => {
		if (authWindows().length) throw new Error('SMB の再接続で認証の窓が出ました');
		return mounted();
	},
	20,
	'SMB 共有の再接続'
);
app.doShellScript('diskutil unmount /Volumes/weblav-e2e');
