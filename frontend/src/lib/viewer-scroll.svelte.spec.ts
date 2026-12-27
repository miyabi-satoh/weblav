import { expect, it } from 'vitest';
import { verticalScrollDelta } from './viewer-scroll.ts';

const box = { clientHeight: 800, scrollHeight: 5000 };

function delta(key: string, init: KeyboardEventInit = {}, target: Element = document.body) {
	const event = new KeyboardEvent('keydown', { key, ...init, bubbles: true });
	target.dispatchEvent(event);
	return verticalScrollDelta(event, box);
}

it('ページと同じキーで縦に送る', () => {
	expect(delta('ArrowDown')).toBe(80);
	expect(delta('ArrowUp')).toBe(-80);
	expect(delta(' ')).toBe(700);
	expect(delta(' ', { shiftKey: true })).toBe(-700);
	expect(delta('PageDown')).toBe(700);
	expect(delta('PageUp')).toBe(-700);
	expect(delta('Home')).toBe(-5000);
	expect(delta('End')).toBe(5000);
});

it('ほかの操作に使うキーは送らない', () => {
	expect(delta('ArrowRight')).toBeNull();
	expect(delta('a')).toBeNull();
	expect(delta('ArrowDown', { shiftKey: true })).toBeNull();
	expect(delta('ArrowDown', { altKey: true })).toBeNull();
	expect(delta('Home', { metaKey: true })).toBeNull();
	const button = document.createElement('button');
	document.body.append(button);
	try {
		expect(delta(' ', {}, button)).toBeNull();
		expect(delta('PageDown', {}, button)).toBe(700);
	} finally {
		button.remove();
	}
});
