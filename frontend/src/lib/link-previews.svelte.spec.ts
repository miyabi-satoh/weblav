import { expect, it } from 'vitest';
import { splitRefresh } from './link-previews.svelte.ts';

it('サーバーが1回に受け取れる 200 件ずつに分ける', () => {
	const contentIds = Array.from({ length: 401 }, (_, i) => i);
	const parts = splitRefresh({ contentIds });
	expect(parts.map((part) => part.contentIds.length)).toEqual([200, 200, 1]);
	expect(parts.flatMap((part) => part.contentIds)).toEqual(contentIds);
	expect(splitRefresh({ contentIds: contentIds.slice(0, 200) })).toHaveLength(1);
});
