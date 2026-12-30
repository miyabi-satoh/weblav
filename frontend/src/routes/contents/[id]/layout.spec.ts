import { expect, it, vi } from 'vitest';
import { load } from './+layout';

const { get } = vi.hoisted(() => ({ get: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get } }));

it.each([
	['ライブラリ', { listView: true }, '/archives/42'],
	['HTML ページ', { htmlPages: true }, '/folders/42']
])('編集できない%sの編集画面は閲覧画面へ送る', async (_name, view, location) => {
	get.mockResolvedValue({
		data: [{ id: 42, type: 'folder', createdBy: 2, ...view }],
		response: new Response(null, { status: 200 })
	});
	const event = {
		parent: async () => ({ user: { id: 1, role: 'user' } }),
		params: { id: '42' },
		url: new URL('http://localhost/contents/42')
	};

	await expect(
		(load as unknown as (event: unknown) => Promise<unknown>)(event)
	).rejects.toMatchObject({
		status: 303,
		location
	});
});
