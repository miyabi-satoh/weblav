import { client } from '#lib/api/client.ts';
import { MESSAGES, GENERIC_ERROR_MESSAGE } from '#lib/api/errors.ts';
import { formatNumber } from '#lib/format.ts';
import * as m from '#lib/paraglide/messages.js';
import { readStored, writeStored } from '#lib/stored.ts';
import type { ShareTarget } from '#lib/share-ops.ts';
import type { components } from '#lib/api/schema.js';

type ShareJob = components['schemas']['ShareJobResponse'];
type JobOp = components['schemas']['JobOp'];

/**
 * 共有の中のコピー・移動・削除は、サーバーの裏で続く処理になる (→ docs/shares.md)。
 * 始めた画面を離れても進み具合を追えるよう、ルートのレイアウトの部品 (`share-jobs-panel.svelte`) が
 * ここを読んで出す。すぐ終わる処理で欄がちらつかないよう、1秒たってもまだ走っているものだけを出す。
 */
export const SHOW_AFTER_MS = 1000;
/** 進み具合を読み直す間隔。1つの数を読むだけの軽い要求なので、動いて見える程度に短くする。 */
export const POLL_MS = 500;

/** 始めた処理を端末に覚えておく時間。サーバーが終わった処理を残す時間 (`src/api/shares/jobs.rs` の `FINISHED_KEEP`) に合わせる。 */
const REMEMBER_MS = 24 * 60 * 60 * 1000;

/** 処理の対象を文言で言うためのもの。選んだものの1つめの名前と、選んだ数。 */
export type JobSubject = { name: string; count: number };

/** 端末に覚えた、結果をまだ知らせていない処理。対象も覚え、画面を閉じている間に終わったものを名前で知らせる。 */
type PendingJob = { id: string; startedAt: number; subject?: JobSubject };

export type DeleteRetry = {
	shareId: number;
	targets: ShareTarget[];
	ondone: () => void | Promise<void>;
};

type TrackedJob = {
	job: ShareJob;
	/** 欄に出す文言 (「「a」をコピーしています」)。 */
	label: string;
	subject?: JobSubject;
	/** 欄に出すか。始めてから `SHOW_AFTER_MS` たってもまだ走っているもの。 */
	shown: boolean;
	cancelling: boolean;
	deleteRetry?: DeleteRetry;
};

/** 終わった処理の知らせ。欄を出す部品が、失敗はダイアログで、飛ばした件数はトーストで伝える。 */
type FinishedJob = { job: ShareJob; subject?: JobSubject; deleteRetry?: DeleteRetry };

/** 選んだもの (1つ以上) から、文言で言う対象を作る。 */
export function jobSubject(targets: Pick<ShareTarget, 'name'>[]): JobSubject {
	return { name: targets[0]?.name ?? '', count: targets.length };
}

/** 処理の文言。1つなら名前、いくつもなら件数で言う。`subject` が無いのは、ほかの端末で始めて、ここで拾ったもの。 */
export function jobLabel(op: JobOp, subject?: JobSubject): string {
	if (subject !== undefined && subject.count > 1) {
		const count = formatNumber(subject.count);
		if (op === 'copy') return m.shares_job_copy_many({ count });
		if (op === 'move') return m.shares_job_move_many({ count });
		return m.shares_job_delete_many({ count });
	}
	if (subject === undefined) {
		if (op === 'copy') return m.shares_job_copy_generic();
		if (op === 'move') return m.shares_job_move_generic();
		return m.shares_job_delete_generic();
	}
	const { name } = subject;
	if (op === 'copy') return m.shares_job_copy({ name });
	if (op === 'move') return m.shares_job_move({ name });
	return m.shares_job_delete({ name });
}

/** 途中で止まった処理の、エラーのダイアログの題。いくつも続けて失敗しても、どれのことか分かるようにする。 */
export function jobFailedTitle(op: JobOp, subject?: JobSubject): string {
	if (subject !== undefined && subject.count > 1) {
		const count = formatNumber(subject.count);
		if (op === 'copy') return m.shares_job_copy_failed_title_many({ count });
		if (op === 'move') return m.shares_job_move_failed_title_many({ count });
		return m.shares_job_delete_failed_title_many({ count });
	}
	if (subject === undefined) {
		if (op === 'copy') return m.shares_job_copy_failed_title_generic();
		if (op === 'move') return m.shares_job_move_failed_title_generic();
		return m.shares_job_delete_failed_title_generic();
	}
	const { name } = subject;
	if (op === 'copy') return m.shares_job_copy_failed_title({ name });
	if (op === 'move') return m.shares_job_move_failed_title({ name });
	return m.shares_job_delete_failed_title({ name });
}

