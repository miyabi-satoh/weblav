/**
 * 画像のビューアーと PDF のビューアーで共有する倍率と、キーで動かす量 (→ docs/ui.md「ビューアーの操作」)。
 * 倍率の 1 は、画像は元の画素、PDF は実寸。
 */

/**
 * 倍率の段階。Chrome の PDF ビューアーと同じ Blink の段
 * (`third_party/blink/common/page/page_zoom.cc` の `kPresetBrowserZoomFactors`)。
 * ボタンはこの段を1つずつ移り、ピンチとダブルタップは両端の間で変える。
 */
export const ZOOM_STEPS = [
	0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3, 4, 5
];

/** 拡大の上限 (500%)。 */
export const MAX_ZOOM = ZOOM_STEPS[ZOOM_STEPS.length - 1];

/** ダブルタップで寄せる倍率 (合わせた大きさに対して)。PhotoSwipe の既定の `secondaryZoomLevel` と同じ3倍。 */
export const DOUBLE_TAP_ZOOM = 3;

/** 倍率を比べるときに同じとみなす差。浮動小数の誤差で、同じ段や上限を越えた・届かないと見誤らないため。 */
export const ZOOM_EPSILON = 0.00001;

/** 矢印のキー1回で動かす量 (px)。拡大している間の左右と、テキストと PDF の上下に使う。PhotoSwipe が上下キーで動かすのと同じ。 */
export const KEY_PAN_STEP = 80;

/** 合わせた大きさとみなす差。PDF の倍率は pdf.js が小数2桁に丸めるため。 */
export const FIT_TOLERANCE = 0.01;

/**
 * ボタンで移る先の段。`direction` の向きで `level` の次の段を返し、`min`〜`MAX_ZOOM` に収める。
 * 画像は合わせた大きさより小さくしないので、`min` に合わせた大きさを渡す。
 */
export function nextZoomStep(level: number, direction: 1 | -1, min = ZOOM_STEPS[0]): number {
	const steps = direction === 1 ? ZOOM_STEPS : [...ZOOM_STEPS].reverse();
	const step =
		steps.find((value) =>
			direction === 1 ? value > level + ZOOM_EPSILON : value < level - ZOOM_EPSILON
		) ?? (direction === 1 ? MAX_ZOOM : min);
	return Math.min(Math.max(step, min), MAX_ZOOM);
}

/** Ctrl を押しながらのホイール (トラックパッドのピンチも) で掛ける倍率。PhotoSwipe (5.4.4) の `_onWheel` と同じ式。 */
export function wheelZoomFactor(event: WheelEvent): number {
	const factor = event.deltaMode === 1 ? 0.05 : event.deltaMode ? 1 : 0.002;
	return 2 ** (-event.deltaY * factor);
}
