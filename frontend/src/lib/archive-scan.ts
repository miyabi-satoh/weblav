import { client } from '#lib/api/client.ts';
import { errorDetail, errorMessage, NoResponseError, thrownMessage } from '#lib/api/errors.ts';
import { fetchOrNull } from '#lib/api/load.ts';
import type { components } from '#lib/api/schema.js';
import { formatDuration, formatNumber } from '#lib/format.ts';
import * as m from '#lib/paraglide/messages.js';

type RescanResponse = components['schemas']['RescanResponse'];
type RescanProgress = components['schemas']['RescanProgressResponse'];

export type ArchiveScanResult =
	| { ok: true; result: RescanResponse }
	| { ok: false; message: string; retryable: boolean };

/** フォルダーが無い・読めない失敗は、直すまで再スキャンしても同じになる。 */
const NOT_RETRYABLE = new Set(['archiveFolderMissing', 'archiveFolderUnreadable']);

/**
 * 進み具合を見に行く間隔 (ms)。数万件を読む NAS では1件ずつ数十ミリ秒かかるので、1秒ごとでも数字は動いて見える。
 * 1回の問い合わせはサーバーの手元の数を返すだけなので、この間隔で重ねても負荷にならない。
 */
const PROGRESS_INTERVAL_MS = 1000;

/**
 * 応答が途切れた後、進み具合を続けて見られなかったらあきらめる回数。スリープから戻った端末が Wi-Fi に
 * つながり直すまで (数秒) を待てればよい。
 */
const LOST_RESPONSE_MAX_FAILURES = 10;

/** スキャンの進み具合と、`requestId` を渡せばその要求の終わった結果。見られなければ `null` (見られなくても、スキャンそのものは続く)。 */
function fetchProgress(id: number, requestId?: number): Promise<RescanProgress | null> {
	return fetchOrNull(
		client.GET('/api/v1/contents/{id}/rescan', { params: { path: { id }, query: { requestId } } })
	);
}

/** 走っているスキャンの進み具合の文言。走っていなければ `null`。 */
function progressMessage(progress: RescanProgress): string | null {
	if (!progress.phase) return null;
	const elapsed = formatDuration(progress.elapsedSeconds);
	return progress.phase === 'listing'
		? m.archive_scan_listing_progress({ elapsed })
		: m.archive_scan_reading_progress({
				done: formatNumber(progress.done),
				total: formatNumber(progress.total),
				elapsed
			});
}

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

/**
 * スキャンの進み具合を、押したボタンの近くに出す文言として渡し続ける (→ docs/archive.md「スキャン」)。
 * 1回の応答を待ってから次を問い合わせる。重ねると応答が前後し、件数が戻って見えるため。
 * `stopWhenIdle` なら、走っていないと分かった所で止めて `true` を返す。問い合わせの失敗では止めない
 * (一度の失敗で待つのをやめると、走っている間にボタンを押させてしまうため)。
 * 止められた後は何も渡さない。
 */
async function pollProgress(
	id: number,
	onProgress: (message: string) => void,
	signal: AbortSignal,
	stopWhenIdle: boolean
): Promise<boolean> {
	while (!signal.aborted) {
		await sleep(PROGRESS_INTERVAL_MS);
		if (signal.aborted) break;
		const progress = await fetchProgress(id);
		if (signal.aborted) break;
		if (progress === null) continue;
		const message = progressMessage(progress);
		if (message !== null) onProgress(message);
		else if (stopWhenIdle) return true;
	}
	return false;
}

/**
 * 走っているスキャンがあれば、終わるまで進み具合を渡し続けて待つ。走り終えたのを見届けたかを返す。
 * スキャンは画面を閉じても続くので、開き直した画面が、終わるまで押させずに待つため。
 * `signal` で止めると、見届けずに `false` を返し、表示も消させない (後から始めた表示を消さないため)。
 */
export async function waitForRunningScan(
	id: number,
	onProgress: (message: string | undefined) => void,
	signal: AbortSignal
): Promise<boolean> {
	const progress = await fetchProgress(id);
	const first = progress && progressMessage(progress);
	if (first === null || signal.aborted) return false;
	onProgress(first);
	try {
		return await pollProgress(id, onProgress, signal, true);
	} finally {
		if (!signal.aborted) onProgress(undefined);
	}
}

/**
 * 走っているスキャンに中止を頼む。止まると、スキャンを始めた側に `cancelled` の結果が返る。
 * 頼めなかったら投げる (スキャンは続くので、押し直せるようにするため)。
 */
export async function cancelScan(id: number): Promise<void> {
	const { response } = await client.DELETE('/api/v1/contents/{id}/rescan', {
		params: { path: { id } }
	});
	if (!response.ok) throw new Error(`cancel failed: ${response.status}`);
}

/** 断られた応答の本文から、画面に出す失敗を作る。 */
function failedScan(error: unknown): ArchiveScanResult {
	const kind = errorDetail(error)?.kind;
	return {
		ok: false,
		message: errorMessage(error),
		retryable: kind === undefined || !NOT_RETRYABLE.has(kind)
	};
}

/**
 * 応答の途切れた再スキャンを終わるまで見て、その結果を返す。スキャンはサーバーで続くので、途切れただけで
 * 失敗と伝えないため。スキャンがサーバーに届いていない・サーバーにつながらないなら `null`。
 */
async function waitForLostResult(
	id: number,
	requestId: number,
	onProgress: (message: string) => void
): Promise<ArchiveScanResult | null> {
	let failures = 0;
	while (failures < LOST_RESPONSE_MAX_FAILURES) {
		const progress = await fetchProgress(id, requestId);
		if (progress === null) {
			failures++;
		} else {
			failures = 0;
			const finished = progress.finished;
			if (finished) {
				return finished.result ? { ok: true, result: finished.result } : failedScan(finished.error);
			}
			const message = progressMessage(progress);
			if (message === null) return null;
			onProgress(message);
		}
		await sleep(PROGRESS_INTERVAL_MS);
	}
	return null;
}

/**
 * アーカイブを再スキャンする。失敗は投げずに、画面に出す文言にして返す。
 *
 * 作成・場所の変更の直後にも呼ぶ (→ docs/archive.md「スキャン」)。その場合は作成・保存が
 * 済んだ後の失敗なので、呼び出し側が「保存はできた」ことと分けて伝える。
 */
export async function rescanArchive(
	id: number,
	onProgress: (message: string | undefined) => void
): Promise<ArchiveScanResult> {
	// 最初の問い合わせを間隔の後にするので、すぐ終わるスキャンでは何も出さない。
	const progress = new AbortController();
	// `crypto.randomUUID()` は、LAN の http で開いた画面では使えない。
	const requestId = Math.floor(Math.random() * Number.MAX_SAFE_INTEGER);
	void pollProgress(id, onProgress, progress.signal, false);
	try {
		const { data, error, response } = await client.POST('/api/v1/contents/{id}/rescan', {
			params: { path: { id }, query: { requestId } }
		});
		// リバースプロキシが、待つ上限 (nginx の既定は60秒) で打ち切った。スキャンは続いている。
		if (response.status === 504) throw new NoResponseError('gateway timeout');
		if (!response.ok || !data) return failedScan(error);
		return { ok: true, result: data };
	} catch (e) {
		if (e instanceof NoResponseError) {
			progress.abort();
			const result = await waitForLostResult(id, requestId, onProgress);
			if (result !== null) return result;
		}
		return { ok: false, message: thrownMessage(e), retryable: true };
	} finally {
		progress.abort();
		onProgress(undefined);
	}
}
