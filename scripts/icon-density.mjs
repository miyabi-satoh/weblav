// assets の SVG のアイコン (viewBox が 32×32) を sharp で描くときの density。generate-icon.mjs と mac-app.mjs が使う。
// sharp の既定の density (72dpi) は viewBox の数値をそのまま px として扱うので、32px 相当を `size` px へ
// 引き伸ばすには 72 * (size / 32) を指定する。
const BASE_SIZE = 32;
const BASE_DENSITY = 72;

export function densityFor(size) {
	return Math.round(BASE_DENSITY * (size / BASE_SIZE));
}
