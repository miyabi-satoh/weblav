<script lang="ts">
	/**
	 * 共有の中のフォルダーかファイルを、ショートカットとしてホームに載せる (→ docs/ui.md「共有の中の画面」)。
	 * 入れさせるのは公開範囲だけ。タイトルはサーバーが名前で付け、ほかは載せた後の編集ページで変える
	 * (→ docs/ui.md「UI 全般」の「作成の入力は必要最小限にする」)。
	 * 開く前にサーバーに確かめ、非表示にしていたものが表示されるようになるときは、そのことを公開範囲の欄の上で伝える。
	 */
	import { untrack } from 'svelte';
	import { client } from '#lib/api/client.ts';
	import type { components } from '#lib/api/schema.js';
	import { visibilityLabel } from '#lib/content-labels.ts';
	import { dialogFormClass } from '#lib/dialog-form.ts';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import { keepLast } from '#lib/keep-last.svelte.ts';
	import * as m from '#lib/paraglide/messages.js';
	import type { ShareTarget } from '#lib/share-ops.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as Dialog from '#lib/components/ui/dialog/index.ts';
	import * as Field from '#lib/components/ui/field/index.ts';
	import * as RadioGroup from '#lib/components/ui/radio-group/index.ts';
	import ErrorDialog from '#lib/components/error-dialog.svelte';
	import LoadingButton from '#lib/components/loading-button.svelte';

	type Visibility = components['schemas']['Visibility'];
	type ListCheck = components['schemas']['ListOnHomeCheckResponse'];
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

	let checked = $state.raw<{ target: ShareTarget; result: ListCheck } | null>(null);
	const shown = keepLast(() => checked);
	let value = $state<Visibility>('public');
	let saving = $state(false);
	const errorDialog = new ErrorDialogState(() => ondone());

	let restored = $derived(
		value === 'private' ? shown.value?.result.restoresAsPrivate : shown.value?.result.restores
	);

	// 対象が入ったら確かめる。確かめられなければ、理由を出して閉じる。
	$effect(() => {
		const current = target;
		if (current === null) return;
		let stale = false;
		// 対象だけを追う。共有の番号まで追うと、画面を取り直すたびに確かめ直し、対象が消えていると取り直しと繰り返しになる。
		void untrack(async () => {
			const result = await errorDialog.attempt(() =>
				client.POST('/api/v1/shares/{id}/list-on-home/check', {
					params: { path: { id: shareId } },
					body: { path: current.path }
				})
			);
			if (stale) return;
			if (result?.data == null) {
				target = null;
				return;
			}
			value = 'public';
			checked = { target: current, result: result.data };
		});
		return () => {
			stale = true;
		};
	});

	function close() {
		target = null;
		checked = null;
	}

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
		if (saving || checked === null) return;
		const path = checked.target.path;
		saving = true;
		const done = await errorDialog.attempt(
			() =>
				client.POST('/api/v1/shares/{id}/list-on-home', {
					params: { path: { id: shareId } },
					body: { path, visibility: value }
				}),
			() => ondone()
		);
		saving = false;
		if (done !== null) close();
	}
</script>

<Dialog.Root
	bind:open={
		() => checked !== null && target !== null,
		(open) => {
			if (!open) close();
		}
	}
>
	<Dialog.Content>
		<Dialog.Header>
			<Dialog.Title>
				{m.shares_list_on_home_title({ name: shown.value?.target.name ?? '' })}
			</Dialog.Title>
		</Dialog.Header>
		<form onsubmit={handleSubmit} class={dialogFormClass}>
			<Dialog.Body class="flex flex-col gap-2">
				{#if shown.value && restored}
					<p class="mb-2 text-sm leading-relaxed wrap-anywhere">
						{restoreNote(restored, shown.value.target.isDir)}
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
				<Button type="button" variant="outline" onclick={close}>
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
