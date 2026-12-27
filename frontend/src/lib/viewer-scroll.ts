/**
 * ビューアーのテキストと PDF を、キーで縦に送る (→ docs/ui.md「ビューアーの操作」)。
 * 本文の枠にフォーカスが無いと、ブラウザーはキーで枠をスクロールしないため、送る量をここで決める。
 */

import { KEY_PAN_STEP } from '#lib/viewer-zoom.ts';

/** 1画面ぶん送るときに、前の画面と重ねて残す割合。続きの行を見失わないようにするため。 */
const PAGE_RATIO = 0.875;

/** スペースで押す部品。この上のスペースは、部品に任せる。 */
const PRESSABLE = 'button, summary, [role="button"], [role="tab"]';

type ScrollBox = Pick<HTMLElement, 'clientHeight' | 'scrollHeight'>;

/** `event` のキーで縦に送る量 (px)。縦に送るキーでなければ `null`。 */
export function verticalScrollDelta(event: KeyboardEvent, box: ScrollBox): number | null {
	if (event.altKey || event.ctrlKey || event.metaKey) return null;
	const page = box.clientHeight * PAGE_RATIO;
	if (event.key === ' ') {
		if (event.target instanceof Element && event.target.closest(PRESSABLE)) return null;
		return event.shiftKey ? -page : page;
	}
	// Shift を押しながらの矢印などは、文字の選択を広げるのに使う。
	if (event.shiftKey) return null;
	if (event.key === 'ArrowUp') return -KEY_PAN_STEP;
	if (event.key === 'ArrowDown') return KEY_PAN_STEP;
	if (event.key === 'PageUp') return -page;
	if (event.key === 'PageDown') return page;
	if (event.key === 'Home') return -box.scrollHeight;
	if (event.key === 'End') return box.scrollHeight;
	return null;
}
