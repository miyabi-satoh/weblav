import { isHttpError, isRedirect } from '@sveltejs/kit';
import { afterEach, describe, expect, it, vi } from 'vitest';
import * as m from '#lib/paraglide/messages.js';
import { NoResponseError } from './errors';
import { fetchOrError } from './load';

vi.mock('$app/paths', () => ({ resolve: (path: string) => path }));

function respond<T>(status: number, data?: T) {
	return Promise.resolve({ data, response: new Response(null, { status }) });
}

async function thrown(promise: Promise<unknown>): Promise<unknown> {
	try {
		await promise;
	} catch (e) {
		return e;
	}
	throw new Error('fetchOrError did not throw');
}

describe('fetchOrError', () => {
	afterEach(() => vi.unstubAllGlobals());

	it('returns the data on success', async () => {
		await expect(fetchOrError(respond(200, { id: 1 }), 'failed')).resolves.toEqual({ id: 1 });
	});

	it('shows the not-found message instead of the failed message on 404', async () => {
		const e = await thrown(fetchOrError(respond(404), 'failed'));
		expect(isHttpError(e, 404)).toBe(true);
		expect((e as { body: { message: string } }).body.message).toBe(m.error_not_found());
	});

	it('shows the failed message on other errors', async () => {
		const e = await thrown(fetchOrError(respond(500), 'failed'));
		expect(isHttpError(e, 500)).toBe(true);
		expect((e as { body: { message: string } }).body.message).toBe('failed');
	});

	it('names the folder that cannot be read', async () => {
		const body = {
			error: { code: 'invalid_request_body', detail: { kind: 'folderUnreadable', name: '鍵' } }
		};
		const e = await thrown(
			fetchOrError(
				Promise.resolve({ error: body, response: new Response(null, { status: 422 }) }),
				'failed'
			)
		);
		expect(isHttpError(e, 422)).toBe(true);
		expect((e as { body: { message: string } }).body.message).toBe(
			m.error_detail_archive_folder_unreadable({ path: '鍵' })
		);
	});

	it('asks to check the connection when there was no response', async () => {
		vi.stubGlobal('location', { hostname: 'my-pc.local' });
		const e = await thrown(fetchOrError(Promise.reject(new NoResponseError()), 'failed'));
		expect(isHttpError(e, 503)).toBe(true);
		expect((e as { body: { message: string } }).body.message).toBe(m.error_no_response());
	});

	it('sends the user to the login page with the way back on 401', async () => {
		const e = await thrown(
			fetchOrError(respond(401), 'failed', {
				loginRedirectFrom: new URL('http://localhost/folders/1?path=a')
			})
		);
		expect(isRedirect(e)).toBe(true);
	});
});
