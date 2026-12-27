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

/** 進んでいる手順。落ちたときに、どこで落ちたかを出す */
let step = '';

function waitFor(test, seconds, label) {
	step = label;
	for (let i = 0; i < seconds * 10; i++) {
		const value = test();
		if (value) return value;
		delay(0.1);
	}
	throw new Error(`${label} が現れません`);
}

/**
 * `find(role, name)` の要素に `use` をし、真を返すまで繰り返す。候補の吹き出しが別の窓として出ると窓の番号がずれ、見つけてから
 * 使うまでの間に、要素の指す先が無くなる (-1728 か -1719)。そのときは取り直す。`done` が真なら、もう使わずに終わる
 */
function useElement(role, name, label, use, done = () => false) {
	waitFor(
		() => {
			if (done()) return true;
			const element = find(role, name);
			if (!element) return false;
			try {
				return use(element);
			} catch (error) {
				if (![-1728, -1719].includes(error.errorNumber)) throw error;
				return false;
			}
		},
		30,
		label
	);
}

/** 接続のボタンを押す。押したのに要素が無くなったと返ることがあるので、押し直す前に `done` を見て、次の窓のボタンまで押さない */
function connect(label, done) {
	useElement(
		'AXButton',
		CONNECT,
		label,
		(button) => {
			// 探している間に次の窓に替わっていれば、見つけたのはその窓のボタン
			if (!done()) button.click();
			return true;
		},
		done
	);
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

function connectAndSave() {
	mount();
	connect('サーバーの確認', () => find('AXSecureTextField') || find('AXCheckBox'));
	// 吹き出しが出る間は窓の中を読めないことがあるので、待って取り直す。パスワード欄には、初めからカーソルがある
	waitFor(() => find('AXSecureTextField'), 30, 'パスワード欄');
	useElement('AXCheckBox', undefined, '保存のチェックボックス', (save) => {
		if (!save.value()) save.click();
		return true;
	});
	// 押した直後は前の値が読めることがあり、押し直すと外れるので、オンになるのを待つだけにする
	useElement('AXCheckBox', undefined, '保存のチェックボックスがオン', (save) => save.value());

	step = 'パスワードの入力';
	se.processes.byName('NetAuthAgent').frontmost = true;
	delay(0.5);
	se.keystroke('admin');
	delay(0.5);
	useElement('AXSecureTextField', undefined, '打ったパスワード', (field) => field.value());
	connect('接続のボタン', mounted);
	waitFor(mounted, 30, 'SMB 共有');
	step = '共有の取り出し';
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
	step = '共有の取り出し';
	app.doShellScript('diskutil unmount /Volumes/weblav-e2e');
}

/** 窓ごとの、中の要素の役割と名前 */
function describeWindows() {
	return authWindows().map((item) =>
		elements(item).map((element) => {
			try {
				return `${element.role()} ${element.name()}`;
			} catch (error) {
				return `読めない (${error.errorNumber})`;
			}
		})
	);
}

try {
	connectAndSave();
} catch (error) {
	throw new Error(
		`「${step}」で落ちました: ${error.message} (${error.errorNumber})。窓: ${JSON.stringify(describeWindows())}`
	);
}
