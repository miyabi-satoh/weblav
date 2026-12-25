<script lang="ts">
	/**
	 * アプリのウィンドウを閉じるとき、WebLAV を終了するかを聞くダイアログ。ルートのレイアウトに1つだけ置く。
	 * 開くのはアプリ (`src/tray/app_window/mod.rs` の `ask_on_close`)。`weblav:close` を受けたことを `preventDefault` で知らせる。
	 * 受けなければ、アプリが自分の窓で聞く (→ docs/architecture.md「アプリのウィンドウ」)。
	 */
	import { on } from 'svelte/events';
	import * as m from '#lib/paraglide/messages.js';
	import { client } from '#lib/api/client.ts';
	import { exitFullscreen } from '#lib/fullscreen.ts';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import * as AlertDialog from '#lib/components/ui/alert-dialog/index.ts';
	import { Checkbox } from '#lib/components/ui/checkbox/index.ts';
	import * as Field from '#lib/components/ui/field/index.ts';
	import ErrorDialog from '#lib/components/error-dialog.svelte';

	type Losses = { unsaved: boolean; downloading: boolean };

	let open = $state(false);
	let losses = $state.raw<Losses>({ unsaved: false, downloading: false });
	let remember = $state(false);
	let answering = $state(false);
	let keepButton = $state<HTMLElement | null>(null);
	const errorDialog = new ErrorDialogState();

	$effect(() =>
		on(window, 'weblav:close', (event) => {
			event.preventDefault();
			// 答えを送っている間に、もう一度閉じようとしたときは、そのまま待つ。
			if (answering) return;
			losses = (event as CustomEvent<Losses>).detail;
			if (!open) remember = false;
			open = true;
			// 全画面にした動画などは、ダイアログより手前に出たままになる。
			exitFullscreen();
		})
	);

	// FIX: 画像のビューアー (PhotoSwipe) は、自分の外に移ったフォーカスを document の focusin で取り返し、
	// ダイアログを操作できなくなる。その手前で止める。
	$effect(() =>
		on(document.body, 'focusin', (event) => {
			if (event.target instanceof Element && event.target.closest('[role="alertdialog"]')) {
				event.stopPropagation();
			}
		})
	);

	async function answer(quit: boolean) {
		if (answering) return;
		answering = true;
		try {
			await errorDialog.attempt(() =>
				client.POST('/api/v1/app/close', { body: { quit, remember } })
			);
		} finally {
			answering = false;
			open = false;
		}
	}
</script>

<!-- Esc は、閉じるのをやめる (ウィンドウを残す)。 -->
<AlertDialog.Root bind:open>
	<AlertDialog.Content
		escapeKeydownBehavior={answering ? 'ignore' : 'close'}
		onOpenAutoFocus={(event) => {
			// 先頭のチェックボックスでなく、続けて Enter を押しても失うものの少ないほうに置く。
			event.preventDefault();
			keepButton?.focus();
		}}
	>
		<AlertDialog.Header>
			<AlertDialog.Title>{m.computer_close_title()}</AlertDialog.Title>
			<AlertDialog.Description>{m.computer_close_description()}</AlertDialog.Description>
		</AlertDialog.Header>
		{#if losses.unsaved || losses.downloading}
			<div class="flex flex-col gap-2 text-sm">
				{#if losses.unsaved}
					<p>{m.computer_close_unsaved()}</p>
				{/if}
				{#if losses.downloading}
					<p>{m.computer_close_downloading()}</p>
				{/if}
			</div>
		{/if}
		<Field.Field orientation="horizontal">
			<Checkbox id="close-remember" bind:checked={remember} disabled={answering} />
			<Field.FieldLabel for="close-remember">{m.computer_close_remember_label()}</Field.FieldLabel>
		</Field.Field>
		<AlertDialog.Footer>
			<!-- どちらを選んでも失うものがあるときだけ、書きかけに戻れることをボタンでも示す。 -->
			{#if losses.unsaved}
				<AlertDialog.Cancel disabled={answering}>{m.action_cancel()}</AlertDialog.Cancel>
			{/if}
			<AlertDialog.Action variant="outline" disabled={answering} onclick={() => answer(true)}>
				{m.computer_close_quit_button()}
			</AlertDialog.Action>
			<AlertDialog.Action bind:ref={keepButton} disabled={answering} onclick={() => answer(false)}>
				{m.computer_close_keep_button()}
			</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>

<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
