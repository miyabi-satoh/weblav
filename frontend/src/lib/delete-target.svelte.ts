import type { ApiResult } from '#lib/api/client.ts';
import type { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
import { keepLast } from '#lib/keep-last.svelte.ts';

/**
 * 削除の確認の窓の状態。対象を入れると開き、閉じると `null` に戻す。
 * 対象は親が `bind:` で渡すので、読む関数と空にする関数で受け取る。
 */
export class DeleteTargetState<T> {
	deleting = $state(false);
	/** 文に出す対象。閉じるアニメーションの間も残す (→ `keepLast`)。 */
	readonly shown: { readonly value: T | null };
	#target: () => T | null;
	#clear: () => void;
	#errorDialog: ErrorDialogState;

	constructor(target: () => T | null, clear: () => void, errorDialog: ErrorDialogState) {
		this.#target = target;
		this.#clear = clear;
		this.#errorDialog = errorDialog;
		this.shown = keepLast(target);
	}

	get open(): boolean {
		return this.#target() !== null;
	}

	set open(open: boolean) {
		if (!open) this.#clear();
	}

	/** 対象を消し、消せたら `ondeleted` を呼ぶ。消せてもエラーでも窓は閉じる。 */
	async run(
		request: (target: T) => Promise<ApiResult>,
		ondeleted: (deleted: T) => void | Promise<void>
	): Promise<void> {
		const target = this.#target();
		if (target === null || this.deleting) return;
		this.deleting = true;
		try {
			await this.#errorDialog.attempt(
				() => request(target),
				() => ondeleted(target)
			);
		} finally {
			this.#clear();
			this.deleting = false;
		}
	}
}
