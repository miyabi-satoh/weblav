<script lang="ts">
	import { resolve } from '$app/paths';
	import type { ApiResult } from '#lib/api/client.ts';
	import { errorMessage, isConfirmationCancelled, thrownMessage } from '#lib/api/errors.ts';
	import { pickedValueClass, sectionHeadingClass } from '#lib/page-layout.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as Dialog from '#lib/components/ui/dialog/index.ts';
	import * as Field from '#lib/components/ui/field/index.ts';
	import { Textarea } from '#lib/components/ui/textarea/index.ts';
	import { dialogFormClass } from '#lib/dialog-form.ts';
	import * as m from '#lib/paraglide/messages.js';
	import LoadingButton from '#lib/components/loading-button.svelte';
	import ResetButton from '#lib/components/reset-button.svelte';
	import { FormDirtyState } from '#lib/form-dirty.svelte.ts';
	import { patternLines } from '#lib/pattern-candidate.ts';

	type Props = {
		label: string;
		help: string;
		/** 何も書いていないときに出す語。 */
		emptyText: string;
		/** 1行に1パターン。 */
		value: string;
		/** 見せるだけで変えさせない (サーバーの PC の外から開いた管理画面など)。 */
		readonly?: boolean;
		/** 区画の欄がこれだけのとき、名前を区画の見出し (h2) にして同じ語を2度出さない。その見出しの id。 */
		headingId?: string;
		/**
		 * 渡すと、窓の確定が「保存」になり、その場で保存する。`value` は、保存できたら呼び出し側が入れ直す。
		 * 渡さなければ、確定は `value` に入れるだけで、保存はほかの項目と一緒にフォームが行う。
		 */
		onsave?: (patterns: string) => Promise<ApiResult>;
		/** 既定のパターン。渡すと、書いた内容が既定と違う間、窓の中に「既定値に戻す」を出す。 */
		defaultPatterns?: string;
	};

	let {
		label,
		help,
		emptyText,
		value = $bindable(),
		readonly = false,
		headingId,
		onsave,
		defaultPatterns
	}: Props = $props();

	let open = $state(false);
	let draft = $state('');
	const form = new FormDirtyState(() => ({ draft }));
	let saving = $state(false);
	/** 保存できなかった理由。書いた内容を残したまま直せるように、窓の中に出す。 */
	let error = $state<string | null>(null);
	let textarea = $state<HTMLElement | null>(null);

	// 普段は場所を取らないように1行に連結して見せ、行数の要る編集は窓で行う。
	let summary = $derived(patternLines(value).join(', '));

	// 空の行と前後の空白だけの違いでは、既定と違うことにしない。
	let resettable = $derived(
		defaultPatterns !== undefined &&
			patternLines(draft).join('\n') !== patternLines(defaultPatterns).join('\n')
	);

	let closeBehavior = $derived<'ignore' | 'close'>(saving || form.dirty ? 'ignore' : 'close');

	function startEditing() {
		draft = value;
		form.markPristine();
		error = null;
		open = true;
	}

	// 欄に入れるだけで、保存は「保存」で行う。押した時点で保存すると、自分で書いたパターンが失われるため。
	function resetToDefault() {
		draft = defaultPatterns ?? draft;
		// 押したボタンは消えるので、欄へフォーカスを移す。
		textarea?.focus();
	}

	async function handleSubmit(event: SubmitEvent) {
		event.preventDefault();
		if (saving) return;
		if (!onsave) {
			value = draft;
			open = false;
			return;
		}
		if (!form.dirty) {
			open = false;
			return;
		}
		saving = true;
		error = null;
		try {
			const result = await onsave(draft);
			if (result.response.ok) {
				open = false;
				return;
			}
			if (!isConfirmationCancelled(result.error)) error = errorMessage(result.error);
		} catch (e) {
			error = thrownMessage(e);
		} finally {
			saving = false;
		}
		// 保存中は「保存」を押せなくするのでフォーカスが外れる。直す欄へ戻す。
		textarea?.focus();
	}
</script>

<Field.Field>
	<!-- 入力欄ではないので label にしない。 -->
	{#if headingId}
		<h2 id={headingId} class={sectionHeadingClass}>{label}</h2>
	{:else}
		<Field.FieldTitle>{label}</Field.FieldTitle>
	{/if}
	<div class="flex items-center gap-3">
		<span class={pickedValueClass}>
			{#if summary === ''}
				<span class="text-muted-foreground">{emptyText}</span>
			{:else}
				{summary}
			{/if}
		</span>
		{#if !readonly}
			<Button
				type="button"
				variant="outline"
				size="sm"
				aria-label={m.pattern_field_edit_label({ name: label })}
				onclick={startEditing}
			>
				{m.action_edit()}
			</Button>
		{/if}
	</div>
</Field.Field>

<!-- 保存中は閉じさせない (×も)。できなかった理由を出せなくなるため。 -->
<Dialog.Root
	bind:open={
		() => open,
		(next) => {
			if (!saving) open = next;
		}
	}
>
	<!-- 書きかけのときは、外を押しても Esc でも閉じない。ほかの入力の窓と同じく、打った行を確認なしに失わないため。 -->
	<Dialog.Content
		class="sm:max-w-lg"
		interactOutsideBehavior={closeBehavior}
		escapeKeydownBehavior={closeBehavior}
		onOpenAutoFocus={(event) => {
			// 既定では先頭のマニュアルへのリンクにフォーカスが移る。すぐ書けるように、欄へ移す。
			event.preventDefault();
			textarea?.focus();
		}}
	>
		<form class={dialogFormClass} onsubmit={handleSubmit}>
			<Dialog.Header>
				<Dialog.Title>{label}</Dialog.Title>
				<Dialog.Description>{help}</Dialog.Description>
				<!-- 書きかけを残したまま読めるように、新しいタブで開く。高さは文字のまま (→ docs/ui.md「UI 全般」のタップ領域の例外)。 -->
				<a
					href={resolve('/help/[slug]', { slug: 'patterns' })}
					target="_blank"
					rel="noopener"
					class="w-fit text-xs text-muted-foreground underline underline-offset-4"
				>
					{m.pattern_field_help_link()}
				</a>
			</Dialog.Header>
			<Dialog.Body>
				<div class="flex flex-col gap-2">
					<Field.Field data-invalid={error !== null}>
						<Textarea
							bind:ref={textarea}
							aria-label={label}
							aria-invalid={error !== null}
							readonly={saving}
							class="h-60 font-mono"
							bind:value={draft}
						/>
						{#if error !== null}
							<Field.FieldError>{error}</Field.FieldError>
						{/if}
					</Field.Field>
					{#if resettable}
						<div>
							<ResetButton name={label} disabled={saving} onclick={resetToDefault} />
						</div>
					{/if}
				</div>
			</Dialog.Body>
			<Dialog.Footer>
				<Button type="button" variant="outline" disabled={saving} onclick={() => (open = false)}>
					{m.action_cancel()}
				</Button>
				<LoadingButton type="submit" loading={saving}>
					{onsave ? m.action_save() : m.pattern_field_apply_button()}
				</LoadingButton>
			</Dialog.Footer>
		</form>
	</Dialog.Content>
</Dialog.Root>
