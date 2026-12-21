import { describe, expect, it } from 'vitest';
import { archiveListInit } from './archive-list-request.ts';

describe('archiveListInit', () => {
	it('区切りの記号を含む軸名も、1つのキーのまま送る', () => {
		const init = archiveListInit(1, { 'Q&A#1+=': '第1回' }, 'title', '') as unknown as {
			params: { query: Record<string, string> };
			querySerializer: (query: Record<string, string>) => string;
		};
		const search = init.querySerializer(init.params.query);
		const params = new URLSearchParams(search);
		expect(params.get('axis.Q&A#1+=')).toBe('第1回');
		expect(params.get('sort')).toBe('title');
		expect([...params.keys()]).toEqual(['axis.Q&A#1+=', 'sort']);
	});
});
