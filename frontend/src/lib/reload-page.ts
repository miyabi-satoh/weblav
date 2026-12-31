import { serverResponds } from '#lib/api/server-responds.ts';

const TIMEOUT_MS = 10_000;

/** 画面のファイル (JavaScript・CSS) のうち、取れなかったもの。 */
function failedFiles(): string[] {
	const failed = new Set<string>();
	const fetched = new Set<string>();
	for (const entry of performance.getEntriesByType('resource')) {
		fetched.add(entry.name);
		if ((entry as PerformanceResourceTiming).decodedBodySize === 0) failed.add(entry.name);
	}
	for (const link of document.querySelectorAll<HTMLLinkElement>('link[href]')) {
		if (!fetched.has(link.href)) failed.add(link.href);
	}
	return [...failed].filter((url) => url.startsWith(`${location.origin}/_app/immutable/`));
}

/**
 * つながらずに開けなかった画面を読み込み直す。まだつながらなければ何もしない。ブラウザーのエラーに替わると、
 * 再読み込みのボタンがない所 (ホーム画面に追加した WebLAV など) では戻れないため。
 *
 * FIX: iPhone・iPad の Safari は、取れなかった JavaScript を覚え、読み込み直しても聞き直さない (iOS 27.3 で確認)。
 * 先にキャッシュを通さずに取り直すと、1回で開ける。
 */
export async function reloadPage(reload = () => location.reload()): Promise<void> {
	if (!(await serverResponds())) return;
	await Promise.allSettled(
		failedFiles().map(async (url) => {
			const response = await fetch(url, {
				cache: 'reload',
				signal: AbortSignal.timeout(TIMEOUT_MS)
			});
			// 中身まで受け取らないと、キャッシュに入らない。
			await response.arrayBuffer();
		})
	);
	reload();
}
