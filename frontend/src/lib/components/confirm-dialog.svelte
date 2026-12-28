<script lang="ts">
	/**
	 * 操作を確定する前の確認ダイアログ。元に戻せない操作 (削除・アカウントから外す・バックアップから戻す) のほか、
	 * 保存や場所の変更の影響を見せてから進めるときにも使う (`confirmVariant`)。
	 * 画面ごとに違うのは見出しと説明 (と確定ボタンの文言・色) だけなので、枠とボタンをここに持つ。
	 * 閉じたとき (キャンセル・外側のクリック・Esc) の後始末は、呼び出し側が `open` の setter で行う。
	 * 処理中は閉じさせない。応答を受けて、成否によらず呼び出し側が閉じる (→ docs/ui.md「UI 全般」)。
	 */
	import type { Snippet } from 'svelte';
	import type { ButtonVariant } from '#lib/components/ui/button/index.ts';
	import * as m from '#lib/paraglide/messages.js';
	import * as AlertDialog from '#lib/components/ui/alert-dialog/index.ts';
	import LoadingLabel from '#lib/components/loading-label.svelte';

	type Props = {
		open: boolean;
		title: string;
		/** 確定した操作の要求中か。ボタンを押せなくし、確定ボタンに読み込み中を出す。 */
		busy: boolean;
		onconfirm: () => void;
		/** 確定ボタンの文言。既定は「削除」。 */
		confirmLabel?: string;
		/** 確定ボタンの見た目。既定は危険の色。元に戻せる操作では `default` を渡す。 */
		confirmVariant?: ButtonVariant;
		/** 説明文。 */
		children: Snippet;
		/** 説明の下に置く入力欄など。確定する前にその場で直させたいときに使う。 */
		body?: Snippet;
		/** 確定ボタンを押せなくする (body の入力がまだ確定できない形のとき)。 */
		confirmDisabled?: boolean;
	};

	let {
		open = $bindable(),
		title,
		busy,
		onconfirm,
		confirmLabel = m.action_delete_confirm(),
		confirmVariant = 'destructive',
		children,
		body,
		confirmDisabled = false
	}: Props = $props();
</script>

<AlertDialog.Root bind:open>
	<AlertDialog.Content escapeKeydownBehavior={busy ? 'ignore' : 'close'}>
		<AlertDialog.Header>
			<AlertDialog.Title>{title}</AlertDialog.Title>
			<AlertDialog.Description>
				{@render children()}
			</AlertDialog.Description>
		</AlertDialog.Header>
		{@render body?.()}
		<AlertDialog.Footer>
			<AlertDialog.Cancel disabled={busy}>{m.action_cancel()}</AlertDialog.Cancel>
			<AlertDialog.Action
				variant={confirmVariant}
				class="relative"
				disabled={busy || confirmDisabled}
				onclick={onconfirm}
			>
				<LoadingLabel loading={busy}>{confirmLabel}</LoadingLabel>
			</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>
