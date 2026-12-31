import audioExtensions from '#lib/audio-extensions.json';
import { parseHttpUrl } from '#lib/http-url.ts';

/** ファイル名の拡張子 (小文字、ドットを除く)。ドットが無ければ `undefined`。 */
export function fileExtension(fileName: string): string | undefined {
	const dot = fileName.lastIndexOf('.');
	return dot < 0 ? undefined : fileName.slice(dot + 1).toLowerCase();
}

// 一覧は、サーバーがシャッフルで音声の行を選ぶとき (`archive_index::AUDIO_EXTENSIONS`) と同じファイル。
// 片方だけ変えると、画面が鳴らす行とサーバーが混ぜる行が食い違うので、テストで揃える。
const AUDIO_EXTENSIONS = new Set<string>(audioExtensions);

/**
 * ファイル名の拡張子から、ページ内で再生すべき音声ファイルかを判定する。
 *
 * 振り分けはファイルの種類(拡張子→MIME)で決まり、コンテンツの種類には依存しない
 * (→ docs/ui.md「音声のページ内プレイヤー」)。配信の MIME の判定 (`mime_guess` crate) とは別の簡易な判定で、
 * ズレても「新規タブで開くか、ページ内再生するか」の振り分けにとどまる (配信は同じダウンロードの口)。
 */
export function isAudioFileName(fileName: string): boolean {
	const extension = fileExtension(fileName);
	return extension !== undefined && AUDIO_EXTENSIONS.has(extension);
}

/** HTML のファイルか。HTML ページとして開くフォルダーの一覧 (`html_pages::pages_in`) と揃える。 */
export function isHtmlFileName(fileName: string): boolean {
	const extension = fileExtension(fileName);
	return extension === 'html' || extension === 'htm';
}

/**
 * ページ内のビューアーで開く、音声と PhotoSwipe で開く画像のほかのファイル
 * (→ docs/ui.md「PDF・動画・テキストのビューアー」)。
 */
export type ViewerFileKind = 'pdf' | 'video' | 'image' | 'office' | 'text' | 'embed';

// 動画と画像は、表示できるかがブラウザーによる形式も入れる (mov・HEIC など)。表示できなければ、
// ビューアーが「読めなかったとき」の案内を出す。wmv・avi のように、どのブラウザーでも表示できない形式は入れない。
// 画像は、サーバーが大きさを読めず PhotoSwipe で開けないものだけ (→ docs/ui.md「画像のプレビュー」)。
// 音声とこの一覧の拡張子は、サーバーの `src/api/text_files.rs` (`KIND_BY_EXTENSION`) と揃える。
// サーバーは、ここで種類の決まるファイルを `isText` にしない。
const VIEWER_EXTENSIONS: Record<string, ViewerFileKind> = {
	pdf: 'pdf',
	mp4: 'video',
	m4v: 'video',
	webm: 'video',
	mov: 'video',
	heic: 'image',
	heif: 'image',
	avif: 'image',
	tif: 'image',
	tiff: 'image',
	docx: 'office',
	xlsx: 'office',
	pptx: 'office'
};

/** リンクの一覧のファイル (→ docs/ui.md「リンクの一覧のファイル」)。サーバーの `LINKS_FILE_SUFFIX` と揃える。 */
const LINKS_FILE_SUFFIX = '.links.toml';

export function isLinksFileName(fileName: string): boolean {
	return fileName.toLowerCase().endsWith(LINKS_FILE_SUFFIX);
}

/**
 * `isText` は、サーバーが中身を見てテキストと判定したか (一覧の API の `isText`)。
 * リンクの一覧のファイルはテキストでも、ビューアーでなく一覧の画面で開く。その画面が無い所 (共有の中) では
 * `linksPage` を偽にし、ほかのテキストと同じく開く。
 */
export function viewerFileKind(
	fileName: string,
	isText: boolean,
	linksPage = true
): ViewerFileKind | undefined {
	if (linksPage && isLinksFileName(fileName)) return undefined;
	const extension = fileExtension(fileName);
	const kind = extension === undefined ? undefined : VIEWER_EXTENSIONS[extension];
	return kind ?? (isText ? 'text' : undefined);
}

/**
 * URL のファイルで、ビューアーの画像として開く拡張子。サーバーの `thumbnails` の `IMAGE_EXTENSIONS` と揃える。
 * URL のファイルは大きさを読まないので、PhotoSwipe でなくビューアーで開く (→ docs/ui.md「URL のファイル」)。
 */
const REMOTE_IMAGE_EXTENSIONS = new Set(['jpg', 'jpeg', 'png', 'gif', 'webp', 'bmp']);

