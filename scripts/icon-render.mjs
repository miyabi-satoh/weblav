// assets の SVG のアイコン (viewBox が 32×32) を sharp で描く。generate-icon.mjs と mac-app.mjs が使う。
import sharp from 'sharp';

// sharp の既定の density (72dpi) は viewBox の数値をそのまま px として扱うので、32px 相当を `size` px へ
// 引き伸ばすには 72 * (size / 32) を指定する。
const BASE_SIZE = 32;
const BASE_DENSITY = 72;

/** `svg` を `size` px 四方で描いた sharp の画像。書き出す形は呼ぶ側が決める */
export function renderSvg(svg, size) {
	const density = Math.round(BASE_DENSITY * (size / BASE_SIZE));
	return sharp(svg, { density }).resize(size, size);
}
