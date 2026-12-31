import { afterEach, expect, it, vi } from 'vitest';
import { viewerSwipe } from './viewer-swipe.ts';

afterEach(() => vi.restoreAllMocks());

/** `node` の上で、1本の指を左へ幅いっぱい払う。 */
function swipeLeft(node: HTMLElement) {
	const send = (type: string, clientX?: number) =>
		node.dispatchEvent(
			new TouchEvent(type, {
				bubbles: true,
				cancelable: true,
				touches:
					clientX === undefined
						? []
						: [new Touch({ identifier: 1, target: node, clientX, clientY: 100 })]
			})
		);
	send('touchstart', 300);
	send('touchmove', 200);
	send('touchmove', 20);
	send('touchend');
}

it('払うと次へ移るが、ブラウザーで画面を拡大している間は移らない', () => {
	const node = document.createElement('div');
	node.style.width = '320px';
	document.body.append(node);
	const move = vi.fn();
	const detach = viewerSwipe({ canMove: () => true, move })(node);
	try {
		const scale = vi.spyOn(window.visualViewport!, 'scale', 'get').mockReturnValue(2);
		swipeLeft(node);
		expect(move).not.toHaveBeenCalled();
		expect(node.style.transform).toBe('');

		scale.mockReturnValue(1);
		swipeLeft(node);
		expect(move).toHaveBeenCalledExactlyOnceWith(1);
	} finally {
		detach?.();
		node.remove();
	}
});
