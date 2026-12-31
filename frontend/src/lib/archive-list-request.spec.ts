import { describe, expect, it } from 'vitest';
import * as m from '#lib/paraglide/messages.js';
import { archiveEmptyMessage, archiveListInit } from './archive-list-request.ts';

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

describe('archiveEmptyMessage', () => {
	const axes = [{ name: '科目', options: [{ value: '国語', count: 0 }] }] as unknown as Parameters<
		typeof archiveEmptyMessage
	>[0]['axes'];

	it('軸で絞り込んでいるときだけ、絞り込みに一致しないと伝える', () => {
		const view = { axes, folderMissing: false };
		expect(archiveEmptyMessage(view, { 科目: '国語' }, '空')).toBe(m.archive_view_empty());
		expect(archiveEmptyMessage(view, {}, '空')).toBe('空');
		// どの選択肢にも一致しない値は、サーバーが無視する。
		expect(archiveEmptyMessage(view, { 科目: '算数', 年度: '2024' }, '空')).toBe('空');
	});

	it('フォルダーが無いときは、絞り込みより先にそう伝える', () => {
		expect(archiveEmptyMessage({ axes, folderMissing: true }, { 科目: '国語' }, '空')).toBe(
			m.error_detail_archive_folder_missing()
		);
	});
});
