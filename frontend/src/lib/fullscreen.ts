/** 全画面にしている要素。iPadOS 16.4 より前の Safari は、接頭辞の付いたものしか持たない。 */
export function fullscreenElement(): Element | null {
	const doc = document as Document & { webkitFullscreenElement?: Element | null };
	return doc.fullscreenElement ?? doc.webkitFullscreenElement ?? null;
}
