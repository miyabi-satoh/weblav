import { beforeNavigate, goto, type BeforeNavigate } from '$app/navigation';
import { onDestroy } from 'svelte';
import { leaveConfirmBypassed } from '#lib/leave-confirm.ts';

// 登録の管理だけで、画面のリアクティビティには使わない。
// eslint-disable-next-line svelte/prefer-svelte-reactivity -- 上のとおり
const guards = new Set<LeaveGuard>();

/** 登録された画面に確認が必要なら止め、不要なら操作を実行する。 */
export function runWithLeaveConfirm(action: () => void): void {
	if (!leaveConfirmBypassed()) {
		const guard = Array.from(guards)
			.reverse()
			.find((candidate) => candidate.needsConfirmation());
		if (guard) {
			guard.pending = action;
			return;
		}
	}
	action();
}

type Resume = () => void | Promise<void>;

/**
 * 止めた移動をやり直す操作。画面の中で移る移動でなければ `null`。
 * 戻る・進むは履歴を動かしてやり直す。行き先を開き直すと、戻ったはずの画面が履歴の先頭に積まれ、
 * 次に「戻る」を押すと、離れたはずの画面に戻るため。
 */
function resumption(navigation: BeforeNavigate): Resume | null {
	if (navigation.type === 'popstate') {
		const { delta } = navigation;
		return () => history.go(delta);
	}
	if (!navigation.to) return null;
	const { url } = navigation.to;
	// 行き先は SvelteKit のナビゲーションが解決済みの URL。
	// eslint-disable-next-line svelte/no-navigation-without-resolve
	return () => goto(url);
}

/**
 * 保存していない変更を、別の画面へ移って失わないようにする (→ docs/ui.md「UI 全般」の離れるときの確認)。
 * 編集ページとサイト設定で同じ動きにするため、確かめ方をここに1つ持つ。画面は `leave-confirm-dialog.svelte` を置く。
 *
 * コンポーネントの初期化の中で作ること (`beforeNavigate` を登録するため)。
 */
export class LeaveGuard {
	/** 確認を出している移動か操作を続けるもの。`null` なら確認を出していない。 */
	pending = $state.raw<Resume | null>(null);
	/** 保存中に止めた移動を続けるもの。保存が終わってから、結果に応じて移るか確認を出す。 */
	#afterSave: Resume | null = null;
	#dirty: () => boolean;
	#saving: () => boolean;

	/**
	 * @param dirty どこかの区画に保存していない変更があるか。
	 * @param saving 保存中か。保存は、成功して変更が無くなった後の取り直しまで含めて待つ。
	 */
	constructor(dirty: () => boolean, saving: () => boolean = () => false) {
		this.#dirty = dirty;
		this.#saving = saving;
		guards.add(this);
		onDestroy(() => guards.delete(this));
		beforeNavigate((navigation) => {
			if (!this.#dirty() && !this.#saving()) return;
			if (leaveConfirmBypassed()) return;
			// タブを閉じる・再読み込みは、ブラウザー標準の確認に任せる。
			if (navigation.type === 'leave') {
				navigation.cancel();
				return;
			}
			const resume = resumption(navigation);
			if (!resume) return;
			navigation.cancel();
			if (this.#saving()) {
				this.#afterSave = resume;
				return;
			}
			// 画面に守るものが2つある (書きかけと、見せているリカバリコードなど) ときは、確認を重ねずに1つずつ出す。
			// 初めの確認で離れるのを選ぶと、移動をやり直すので、そこで次の確認が出る。
			if (Array.from(guards).some((guard) => guard !== this && guard.pending !== null)) return;
			this.pending = resume;
		});
	}

	needsConfirmation(): boolean {
		return this.#dirty() || this.#saving();
	}

	/**
	 * 保存の後に呼ぶ。保存中に止めた移動を続ける。
	 * @param stay 移らずに留まるか (保存に失敗して変更が残った・エラーを読ませたいなど)。
	 */
	async resumeAfterSave(stay: () => boolean = () => this.#dirty()): Promise<void> {
		const resume = this.#afterSave;
		this.#afterSave = null;
		if (resume === null || stay()) return;
		await resume();
	}

	/**
	 * 区画ごとに保存する画面で、区画の保存の終わりに呼ぶ。ほかの区画の保存が続いていれば、止めた移動はその保存の後に任せる。
	 * @param stay `resumeAfterSave` と同じ。
	 */
	async resumeIfIdle(stay: () => boolean = () => this.#dirty()): Promise<void> {
		if (!this.#saving()) await this.resumeAfterSave(stay);
	}

	/**
	 * 変更を捨てて、止めた移動を続ける。`discard` で区画の変更を無かったことにする (移動をもう一度止めないため)。
	 * 止めるのに時間がかかるもの (送っている途中のファイル) は、止め終えるまで待ってから移る。
	 */
	async discardAndLeave(discard: () => void | Promise<void>): Promise<void> {
		const resume = this.pending;
		this.pending = null;
		if (resume === null) return;
		await discard();
		await resume();
	}
}
