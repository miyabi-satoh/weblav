import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { components } from '#lib/api/schema.js';

const put = vi.fn();
vi.mock('#lib/api/client.ts', () => ({ client: { PUT: (...args: unknown[]) => put(...args) } }));

const { ContentFormState } = await import('./content-form.svelte');

type Content = components['schemas']['AdminContentResponse'];

function savedLink(overrides: Partial<Content> = {}): Content {
	return {
		id: 1,
		type: 'link',
		title: '保存済みの題',
		url: 'https://example.com/saved',
		visibility: 'public',
		parentId: null,
		autoRescan: { mode: 'off', hours: null, time: null },
		listView: false,
		htmlPages: false,
		rootDeleted: false,
		...overrides
	};
}

describe('ContentFormState の区画ごとの保存', () => {
	beforeEach(() => put.mockReset());

	it('基本情報を保存するときは、種類ごとの区画の書きかけを送らない', async () => {
		const form = new ContentFormState();
		const saved = savedLink();
		form.loadFrom(saved, false);
		form.title = '新しい題';
		form.url = 'https://example.com/draft';

		await form.replacePart(saved.id, 'common', saved);

		const body = put.mock.calls[0][1].body;
		expect(body.title).toBe('新しい題');
		expect(body.url).toBe('https://example.com/saved');
	});

	it('種類ごとの区画を保存するときは、基本情報の書きかけを送らない', async () => {
		const form = new ContentFormState();
		const saved = savedLink();
		form.loadFrom(saved, false);
		form.title = '新しい題';
		form.url = 'https://example.com/draft';

		await form.replacePart(saved.id, 'specific', saved);

		const body = put.mock.calls[0][1].body;
		expect(body.title).toBe('保存済みの題');
		expect(body.url).toBe('https://example.com/draft');
	});

	it('取り直した値に合わせると、変えた項目だけを残し、ほかは新しい値にする', () => {
		const form = new ContentFormState();
		form.loadFrom(savedLink(), false);
		form.title = '新しい題';

		form.rebase(savedLink({ visibility: 'private', url: 'https://example.com/new' }), false);

		expect(form.snapshot()).toMatchObject({
			title: '新しい題',
			visibility: 'private',
			url: 'https://example.com/new'
		});
		expect(form.partDirty('common')).toBe(true);
		expect(form.partDirty('specific')).toBe(false);
	});

	it('取り直した値に合わせるとき、選び直した場所は表示の名前も残す', () => {
		const form = new ContentFormState();
		const saved = savedLink({ type: 'folder', url: null, path: '/srv/a' });
		form.loadFrom(saved, true);
		form.choosePath('/srv/b', '選び直した場所', false);

		form.rebase({ ...saved, path: '/srv/c' }, true);

		expect(form.path).toBe('/srv/b');
		expect(form.pathLabel).toBe('選び直した場所');
	});

	it('取り直した値に合わせるとき、自動の再スキャンは1つだけ変えても3つを組で残す', () => {
		const form = new ContentFormState();
		const saved = savedLink({
			type: 'folder',
			url: null,
			path: '/srv/a',
			listView: true,
			autoRescan: { mode: 'interval', hours: 6, time: null }
		});
		form.loadFrom(saved, false);
		form.autoRescanHours = 12;

		form.rebase({ ...saved, autoRescan: { mode: 'daily', hours: null, time: '05:00' } }, false);

		expect(form.requestFields().autoRescan).toEqual({ mode: 'interval', hours: 12, time: null });
	});

	it('見せ方を選ぶと、サーバーの2つの値のうち1つだけを真にする', () => {
		const form = new ContentFormState();
		form.loadFrom(savedLink({ type: 'folder', url: null, path: '/srv/a', listView: true }), false);
		expect(form.folderView).toBe('library');

		form.folderView = 'html';
		expect(form.requestFields()).toMatchObject({ listView: false, htmlPages: true });

		form.folderView = 'folder';
		expect(form.requestFields()).toMatchObject({ listView: false, htmlPages: false });
	});

	it('保存した区画だけを読み直し、もう一方の書きかけと変更の印を残す', () => {
		const form = new ContentFormState();
		form.loadFrom(savedLink(), false);
		form.title = '新しい題';
		form.url = 'https://example.com/draft';

		form.loadPart(savedLink({ title: '新しい題' }), false, 'common');

		expect(form.partDirty('common')).toBe(false);
		expect(form.url).toBe('https://example.com/draft');
		expect(form.partDirty('specific')).toBe(true);
		expect(form.dirty).toBe(true);
	});
});
