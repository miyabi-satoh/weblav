/** H.264 の動画と AAC の音声。スマートフォンやカメラの動画の、ほとんどの形式。 */
const COMMON_VIDEO = 'video/mp4; codecs="avc1.42E01E, mp4a.40.2"';

/**
 * `<video>`・`<audio>` の要素が働くか。Linux のアプリのウィンドウは、音を出す部品がコンピューターに無いと、
 * これらを何もしない要素にする (→ docs/architecture.md「アプリのウィンドウ」)。そのときは `error` のイベントも届かない。
 */
export function mediaElementWorks(element: HTMLElement): boolean {
	return 'play' in element;
}

/**
 * 再生に要るソフトウェアが、このコンピューターに無いか。再生できなかったときに、入れ方を案内するかを決めるのに使う。
 * 調べるのはアプリのウィンドウだけ。Linux では、コンピューターに入っているものを使って再生するため。
 */
export function playbackSoftwareMissing(windowSession: boolean): boolean {
	if (!windowSession) return false;
	const video = document.createElement('video');
	return !mediaElementWorks(video) || video.canPlayType(COMMON_VIDEO) === '';
}
