/**
 * 型ごとの、WebLAV で扱うふつうの中身。コーデックまで渡さないと、再生できるかが分からない型だけを持つ。
 * ここに無い型は、型の名前だけで聞く。
 */
const USUAL_CODECS: Record<string, string> = {
	'video/mp4': 'video/mp4; codecs="avc1.42E01E, mp4a.40.2"',
	'video/x-m4v': 'video/mp4; codecs="avc1.42E01E, mp4a.40.2"',
	'video/quicktime': 'video/mp4; codecs="avc1.42E01E, mp4a.40.2"',
	'video/webm': 'video/webm; codecs="vp9, opus"',
	'audio/mp4': 'audio/mp4; codecs="mp4a.40.2"',
	'audio/aac': 'audio/mp4; codecs="mp4a.40.2"',
	'audio/ogg': 'audio/ogg; codecs="opus"'
};

/** 型の問い合わせを待つ上限。外れたディスクや NAS のファイルは、応答がないまま待たされることがあるため。 */
const TIMEOUT_MS = 5000;

/** どのコンピューターでも WebKit が再生できない型 (→ src/api/contents.rs `mime_for`)。ソフトウェアを入れても変わらない。 */
const NEVER_PLAYS = ['audio/x-ms-wma'];

/**
 * `<video>`・`<audio>` の要素が働くか。Linux のアプリのウィンドウは、音を出す部品がコンピューターに無いと、
 * これらを何もしない要素にする (→ docs/architecture.md「アプリのウィンドウ」)。そのときは `error` のイベントも届かない。
 */
export function mediaElementWorks(element: HTMLElement): boolean {
	return 'play' in element;
}

/**
 * `src` を再生できなかったのは、再生に要るソフトウェアがこのコンピューターに無いためか。入れ方を案内するかを決めるのに使う。
 * 調べるのはアプリのウィンドウだけ。Linux では、コンピューターに入っているものを使って再生するため。
 * ファイルが無い・サーバーが応答しないなど、ほかの理由のときは false。
 */
export async function playbackSoftwareMissing(
	windowSession: boolean,
	src: string
): Promise<boolean> {
	if (!windowSession) return false;
	const video = document.createElement('video');
	if (!mediaElementWorks(video)) return true;
	try {
		const response = await fetch(src, {
			method: 'HEAD',
			signal: AbortSignal.timeout(TIMEOUT_MS)
		});
		const type = response.headers.get('content-type')?.split(';')[0].trim() ?? '';
		if (!response.ok || !/^(audio|video)\//.test(type) || NEVER_PLAYS.includes(type)) return false;
		return video.canPlayType(USUAL_CODECS[type] ?? type) === '';
	} catch {
		return false;
	}
}
