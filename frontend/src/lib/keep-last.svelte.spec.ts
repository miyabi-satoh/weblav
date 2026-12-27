import { flushSync } from 'svelte';
import { describe, expect, it } from 'vitest';
import { keepLast } from './keep-last.svelte.ts';

describe('keepLast', () => {
	it('keeps the last value after it is cleared and follows the next one', () => {
		let current = $state<string | null>(null);
		const cleanup = $effect.root(() => {
			const shown = keepLast(() => current);
			// 画面と同じく、読み続けている間の値を見る。
			let seen: string | null | undefined;
			$effect(() => {
				seen = shown.value;
			});
			flushSync();
			expect(seen).toBeNull();
			for (const [next, expected] of [
				['a', 'a'],
				[null, 'a'],
				['b', 'b']
			] as const) {
				current = next;
				flushSync();
				expect(seen).toBe(expected);
			}
		});
		cleanup();
	});
});
