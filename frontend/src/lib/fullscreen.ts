/** Safari の接頭辞付きの全画面。iPadOS と macOS の Safari 16.4 より前は、接頭辞付きしか無い。 */
export type WebkitDocument = Document & {
	webkitFullscreenEnabled?: boolean;
	webkitFullscreenElement?: Element | null;
	webkitExitFullscreen?: () => void;
};

/** 全画面にしている要素。無ければ null。 */
export function fullscreenElement(): Element | null {
	const doc = document as WebkitDocument;
	return doc.fullscreenElement ?? doc.webkitFullscreenElement ?? null;
}

/** 全画面をやめる。全画面でなければ何もしない。 */
export function exitFullscreen(): void {
	const doc = document as WebkitDocument;
	if (doc.fullscreenElement) void doc.exitFullscreen();
	else if (doc.webkitFullscreenElement) doc.webkitExitFullscreen?.();
}
