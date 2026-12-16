/**
 * 指の1回のタップで、ビューアーの上部のバーと前後の矢印を隠しているか (→ docs/ui.md「ビューアーの操作」)。
 * 画像のビューアーとファイルのビューアーで1つを持ち、前後に移っても、ビューアーをまたいでも隠したままにする
 * (iOS の写真と同じ)。一覧の行や URL から開き直したら出す (→ #lib/viewer-items.ts)。
 */

let hidden = $state(false);

export const viewerBars = {
	get hidden() {
		return hidden;
	},
	set hidden(value: boolean) {
		hidden = value;
	}
};

/**
 * 前後の矢印を出す端末か。タッチの端末では、マウスがあると分かるまで出さない (スワイプで移るため)。
 * PhotoSwipe (5.4.4) と同じ判定で、タッチに対応していないか、ポインターでホバーできる (`any-hover: hover`) ならマウスがあるとみなす。
 * マウスで押したときも出す (→ `file-viewer.svelte`)。
 */
export function hasMouse(): boolean {
	const supportsTouch =
		'ontouchstart' in window || (!!window.PointerEvent && navigator.maxTouchPoints > 1);
	return !supportsTouch || matchMedia('(any-hover: hover)').matches;
}
