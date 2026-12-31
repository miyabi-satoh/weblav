import { afterEach, describe, expect, it, vi } from 'vitest';
import * as m from '#lib/paraglide/messages.js';
import {
	GENERIC_ERROR_MESSAGE,
	MESSAGES,
	NoResponseError,
	errorCode,
	errorMessage,
	thrownMessage
} from './errors';

describe('errorCode', () => {
	it('extracts a known code from the envelope', () => {
		expect(errorCode({ error: { code: 'invalid_credentials', message: 'x' } })).toBe(
			'invalid_credentials'
		);
	});

	it('returns undefined for unknown codes and malformed bodies', () => {
		expect(errorCode({ error: { code: 'something_else' } })).toBeUndefined();
		expect(errorCode({ message: 'legacy shape' })).toBeUndefined();
		expect(errorCode('plain text')).toBeUndefined();
		expect(errorCode(undefined)).toBeUndefined();
		expect(errorCode(null)).toBeUndefined();
	});
});

describe('errorMessage', () => {
	it('maps every known code to a non-empty, code-specific message', () => {
		// 文言そのもの(Paraglideのロケール依存)ではなく、「codeごとに異なる文言を引ける」ことだけ
		// 確認する。実際の文言は messages/{locale}.json 側の責務。
		const codes = Object.keys(MESSAGES);
		const messages = new Set(codes.map((code) => errorMessage({ error: { code, message: 'x' } })));
		expect(messages.size).toBe(codes.length);
		for (const message of messages) {
			expect(message.length).toBeGreaterThan(0);
		}
	});

	it('names the unreadable folder, or the archive folder itself when the path is empty', () => {
		const unreadable = (path: string) =>
			errorMessage({
				error: {
					code: 'invalid_request_body',
					message: 'x',
					detail: { kind: 'archiveFolderUnreadable', path }
				}
			});
		expect(unreadable('英検/2024')).toContain('英検/2024');
		expect(unreadable('')).not.toBe(unreadable('英検/2024'));
		expect(unreadable('')).not.toContain('{path}');
	});

	it('falls back to the generic message for malformed bodies', () => {
		expect(errorMessage(undefined)).toBe(GENERIC_ERROR_MESSAGE());
	});
});

describe('thrownMessage', () => {
	afterEach(() => vi.unstubAllGlobals());

	it('asks to check the computer and the Wi-Fi when there was no response', () => {
		vi.stubGlobal('location', { hostname: 'my-pc.local' });
		expect(thrownMessage(new NoResponseError())).toBe(m.error_no_response());
	});

	it('does not mention the Wi-Fi on the computer running WebLAV', () => {
		vi.stubGlobal('location', { hostname: 'localhost' });
		expect(thrownMessage(new NoResponseError())).toBe(m.error_no_response_local());
	});

	it('keeps the generic message for any other exception', () => {
		expect(thrownMessage(new SyntaxError('Unexpected token'))).toBe(GENERIC_ERROR_MESSAGE());
	});
});
