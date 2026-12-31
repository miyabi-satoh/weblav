<script lang="ts">
	/**
	 * 共有の中のフォルダーかファイルを、ショートカットとしてホームに載せる (→ docs/ui.md「共有の中の画面」)。
	 * 入れさせるのは公開範囲だけ。タイトルはサーバーが名前で付け、ほかは載せた後の編集ページで変える
	 * (→ docs/ui.md「UI 全般」の「作成の入力は必要最小限にする」)。
	 * 開く前にサーバーに確かめ、非表示にしていたものが表示されるようになるときは、そのことを公開範囲の欄の上で伝える。
	 */
	import { client } from '#lib/api/client.ts';
	import type { components } from '#lib/api/schema.js';
	import { CheckedDialogState } from '#lib/checked-dialog-state.svelte.ts';
	import { visibilityLabel } from '#lib/content-labels.ts';
	import { dialogFormClass } from '#lib/dialog-form.ts';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import * as m from '#lib/paraglide/messages.js';
	import type { ShareTarget } from '#lib/share-ops.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as Dialog from '#lib/components/ui/dialog/index.ts';
	import * as Field from '#lib/components/ui/field/index.ts';
	import * as RadioGroup from '#lib/components/ui/radio-group/index.ts';
	import ErrorDialog from '#lib/components/error-dialog.svelte';
	import LoadingButton from '#lib/components/loading-button.svelte';

	type Visibility = components['schemas']['Visibility'];
	type RestoredContent = components['schemas']['RestoredContent'];

	/** ホームに出す選択肢だけを並べる。「非表示」で載せると、どこにも出ないものが増えるだけになるため。 */
	const OPTIONS: Visibility[] = ['public', 'authenticated', 'private'];

	let {
		target = $bindable(),
		shareId,
		ondone
	}: {
		target: ShareTarget | null;
		shareId: number;
		ondone: () => void | Promise<void>;
	} = $props();

	let value = $state<Visibility>('public');
	let saving = $state(false);
	const errorDialog = new ErrorDialogState(() => ondone());
	const dialog = new CheckedDialogState({
		target: () => target,
		clearTarget: () => (target = null),
		check: (current) =>
			errorDialog.attempt(() =>
				client.POST('/api/v1/shares/{id}/list-on-home/check', {
					params: { path: { id: shareId } },
					body: { path: current.path }
				})
			),
		onchecked: (data) => {
			value = 'public';
			// 前の対象の応答を待つ間に開き直しても、操作できるようにする。
			saving = false;
			return data;
		}
	});

	let restored = $derived(
		value === 'private' ? dialog.shown?.result.restoresAsPrivate : dialog.shown?.result.restores
	);

	/** 新しく作る代わりに、非表示にしていたものを戻すことの説明。 */
	function restoreNote({ title, place }: RestoredContent, isDir: boolean): string {
		const kind = isDir ? 'folder' : 'file';
		if (place.kind === 'hiddenGroup') {
			return place.title == null
				? m.shares_list_on_home_leaves_unnamed_group({ kind })
				: m.shares_list_on_home_leaves_group({ kind, group: place.title });
		}
		if (place.kind === 'group') {
			return place.title == null
				? m.shares_list_on_home_restores_in_unnamed_group({ kind, title })
				: m.shares_list_on_home_restores_in_group({ kind, title, group: place.title });
		}
		return m.shares_list_on_home_restores({ kind, title });
	}

	async function handleSubmit(event: SubmitEvent) {
		event.preventDefault();
		if (saving || dialog.checked === null) return;
		const opened = dialog.checked;
		const path = opened.target.path;
		saving = true;
		const done = await errorDialog.attempt(
			() =>
				client.POST('/api/v1/shares/{id}/list-on-home', {
					params: { path: { id: shareId } },
					body: { path, visibility: value }
				}),
			() => ondone()
		);
		// 待つ間に閉じて、ほかのものを載せるために開き直していたら、そちらには関わらない。
		if (dialog.checked !== opened) return;
		saving = false;
		if (done !== null) dialog.close();
	}
</script>

<Dialog.Root bind:open={dialog.open}>
	<Dialog.Content>
		<Dialog.Header>
			<Dialog.Title>
				{m.shares_list_on_home_title({ name: dialog.shown?.target.name ?? '' })}
			</Dialog.Title>
		</Dialog.Header>
		<form onsubmit={handleSubmit} class={dialogFormClass}>
			<Dialog.Body class="flex flex-col gap-2">
				{#if dialog.shown && restored}
					<p class="mb-2 text-sm leading-relaxed wrap-anywhere">
						{restoreNote(restored, dialog.shown.target.isDir)}
					</p>
				{/if}
				<p id="list-on-home-visibility" class="font-medium">{m.contents_visibility_label()}</p>
				<RadioGroup.Root bind:value aria-labelledby="list-on-home-visibility">
					{#each OPTIONS as option (option)}
						<Field.Field orientation="horizontal" class="min-h-9">
							<RadioGroup.Item value={option} id="list-on-home-{option}" />
							<Field.FieldLabel for="list-on-home-{option}" class="font-normal">
								{visibilityLabel(option)}
							</Field.FieldLabel>
						</Field.Field>
					{/each}
				</RadioGroup.Root>
			</Dialog.Body>
			<Dialog.Footer>
				<Button type="button" variant="outline" onclick={() => dialog.close()}>
					{m.action_cancel()}
				</Button>
				<LoadingButton type="submit" loading={saving}>
					{m.shares_list_on_home_submit()}
				</LoadingButton>
			</Dialog.Footer>
		</form>
	</Dialog.Content>
</Dialog.Root>

<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
