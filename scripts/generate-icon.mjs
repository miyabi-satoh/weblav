// assets/icon.svg から、exeに埋め込む.ico (build.rs → winresource)・
// システムトレイ用の生RGBA (src/tray/mod.rsがinclude_bytes!で読む)・MSIX のロゴ (scripts/msix.mjs)・
// ブラウザーのタブのアイコン (frontend の favicon。SVG は元をそのまま写す)・
// スマートフォンのホーム画面に置いたときのアイコン (frontend/static の apple-touch-icon・manifest の icon) を、
// assets/tray-icon-mac.svg から macOS のメニューバー用の生RGBAを生成する。
// sharpはNode製で、Windows専用の外部ツール(Inkscape等)を要らないため、Macでもこのまま実行できる。
import { copyFile, readFile, writeFile } from 'node:fs/promises';
import sharp from 'sharp';
import { densityFor } from './icon-density.mjs';

const SVG_PATH = 'assets/icon.svg';
const MAC_TRAY_SVG_PATH = 'assets/tray-icon-mac.svg';
const FAVICON_PATH = 'frontend/src/lib/assets/favicon.svg';
const ICO_PATH = 'assets/icon.ico';
// exeに埋め込むアイコンのサイズ (Windowsの主な表示先: タスクバー・エクスプローラー各種・Alt+Tab)。
const ICO_SIZES = [16, 20, 24, 32, 48, 256];
// システムトレイ用。実際の表示は16〜32px程度だが、高DPI環境での縮小表示をきれいにするため
// 大きめに持っておく (→ src/tray/mod.rs)。
const TRAY_SIZE = 64;
// MSIX のロゴ (installer/msix/AppxManifest.xml が参照する名前と、100% 表示でのサイズ)。
const MSIX_LOGOS = [
	['StoreLogo', 50],
	['Square44x44Logo', 44],
	['Square150x150Logo', 150]
];
// ホーム画面のアイコン。iOS は 180px の apple-touch-icon を使い、Android (Chrome) は manifest の
// 192px と 512px を使う (それぞれの既定の大きさ)。
const STATIC_DIR = 'frontend/static';
const APPLE_TOUCH_ICON_SIZE = 180;
const MANIFEST_ICON_SIZES = [192, 512];
// iOS は透けた所を黒く塗り、角は自分で丸めるので、apple-touch-icon は角の外も地の色で埋める。
const ICON_BACKGROUND = '#146E6B';

async function renderPng(svg, size, { background } = {}) {
	const image = sharp(svg, { density: densityFor(size) }).resize(size, size);
	return (background ? image.flatten({ background }) : image).png().toBuffer();
}

/** `sizes` の大きさの絵を、32ビットのBMPの形で1つの.icoにまとめる。 */
async function renderIco(svg, sizes) {
	const images = await Promise.all(
		sizes.map(async (size) => icoImage(await renderRgba(svg, size), size))
	);

	// ICONDIR (6バイト) の後に、絵ごとの ICONDIRENTRY (16バイト) が並び、その後に絵が続く。
	const header = Buffer.alloc(6 + 16 * images.length);
	header.writeUInt16LE(1, 2); // 種類: アイコン
	header.writeUInt16LE(images.length, 4);
	let offset = header.length;
	for (const [index, image] of images.entries()) {
		const entry = 6 + 16 * index;
		// 幅と高さは1バイトずつで、256 は 0 で表す。
		header.writeUInt8(sizes[index] % 256, entry);
		header.writeUInt8(sizes[index] % 256, entry + 1);
		header.writeUInt16LE(1, entry + 4); // プレーン数
		header.writeUInt16LE(32, entry + 6); // 1画素のビット数
		header.writeUInt32LE(image.length, entry + 8);
		header.writeUInt32LE(offset, entry + 12);
		offset += image.length;
	}
	return Buffer.concat([header, ...images]);
}

/** 生RGBAを、.icoに入れるBMP (BITMAPINFOHEADER と、下の行から並ぶBGRA) にする。 */
function icoImage(rgba, size) {
	const header = Buffer.alloc(40);
	header.writeUInt32LE(header.length, 0);
	header.writeInt32LE(size, 4);
	header.writeInt32LE(size * 2, 8); // .icoでは、絵と透過のマスクを合わせた高さを書く
	header.writeUInt16LE(1, 12); // プレーン数
	header.writeUInt16LE(32, 14); // 1画素のビット数
	header.writeUInt32LE(rgba.length, 20);

	const pixels = Buffer.alloc(rgba.length);
	const stride = size * 4;
	for (let y = 0; y < size; y++) {
		for (let x = 0; x < stride; x += 4) {
			const from = y * stride + x;
			const to = (size - 1 - y) * stride + x;
			pixels[to] = rgba[from + 2];
			pixels[to + 1] = rgba[from + 1];
			pixels[to + 2] = rgba[from];
			pixels[to + 3] = rgba[from + 3];
		}
	}
	return Buffer.concat([header, pixels]);
}

async function renderRgba(svg, size) {
	return sharp(svg, { density: densityFor(size) })
		.resize(size, size)
		.ensureAlpha()
		.raw()
		.toBuffer();
}

async function main() {
	const svg = await readFile(SVG_PATH);

	await writeFile(ICO_PATH, await renderIco(svg, ICO_SIZES));
	console.log(`wrote ${ICO_PATH} (${ICO_SIZES.join('/')}px)`);

	const trayPath = `assets/tray-icon-${TRAY_SIZE}.rgba`;
	await writeFile(trayPath, await renderRgba(svg, TRAY_SIZE));
	console.log(`wrote ${trayPath} (${TRAY_SIZE}x${TRAY_SIZE}, raw RGBA)`);

	const macTrayPath = `assets/tray-icon-mac-${TRAY_SIZE}.rgba`;
	await writeFile(macTrayPath, await renderRgba(await readFile(MAC_TRAY_SVG_PATH), TRAY_SIZE));
	console.log(`wrote ${macTrayPath} (${TRAY_SIZE}x${TRAY_SIZE}, raw RGBA)`);

	await copyFile(SVG_PATH, FAVICON_PATH);
	console.log(`wrote ${FAVICON_PATH}`);

	await writeFile(
		`${STATIC_DIR}/apple-touch-icon.png`,
		await renderPng(svg, APPLE_TOUCH_ICON_SIZE, { background: ICON_BACKGROUND })
	);
	console.log(
		`wrote ${STATIC_DIR}/apple-touch-icon.png (${APPLE_TOUCH_ICON_SIZE}x${APPLE_TOUCH_ICON_SIZE})`
	);
	for (const size of MANIFEST_ICON_SIZES) {
		const path = `${STATIC_DIR}/icon-${size}.png`;
		await writeFile(path, await renderPng(svg, size));
		console.log(`wrote ${path} (${size}x${size})`);
	}

	for (const [name, size] of MSIX_LOGOS) {
		const path = `assets/msix/${name}.png`;
		await writeFile(path, await renderPng(svg, size));
		console.log(`wrote ${path} (${size}x${size})`);
	}
}

main();