/** 進み具合の文言。数が分かる前 (0 件) は件数を出さない。 */
export function jobProgressText(job: ShareJob): string {
	if (job.totalItems === 0) return '';
	return m.shares_job_progress({
		done: formatNumber(job.doneItems),
		total: formatNumber(job.totalItems)
	});
}

/** 進み具合の割合 (0〜1)。大きさが分かればバイトで、分からなければ件数で測る。 */
export function jobProgressRatio(job: ShareJob): number {
	if (job.totalBytes > 0) return Math.min(1, job.doneBytes / job.totalBytes);
	if (job.totalItems > 0) return Math.min(1, job.doneItems / job.totalItems);
	return 0;
}

/** 終わった処理の失敗の文言。中止は失敗として扱わない。 */
export function jobErrorMessage(job: ShareJob): string | undefined {
	if (job.state !== 'failed') return undefined;
	return job.error ? MESSAGES[job.error]() : GENERIC_ERROR_MESSAGE();
}

export class ShareJobsState {
	jobs = $state<TrackedJob[]>([]);
	/** 終わった処理を、欄を出す部品が受け取る。 */
	onfinish: ((finished: FinishedJob) => void) | undefined = undefined;
	// 画面には出さない後始末の控えなので、SvelteMap にして変化を追わせる必要は無い。
	// eslint-disable-next-line svelte/prefer-svelte-reactivity -- 上のとおり
	#doneCallbacks = new Map<string, () => void | Promise<void>>();
	#timer: ReturnType<typeof setTimeout> | undefined;
	/** 終わったかどうかが分からなくなった処理 (途中で WebLAV が終了した) があったときに呼ぶ。 */
	onlost: (() => void) | undefined = undefined;
	/** ログインしている人。端末に覚える処理を、使う人ごとに分ける。 */
	#userId: number | undefined;

	/** 欄に出す処理。 */
	get visible(): TrackedJob[] {
		return this.jobs.filter((tracked) => tracked.shown);
	}

	/**
	 * 始めた処理を追う。終わったら (失敗・中止でも、済んだ分はあるので) `ondone` を呼ぶ。
	 * 呼び出し側は、そこで一覧を取り直す。
	 */
	track(
		jobId: string,
		op: JobOp,
		subject: JobSubject | undefined,
		ondone?: () => void | Promise<void>,
		deleteRetry?: DeleteRetry
	) {
		if (this.jobs.some((tracked) => tracked.job.id === jobId)) return;
		if (ondone) this.#doneCallbacks.set(jobId, ondone);
		this.#remember(jobId, subject);
		this.jobs.push({
			job: {
				id: jobId,
				op,
				state: 'running',
				doneItems: 0,
				totalItems: 0,
				doneBytes: 0,
				totalBytes: 0,
				skipped: 0
			},
			label: jobLabel(op, subject),
			shown: false,
			cancelling: false,
			...(subject && { subject }),
			...(deleteRetry && { deleteRetry })
		});
		setTimeout(() => {
			const tracked = this.jobs.find((candidate) => candidate.job.id === jobId);
			if (tracked) tracked.shown = true;
		}, SHOW_AFTER_MS);
		this.#schedule();
	}

	/**
	 * 読み込み直す前から走っている自分の処理を拾う。画面を移っても欄が消えないのは同じレイアウトの中だけなので、
	 * 読み込み直したときに拾い直す。この端末で始めて、閉じている間に終わったものは、結果をここで知らせる。
	 */
	async resume(userId: number, ondone?: () => void | Promise<void>) {
		this.#userId = userId;
		// 問い合わせている間に始めた処理を「無くなった」と取り違えないよう、先に控えておく。
		const before = this.#pending();
		try {
			const { data, response } = await client.GET('/api/v1/shares/jobs');
			if (!response.ok || !data) return;
			for (const job of data) {
				if (job.state !== 'running') continue;
				const subject = before.find(({ id }) => id === job.id)?.subject;
				this.track(job.id, job.op, subject, ondone);
			}
			// 待つ間に、ほかのタブが知らせたものは除く。
			const pending = this.#pending().map(({ id }) => id);
			let lost = false;
			for (const { id, subject } of before) {
				if (!pending.includes(id) || this.jobs.some((tracked) => tracked.job.id === id)) continue;
				this.#forget(id);
				const job = data.find((candidate) => candidate.id === id);
				if (job) this.onfinish?.({ job, ...(subject && { subject }) });
				else lost = true;
			}
			if (lost) this.onlost?.();
		} catch {
			// 拾えなくても、処理はサーバーで続く。
		}
	}

