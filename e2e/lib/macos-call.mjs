// 画面を描く WindowServer を待って、戻らなくなることがあるコマンド (screencapture・osascript・open) を、上限つきで呼ぶ。
// VM の WindowServer は、仮想の GPU のドライバーの呼び出しから戻らなくなることがあり、そうなると同じ VM では
// 実行し直しても通らない。上限を過ぎたら画面が止まっていないかを確かめ、止まっていれば確認の全体を終わらせる
// (→ e2e/README.md「macOS の確認」)。
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';

const execFileAsync = promisify(execFile);

/** 画面が止まったときの終了コード。vm-checks の流し手 (vm.sh) と揃える */
export const SCREEN_STOPPED_CODE = 124;
/** 混んだ Mac の VM で、ふつうにかかる時間より長くする */
const CALL_LIMIT_MS = 60_000;

const WINDOW_LIST = `ObjC.import('CoreGraphics'); $.CGWindowListCopyWindowInfo($.kCGWindowListOptionOnScreenOnly, 0); 0;`;

const timedOut = (error) => error.killed === true && error.code === null;

/** WindowServer が、ウィンドウの一覧の問い合わせに答えるか。時間切れのほかの失敗は、答えたとみなす */
async function screenAnswers() {
	try {
		await execFileAsync('osascript', ['-l', 'JavaScript', '-e', WINDOW_LIST], {
			timeout: CALL_LIMIT_MS,
			killSignal: 'SIGKILL'
		});
		return true;
	} catch (error) {
		return !timedOut(error);
	}
}

/** 後片付けも WindowServer を待って止まるので、流さずに終わる。VM の複製は、流し手が消す */
function exitForStoppedScreen(error) {
	console.error(
		`VM の画面 (WindowServer) が止まったので、残りを流さずに終わります。同じ VM で実行し直しても通りません: ${error.stack}`
	);
	process.exit(SCREEN_STOPPED_CODE);
}

/**
 * コマンドを流して出力を返す。`timeout` を過ぎたら止め、画面が止まっていれば確認の全体を終わらせ、
 * 止まっていなければ (WebLAV が固まったなど) ふつうの失敗として投げる
 */
export async function callWithLimit(
	command,
	args,
	{ timeout = CALL_LIMIT_MS, ...options } = {},
	{ answers = screenAnswers, giveUp = exitForStoppedScreen } = {}
) {
	try {
		return await execFileAsync(command, args, { ...options, timeout, killSignal: 'SIGKILL' });
	} catch (error) {
		if (!timedOut(error)) throw error;
		const overdue = new Error(`${command} が ${timeout}ms たっても戻らない`);
		if (!(await answers())) giveUp(overdue);
		throw overdue;
	}
}
