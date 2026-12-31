import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as m from '#lib/paraglide/messages.js';
import { NoResponseError } from './api/errors';
import { rescanArchive } from './archive-scan';

const { get, post } = vi.hoisted(() => ({ get: vi.fn(), post: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get, POST: post } }));

const RESULT = { added: 2, removed: 1, total: 5, cancelled: false };

function progressOf(phase: 'reading' | null, finished: unknown = null) {
	return {
		data: { phase, done: 1, total: 5, elapsedSeconds: 3, finished },
		response: new Response(null, { status: 200 })
	};
}

/** 途切れた要求に付いていた番号の結果を尋ねられたら `finished` を返し、ほかは結果なしにする。 */
function answerSentRequest(finished: unknown) {
	return async (_url: string, options: { params: { query: { requestId?: number } } }) => {
		const sent = post.mock.calls[0][1].params.query.requestId;
		expect(sent).toEqual(expect.any(Number));
		return progressOf(null, options.params.query.requestId === sent ? finished : null);
	};
}

beforeEach(() => {
	vi.useFakeTimers();
	vi.stubGlobal('location', { hostname: 'weblav.local' });
	post.mockRejectedValue(new NoResponseError());
});

afterEach(() => {
	vi.useRealTimers();
	vi.unstubAllGlobals();
	get.mockReset();
	post.mockReset();
});

describe('rescanArchive without a response', () => {
	it('waits for the scan to finish and returns its result', async () => {
		get
			.mockRejectedValueOnce(new NoResponseError())
			.mockResolvedValueOnce(progressOf('reading'))
			.mockImplementationOnce(answerSentRequest({ result: RESULT, error: null }));
		const onProgress = vi.fn();

		const scan = rescanArchive(5, onProgress);
		await vi.runAllTimersAsync();

		expect(await scan).toEqual({ ok: true, result: RESULT });
		expect(onProgress.mock.calls.at(0)?.[0]).toEqual(expect.any(String));
		expect(onProgress.mock.calls.at(-1)).toEqual([undefined]);
	});

	it('waits in the same way when a reverse proxy gives up waiting', async () => {
		post.mockResolvedValue({
			error: '<html>504 Gateway Time-out</html>',
			response: new Response(null, { status: 504 })
		});
		get
			.mockResolvedValueOnce(progressOf('reading'))
			.mockImplementation(answerSentRequest({ result: RESULT, error: null }));

		const scan = rescanArchive(5, vi.fn());
		await vi.runAllTimersAsync();

		expect(await scan).toEqual({ ok: true, result: RESULT });
	});

	it('returns the failure of the scan', async () => {
		get.mockImplementation(
			answerSentRequest({
				result: null,
				error: {
					error: {
						code: 'invalid_request_body',
						message: '',
						detail: { kind: 'archiveFolderMissing' }
					}
				}
			})
		);

		const scan = rescanArchive(5, vi.fn());
		await vi.runAllTimersAsync();

		expect(await scan).toEqual({
			ok: false,
			message: m.error_detail_archive_folder_missing(),
			retryable: false
		});
	});

	it('reports the lost connection when the scan never started', async () => {
		get.mockResolvedValue(progressOf(null));

		const scan = rescanArchive(5, vi.fn());
		await vi.runAllTimersAsync();

		expect(await scan).toEqual({ ok: false, message: m.error_no_response(), retryable: true });
	});

	it('gives up when the server stays unreachable', async () => {
		get.mockRejectedValue(new NoResponseError());

		const scan = rescanArchive(5, vi.fn());
		await vi.runAllTimersAsync();

		expect(await scan).toEqual({ ok: false, message: m.error_no_response(), retryable: true });
	});
});