export type RemoteFileKind = ViewerFileKind | 'audio';

/** URL のホスト名。ページのタイトルが取れないリンクの題にする。読めない URL はそのまま返す。 */
export function urlHost(url: string): string {
	try {
		return new URL(url).host;
	} catch {
		return url;
	}
}

/** URL のパスの最後の部分を戻したファイル名。http・https でない・読めない URL は `undefined`。 */
export function remoteFileName(url: string): string | undefined {
	const parsed = parseHttpUrl(url);
	if (parsed === undefined) return undefined;
	const last = parsed.pathname.split('/').pop() ?? '';
	try {
		return decodeURIComponent(last);
	} catch {
		return undefined;
	}
}

/**
 * LAN の相手を指す URL か (IP が公開アドレスでない・`.local`・ドットの無い名前)。サーバーは公開アドレスにだけ
 * つなぐので、中継しない。名前を引いた先が LAN のものはここでは見分けられず、ビューアーの読めなかったときの
 * 案内から、元の URL を新しいタブで開く。
 */
export function isLanUrl(url: string): boolean {
	let host: string;
	try {
		host = new URL(url).hostname.toLowerCase();
	} catch {
		return false;
	}
	if (host.startsWith('[')) {
		const v6 = host.slice(1, -1);
		return v6 === '::1' || /^f[cd]/.test(v6) || /^fe[89ab]/.test(v6);
	}
	const v4 = host.split('.').map(Number);
	if (v4.length === 4 && v4.every((part) => Number.isInteger(part) && part >= 0 && part <= 255)) {
		const [a, b] = v4;
		return (
			a === 0 ||
			a === 10 ||
			a === 127 ||
			(a === 100 && b >= 64 && b <= 127) ||
			(a === 169 && b === 254) ||
			(a === 172 && b >= 16 && b <= 31) ||
			(a === 192 && b === 168)
		);
	}
	return !host.includes('.') || host.endsWith('.local');
}

/**
 * `link` コンテンツの URL を、サーバーの中継を通してプレイヤー・ビューアーで開くなら、その種類
 * (→ docs/ui.md「URL のファイル」)。URL の拡張子で開き方の決まるファイルだけで、サーバーの
 * `remote_file::relayed_file_name` と揃える。LAN の URL と、それ以外のページは `undefined`。
 * 拡張子で決まらない URL も、相手の応答で決まることがある (→ `remoteFile`)。
 */
export function remoteFileKind(url: string): RemoteFileKind | undefined {
	if (isLanUrl(url)) return undefined;
	const fileName = remoteFileName(url);
	return fileName === undefined ? undefined : kindByExtension(fileName);
}

function kindByExtension(fileName: string): RemoteFileKind | undefined {
	if (isAudioFileName(fileName)) return 'audio';
	const extension = fileExtension(fileName);
	if (extension === undefined) return undefined;
	if (REMOTE_IMAGE_EXTENSIONS.has(extension)) return 'image';
	return VIEWER_EXTENSIONS[extension];
}

/**
 * サーバーが相手の `Content-Type` から決めるテキストの拡張子。サーバーの `remote_file::EXTENSION_BY_CONTENT_TYPE` と揃える。
 * URL の拡張子だけでは、テキストかを決めない (フォルダーのファイルも、拡張子でなく中身で決めているため)。
 */
const REMOTE_TEXT_EXTENSIONS = new Set(['txt', 'md', 'csv']);

export type RemoteFile = { kind: RemoteFileKind; fileName: string };

/**
 * `link` コンテンツの URL を、ファイルの行・プレイヤー・ビューアーで開くなら、その種類とファイル名
 * (→ docs/ui.md「URL のファイル」)。URL の拡張子で決まらなければ、サーバーがリンクの情報を取ったときに
 * 相手の応答から決めた名前 (`LinkPreview` の `fileName`) で決める。どちらでも決まらなければ `undefined` (リンクのカード)。
 */
export function remoteFile(url: string, decidedName?: string | null): RemoteFile | undefined {
	const urlKind = remoteFileKind(url);
	// 種類が決まったなら、URL からファイル名が取れている。
	if (urlKind) return { kind: urlKind, fileName: remoteFileName(url)! };
	if (isLanUrl(url) || !decidedName) return undefined;
	const extension = fileExtension(decidedName);
	const kind =
		kindByExtension(decidedName) ??
		(extension !== undefined && REMOTE_TEXT_EXTENSIONS.has(extension) ? 'text' : undefined);
	return kind && { kind, fileName: decidedName };
}