	async cancel(jobId: string) {
		const tracked = this.jobs.find((candidate) => candidate.job.id === jobId);
		if (!tracked || tracked.cancelling) return;
		tracked.cancelling = true;
		try {
			const { response } = await client.DELETE('/api/v1/shares/jobs/{id}', {
				params: { path: { id: jobId } }
			});
			// 頼めなければ処理は続くので、押し直せるように戻す。止まれば次の読み直しで欄から消える。
			if (!response.ok) tracked.cancelling = false;
		} catch {
			tracked.cancelling = false;
		}
	}

	/**
	 * 追うのをやめて欄から消す。ログアウトしたら呼ぶ (処理はサーバーで続き、ログインし直すと `resume` で拾い直す)。
	 * 後始末 (`ondone`) は呼ばない。取り直す一覧はログインしていないと読めないため。
	 */
	clear() {
		this.jobs = [];
		this.#doneCallbacks.clear();
		clearTimeout(this.#timer);
		this.#timer = undefined;
	}

	#schedule() {
		if (this.#timer !== undefined) return;
		this.#timer = setTimeout(() => {
			this.#timer = undefined;
			void this.#poll();
		}, POLL_MS);
	}

	async #poll() {
		const ids = this.jobs.map((tracked) => tracked.job.id);
		await Promise.all(ids.map((id) => this.#refresh(id)));
		if (this.jobs.length > 0) this.#schedule();
	}

	async #refresh(jobId: string) {
		let job: ShareJob | undefined;
		try {
			const { data, response } = await client.GET('/api/v1/shares/jobs/{id}', {
				params: { path: { id: jobId } }
			});
			// 無くなった (サーバーを起動し直した) ものは、結果が分からないと知らせて、追うのをやめる。
			if (response.status === 404) {
				this.#finish(jobId, undefined);
				return;
			}
			// ログインが切れた (パスワードの再設定・ユーザーの削除) ものも追うのをやめる。
			// 続けると、読み直すたびに共通の 401 の処理がログイン画面へ送り直すため。
			if (response.status === 401) {
				this.clear();
				return;
			}
			if (!response.ok || !data) return;
			job = data;
		} catch {
			// 次の読み直しで取り直す。
			return;
		}
		const tracked = this.jobs.find((candidate) => candidate.job.id === jobId);
		if (!tracked) return;
		tracked.job = job;
		if (job.state !== 'running') this.#finish(jobId, job);
	}

	#finish(jobId: string, job: ShareJob | undefined) {
		const tracked = this.jobs.find((candidate) => candidate.job.id === jobId);
		this.jobs = this.jobs.filter((candidate) => candidate.job.id !== jobId);
		this.#forget(jobId);
		const ondone = this.#doneCallbacks.get(jobId);
		this.#doneCallbacks.delete(jobId);
		if (tracked && job)
			this.onfinish?.({
				job,
				...(tracked.subject && { subject: tracked.subject }),
				...(tracked.deleteRetry && { deleteRetry: tracked.deleteRetry })
			});
		else if (tracked) this.onlost?.();
		void ondone?.();
	}

	#storageKey(): string | undefined {
		return this.#userId === undefined ? undefined : `weblav:share-jobs:${this.#userId}`;
	}

	#pending(): PendingJob[] {
		const key = this.#storageKey();
		if (key === undefined) return [];
		try {
			const stored: PendingJob[] = JSON.parse(readStored(key) ?? '[]');
			return stored.filter(({ startedAt }) => Date.now() - startedAt < REMEMBER_MS);
		} catch {
			return [];
		}
	}

	#writePending(pending: PendingJob[]) {
		const key = this.#storageKey();
		if (key !== undefined) writeStored(key, JSON.stringify(pending));
	}

	#remember(id: string, subject: JobSubject | undefined) {
		const pending = this.#pending();
		if (pending.some((job) => job.id === id)) return;
		this.#writePending([...pending, { id, startedAt: Date.now(), ...(subject && { subject }) }]);
	}

	#forget(id: string) {
		const pending = this.#pending();
		if (pending.some((job) => job.id === id))
			this.#writePending(pending.filter((job) => job.id !== id));
	}
}

export const shareJobs = new ShareJobsState();
