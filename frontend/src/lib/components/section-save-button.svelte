<script lang="ts" generics="Part extends string">
	/** 区画ごとに保存する編集ページの、区画の保存ボタン (→ `SectionSaveState`)。 */
	import LoadingButton from '#lib/components/loading-button.svelte';
	import * as m from '#lib/paraglide/messages.js';
	import type { SectionSaveState } from '#lib/section-save.svelte.ts';

	let {
		sections,
		part,
		disabled,
		label = m.action_save()
	}: {
		sections: SectionSaveState<Part>;
		part: Part;
		/** この区画に保存できるものが無いか。どこかの区画を保存している間は、これによらず押せない。 */
		disabled: boolean;
		label?: string;
	} = $props();
</script>

<div>
	<LoadingButton
		type="submit"
		loading={sections.savingPart === part}
		disabled={sections.saving || disabled}
	>
		{label}
	</LoadingButton>
</div>
