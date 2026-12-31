import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
	POLL_MS,
	SHOW_AFTER_MS,
	ShareJobsState,
	jobFailedTitle,
	jobProgressRatio
} from './share-jobs.svelte';
import * as m from '#lib/paraglide/messages.js';
import { ok } from '#lib/spec-support.ts';

const { get, del } = vi.hoisted(() => ({ get: vi.fn(), del: vi.fn() }));
vi.mock('#lib/api/client.ts', () => ({ client: { GET: get, DELETE: del } }));

function job(state: 'running' | 'succeeded' | 'failed', doneItems = 0) {
	return {
		id: 'j1',
		op: 'copy' as const,
		state,
		doneItems,
		totalItems: 4,
		doneBytes: 0,
		totalBytes: 0,
		skipped: 0
	};
}

describe('ShareJobsState', () => {
	beforeEach(() => {
		vi.useFakeTimers();
	});
	afterEach(() => {
		vi.useRealTimers();
		get.mockReset();
		del.mockReset();
	});

	it('shows a job only once it has run for a second', async () => {
		get.mockResolvedValue(ok(job('running', 1)));
		const jobs = new ShareJobsState();
		jobs.track('j1', 'copy', { name: 'a', count: 1 });

		await vi.advanceTimersByTimeAsync(SHOW_AFTER_MS - 1);
		expect(jobs.visible).toHaveLength(0);
		await vi.advanceTimersByTimeAsync(1);
		expect(jobs.visible).toHaveLength(1);
		expect(jobs.visible[0].job.doneItems).toBe(1);
	});

	it('stops tracking a finished job, reports it and refreshes', async () => {
		get.mockResolvedValue(ok(job('succeeded', 4)));
		const jobs = new ShareJobsState();
		const finished = vi.fn();
		jobs.onfinish = finished;
		const ondone = vi.fn();
		jobs.track('j1', 'copy', { name: 'a', count: 1 }, ondone);

		await vi.advanceTimersByTimeAsync(POLL_MS);
		expect(jobs.jobs).toHaveLength(0);
		expect(ondone).toHaveBeenCalledTimes(1);
		expect(finished).toHaveBeenCalledWith({
			job: job('succeeded', 4),
			subject: { name: 'a', count: 1 }
		});

		// 終わった後は読み直さない。
		await vi.advanceTimersByTimeAsync(POLL_MS * 4);
		expect(get).toHaveBeenCalledTimes(1);
	});

	it('asks the server to cancel', async () => {
		get.mockResolvedValue(ok(job('running')));
		del.mockResolvedValue(ok(undefined, 204));
		const jobs = new ShareJobsState();
		jobs.track('j1', 'copy', { name: 'a', count: 1 });

		await jobs.cancel('j1');
		expect(del).toHaveBeenCalledWith('/api/v1/shares/jobs/{id}', {
			params: { path: { id: 'j1' } }
		});
		expect(jobs.jobs[0].cancelling).toBe(true);
	});
});

describe('ShareJobsState.resume', () => {
	const key = 'weblav:share-jobs:7';
	/** 端末に `j1` を始めたと覚えさせる。結果を知らせる前に画面を閉じたのと同じ。 */
	function rememberStarted(startedAt = Date.now()) {
		localStorage.setItem(key, JSON.stringify([{ id: 'j1', startedAt }]));
	}
	function setup() {
		const jobs = new ShareJobsState();
		const finished = vi.fn();
		const lost = vi.fn();
		jobs.onfinish = finished;
		jobs.onlost = lost;
		return { jobs, finished, lost };
	}
	afterEach(() => {
		vi.useRealTimers();
		localStorage.removeItem(key);
		get.mockReset();
	});

	it('reports once what finished while the page was closed', async () => {
		rememberStarted();
		get.mockResolvedValue(ok([job('failed', 1), { ...job('succeeded'), id: 'other' }]));
		const { jobs, finished, lost } = setup();
		await jobs.resume(7);
		await jobs.resume(7);

		// この端末で始めていない処理 (other) は知らせない。
		expect(finished).toHaveBeenCalledTimes(1);
		expect(finished).toHaveBeenCalledWith({ job: job('failed', 1) });
		expect(lost).not.toHaveBeenCalled();
	});

	it('names what finished while the page was closed when it was started here', async () => {
		localStorage.setItem(
			key,
			JSON.stringify([{ id: 'j1', startedAt: Date.now(), subject: { name: 'a', count: 2 } }])
		);
		get.mockResolvedValue(ok([job('failed', 1)]));
		const { jobs, finished } = setup();
		await jobs.resume(7);

		expect(finished).toHaveBeenCalledWith({
			job: job('failed', 1),
			subject: { name: 'a', count: 2 }
		});
	});

	it('says the result is unknown when the server no longer has the job', async () => {
		rememberStarted();
		get.mockResolvedValue(ok([]));
		const { jobs, finished, lost } = setup();
		await jobs.resume(7);
		await jobs.resume(7);

		expect(lost).toHaveBeenCalledTimes(1);
		expect(finished).not.toHaveBeenCalled();
	});

	it('keeps quiet about old jobs, other users, and a list that could not be read', async () => {
		get.mockResolvedValue(ok([]));
		const { jobs, lost } = setup();
		rememberStarted(Date.now() - 25 * 60 * 60 * 1000);
		await jobs.resume(7);
		rememberStarted();
		await jobs.resume(8);
		get.mockResolvedValue({ response: new Response(null, { status: 500 }) });
		await jobs.resume(7);

		expect(lost).not.toHaveBeenCalled();
		expect(localStorage.getItem(key)).toContain('j1');
	});

	it('forgets a job once its result was shown', async () => {
		get.mockResolvedValue(ok([]));
		const { jobs, finished, lost } = setup();
		await jobs.resume(7);
		vi.useFakeTimers();
		jobs.track('j1', 'copy', { name: 'a', count: 1 });
		expect(JSON.parse(localStorage.getItem(key) ?? '[]')).toMatchObject([
			{ id: 'j1', subject: { name: 'a', count: 1 } }
		]);
		get.mockResolvedValue(ok(job('succeeded', 4)));
		await vi.advanceTimersByTimeAsync(POLL_MS);

		expect(finished).toHaveBeenCalledTimes(1);
		expect(lost).not.toHaveBeenCalled();
		expect(localStorage.getItem(key)).toBe('[]');
	});
});

describe('jobFailedTitle', () => {
	it('says the name of one item, the count of many, or only the operation', () => {
		expect(jobFailedTitle('copy', { name: 'a', count: 1 })).toBe(
			m.shares_job_copy_failed_title({ name: 'a' })
		);
		expect(jobFailedTitle('move', { name: 'a', count: 3 })).toBe(
			m.shares_job_move_failed_title_many({ count: '3' })
		);
		expect(jobFailedTitle('delete')).toBe(m.shares_job_delete_failed_title_generic());
	});
});

describe('jobProgressRatio', () => {
	it('measures by bytes when known, else by items', () => {
		expect(jobProgressRatio({ ...job('running', 1), totalBytes: 100, doneBytes: 25 })).toBe(0.25);
		expect(jobProgressRatio(job('running', 1))).toBe(0.25);
		expect(jobProgressRatio({ ...job('running'), totalItems: 0 })).toBe(0);
	});
});
