import { afterEach, describe, expect, it, vi } from 'vitest';
import * as m from '#lib/paraglide/messages.js';
import { shareUploadUrl, uploadOutcome, uploadShareFile } from './share-upload';
import { GENERIC_ERROR_MESSAGE, errorMessage } from './api/errors';

describe('shareUploadUrl', () => {
	it('escapes the folder path into the query', () => {
		expect(shareUploadUrl(3, '教材/a b')).toBe(
			'/api/v1/shares/3/upload?path=%E6%95%99%E6%9D%90%2Fa+b'
		);
		expect(shareUploadUrl(3, '')).toBe('/api/v1/shares/3/upload?path=');
	});
});

describe('uploadOutcome', () => {
	it('returns the placed file of a single-file upload', () => {
		const file = { name: 'a (1).jpg', renamed: true, extensionFixed: false };
		expect(uploadOutcome(201, { files: [file] })).toEqual({ ok: true, file });
	});

	it('turns an error envelope into its message', () => {
		const body = { error: { code: 'file_too_large', message: 'too large' } };
		expect(uploadOutcome(413, body)).toEqual({
			ok: false,
			message: errorMessage(body),
			aborted: false
		});
	});

	it('treats a success without the placed file as a failure', () => {
		expect(uploadOutcome(201, null)).toMatchObject({ ok: false, aborted: false });
	});
});

describe('uploadShareFile', () => {
	afterEach(() => vi.unstubAllGlobals());

	/** 送ると必ず失敗する XMLHttpRequest。 */
	class FailingRequest {
		upload = {};
		onerror?: () => void;
		open() {}
		abort() {}
		send() {
			this.onerror?.();
		}
	}

	/** 送るのに失敗した後の、サーバーが応答するかの問い合わせを `probe` で受ける。 */
	function failToSend(probe: () => Promise<Response>, signal?: AbortSignal) {
		vi.stubGlobal('XMLHttpRequest', FailingRequest);
		vi.stubGlobal('location', { hostname: 'my-pc.local' });
		vi.stubGlobal('fetch', probe);
		return uploadShareFile('/upload', new File(['a'], 'a.txt'), () => {}, signal);
	}

	it('asks to check the connection only when the server does not respond', async () => {
		const noResponse = () => Promise.reject(new TypeError('Failed to fetch'));
		expect(await failToSend(noResponse)).toEqual({
			ok: false,
			message: m.error_no_response(),
			aborted: false
		});
		expect(await failToSend(async () => new Response())).toEqual({
			ok: false,
			message: GENERIC_ERROR_MESSAGE(),
			aborted: false
		});
	});

	it('counts as aborted when stopped while checking the server', async () => {
		const controller = new AbortController();
		const outcome = failToSend(() => {
			controller.abort();
			// 問い合わせの答えを待たずに終わる。
			return new Promise(() => {});
		}, controller.signal);
		expect(await outcome).toEqual({ ok: false, message: '', aborted: true });
	});
});
