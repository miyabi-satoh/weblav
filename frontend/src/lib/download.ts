/** `href` をブラウザーに保存させる。`fileName` が空なら、サーバーが付けた名前で保存する。 */
export function startDownload(href: string, fileName: string): void {
	const link = document.createElement('a');
	link.href = href;
	link.download = fileName;
	link.click();
}
