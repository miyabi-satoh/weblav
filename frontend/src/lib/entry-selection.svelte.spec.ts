import { flushSync } from 'svelte';
import { describe, expect, it } from 'vitest';
import { EntrySelection } from './entry-selection.svelte';

const rows = ['a', 'b', 'c'].map((path) => ({ path }));

/** 場所を変えられる選択を、effect の中で作って渡す。 */
function withSelection(run: (selection: EntrySelection, moveTo: (place: string) => void) => void) {
	let place = $state({ path: '教材' });
	const cleanup = $effect.root(() => {
		const selection = new EntrySelection(() => place.path);
		flushSync();
		run(selection, (path) => {
			place = { path };
			flushSync();
		});
	});
	cleanup();
}

describe('EntrySelection', () => {
	it('picks only the rows that are shown', () => {
		withSelection((selection) => {
			selection.start();
			selection.setAll(rows, true);
			selection.set('b', false);
			expect(selection.pick(rows)).toEqual([{ path: 'a' }, { path: 'c' }]);
			// 絞り込みで隠れた・取り直して消えたものは、選んだものに数えない。
			expect(selection.pick(rows.slice(0, 2))).toEqual([{ path: 'a' }]);
		});
	});

	it('ends when the list moves to another place, but not when the same place is loaded again', () => {
		withSelection((selection, moveTo) => {
			selection.start();
			selection.set('a', true);
			moveTo('教材');
			expect(selection.active).toBe(true);
			expect(selection.has('a')).toBe(true);

			moveTo('教材/英検');
			expect(selection.active).toBe(false);
			moveTo('教材');
			expect(selection.active).toBe(false);
			expect(selection.has('a')).toBe(false);
		});
	});

	it('starts with nothing picked', () => {
		withSelection((selection) => {
			selection.start();
			selection.set('a', true);
			selection.stop();
			selection.start();
			expect(selection.pick(rows)).toEqual([]);
		});
	});
});
